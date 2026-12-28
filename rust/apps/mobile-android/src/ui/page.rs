//! The touches on a page with fields. Its buttons and rows move whenever a line comes above them or
//! a text grows, and one of the buttons can replace what somebody else wrote. `aulora-screens`
//! decides what a tap counts for, and this tells it where everything is.
//!
//! While a finger is on the page, its buttons and rows also stay the same ones, because a button
//! that is taken away forgets the finger on it. The fields go on: the finger may be moving the
//! caret in one.

use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};

use aulora_screens::aim::{Aim, Meant, Place};
use aulora_ui_android::{Goes, Host, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jfloat, jint},
};

use super::parts::Buttons;
use crate::android::*;

// Values of `MotionEvent`.
const ACTION_DOWN: jint = 0;
const ACTION_UP: jint = 1;
const ACTION_CANCEL: jint = 3;
/// The wheel of a mouse.
const ACTION_SCROLL: jint = 8;

/// Everything above the buttons: the fields, and what is said there. Whoever aimed at it wanted
/// none of the buttons or rows that have just come there.
const ABOVE: i64 = i64::MIN;

/// Android moves a page with every picture that it draws, so after a longer pause it is something
/// else that moves it.
const PAUSE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Finger {
    #[default]
    Away,
    Down,
    /// Android has the click wait behind whatever else waits already.
    Lifted,
    /// The next that runs is behind the click.
    Leaving,
}

pub struct PageTouches {
    page: Page,
    /// What the fields are in, with the buttons at its end.
    fields: Global<View<'static>>,
    aim: RefCell<Aim>,
    finger: Cell<Finger>,
    /// Where it came down, from the left of the window.
    across: Cell<jint>,
    /// When somebody last scrolled. A page goes on for a while after the finger.
    by_hand: Cell<Option<Instant>>,
    /// The page has other buttons or rows by now.
    waits: Cell<bool>,
}

impl PageTouches {
    /// Adds a page to `root`, with all that is on it in `column`. The screen passes on what
    /// `Screen::touched` and `Screen::page_scrolled` get.
    pub fn on(
        env: &mut Env,
        host: &Host,
        screen: jint,
        (root, column): (&LinearLayout, &LinearLayout),
        fields: &LinearLayout,
    ) -> Result<Self> {
        let fields: &View = fields.as_ref();
        Ok(Self {
            page: Page::new(env, host, screen, root, column)?,
            fields: env.new_global_ref(fields)?,
            aim: RefCell::default(),
            finger: Cell::default(),
            across: Cell::new(0),
            by_hand: Cell::new(None),
            waits: Cell::new(false),
        })
    }

    pub fn close(&self, env: &mut Env) -> Result<()> {
        self.page.close(env)
    }

    /// The place is from the corner of the page, as Android says it.
    pub fn touched(&self, env: &mut Env, action: jint, (x, y): (jfloat, jfloat)) -> Result<Goes> {
        match action {
            ACTION_DOWN => {
                let (left, top) = place_of(env, self.page.view())?;
                self.finger.set(Finger::Down);
                self.across.set(left + x as jint);
                let height = f64::from(top) + f64::from(y);
                let mut aim = self.aim.borrow_mut();
                aim.touched(height, Instant::now());
                if !aim.meant().counts_parts() {
                    return Ok(Goes::PastLinks);
                }
            }
            ACTION_UP | ACTION_CANCEL => {
                self.finger.set(Finger::Lifted);
                self.page.soon(env)?;
            }
            ACTION_SCROLL => self.by_hand.set(Some(Instant::now())),
            _ => {}
        }
        Ok(Goes::ToRows)
    }

    /// In `Screen::page_scrolled`. Android also does that by itself, to keep the caret in view.
    pub fn scrolled(&self, by: jint) {
        let now = Instant::now();
        let last = self.by_hand.get();
        let goes_on = last.is_some_and(|last| now.duration_since(last) < PAUSE);
        let is_seen = goes_on || self.finger.get() == Finger::Down;
        if is_seen {
            self.by_hand.set(Some(now));
        }
        let mut aim = self.aim.borrow_mut();
        aim.scrolled(by.into(), is_seen, now);
    }

    /// In `Screen::laid_out`. `rows` are in `column`, each with its name.
    pub fn laid_out<'a>(
        &self,
        env: &mut Env,
        buttons: &Buttons,
        column: Option<&View>,
        rows: impl Iterator<Item = (i64, &'a View<'static>)>,
    ) -> Result<()> {
        let (_, top) = place_of(env, &self.fields)?;
        let (end, mut places) = buttons.stand(env)?;
        places.push(Place {
            id: ABOVE,
            top: top.into(),
            bottom: end.into(),
        });
        if let Some(column) = column {
            let (_, top) = place_of(env, column)?;
            for (id, row) in rows {
                places.push(place_in(env, top, id, row)?);
            }
        }
        self.aim.borrow_mut().laid_out(places, Instant::now());
        Ok(())
    }

    /// Whether the buttons and the rows have to stay as they are for a finger. Then
    /// [`Self::later`] says when they can change.
    pub fn holds(&self) -> bool {
        let holds = self.finger.get() != Finger::Away;
        if holds {
            self.waits.set(true);
        }
        holds
    }

    /// Has the screen's `later` run soon.
    pub fn soon(&self, env: &mut Env) -> Result<()> {
        self.page.soon(env)
    }

    /// In `Screen::later`. True if the screen has to be drawn again, because the finger has gone
    /// that something waited for.
    pub fn later(&self, env: &mut Env) -> Result<bool> {
        self.page.ready();
        match self.finger.get() {
            Finger::Lifted => {
                self.finger.set(Finger::Leaving);
                self.page.soon(env)?;
                Ok(false)
            }
            Finger::Leaving => {
                self.finger.set(Finger::Away);
                // A screen reader clicks without any touch.
                self.aim.borrow_mut().take();
                Ok(self.waits.take())
            }
            Finger::Away | Finger::Down => Ok(false),
        }
    }

    /// What the last touch counts for. A long press that does nothing goes on as a tap.
    pub fn meant(&self) -> Meant {
        self.aim.borrow().meant()
    }

    /// The name of what a tap counts for, or nothing if that is what it hit. `is_above` says that
    /// it hit something above the buttons, which counts for itself if somebody aimed there.
    pub fn take(&self, is_above: bool) -> Option<i64> {
        let Meant::Row(name) = self.aim.borrow_mut().take() else {
            return None;
        };
        (name != ABOVE || !is_above).then_some(name)
    }

    /// Where the last touch was, from the left of the window.
    pub fn across(&self) -> jint {
        self.across.get()
    }
}

/// Where a view is whose parent begins at this height.
pub fn place_in(env: &mut Env, parent: jint, id: i64, view: &View) -> Result<Place> {
    let top = parent + view.get_top(env)?;
    Ok(Place {
        id,
        top: top.into(),
        bottom: (top + view.get_height(env)?).into(),
    })
}
