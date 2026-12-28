//! The touches on a list whose rows can move by themselves: a line above it comes or goes,
//! somebody types, or there is a new row. `aulora-screens` decides which row a tap counts for,
//! and this tells it where the rows are and when a finger comes down.

use std::{
    cell::{Cell, RefCell},
    time::Instant,
};

use aulora_screens::aim::{Aim, Meant, Place};
use aulora_ui_android::{Goes, Host, widgets::List};
use jni::{
    Env,
    errors::Result,
    sys::{jfloat, jint, jlong},
};

// A value of `MotionEvent`, and one of `RecyclerView`.
const ACTION_DOWN: jint = 0;
const SCROLL_STATE_IDLE: jint = 0;

#[derive(Default)]
pub struct Touches {
    aim: RefCell<Aim>,
    is_scrolling: Cell<bool>,
    /// The rows have moved without a finger, and nobody has looked where they are.
    has_moved: Cell<bool>,
}

impl Touches {
    /// The screen passes on what `Screen::touched` gets, and calls the others where they say.
    pub fn on(env: &mut Env, host: &Host, screen: jint, list: &List) -> Result<Self> {
        list.watch_touches(env, host, screen)?;
        Ok(Self::default())
    }

    fn places(env: &mut Env, list: &List, id: impl Fn(usize) -> jlong) -> Result<Vec<Place>> {
        let stands = list.stands(env)?;
        let places = stands.into_iter().map(|(at, top, bottom)| Place {
            id: id(at),
            top: top.into(),
            bottom: bottom.into(),
        });
        Ok(places.collect())
    }

    /// `y` is from the top of the list, as Android says it.
    pub fn touched(&self, env: &mut Env, list: &List, action: jint, y: jfloat) -> Result<Goes> {
        if action != ACTION_DOWN {
            return Ok(Goes::ToRows);
        }
        let height = f64::from(list.top(env)?) + f64::from(y);
        self.aim.borrow_mut().touched(height, Instant::now());
        // A link hears of the rest of a touch only if it took the beginning.
        Ok(if self.meant().counts_parts() {
            Goes::ToRows
        } else {
            Goes::PastLinks
        })
    }

    /// At the end of `Screen::laid_out`. `id` names the row at a place.
    pub fn laid_out(&self, env: &mut Env, list: &List, id: impl Fn(usize) -> jlong) -> Result<()> {
        let places = Self::places(env, list, id)?;
        self.aim.borrow_mut().laid_out(places, Instant::now());
        Ok(())
    }

    /// In `Screen::scroll_state`.
    pub fn scroll_state(
        &self,
        env: &mut Env,
        list: &List,
        state: jint,
        id: impl Fn(usize) -> jlong,
    ) -> Result<()> {
        self.is_scrolling.set(state != SCROLL_STATE_IDLE);
        if self.is_scrolling.get() {
            self.aim.borrow_mut().scrolls();
        } else {
            let places = Self::places(env, list, id)?;
            self.aim.borrow_mut().settled(places);
        }
        Ok(())
    }

    /// In `Screen::scrolled`, which has to lead to `Screen::later`. The wheel of a mouse and a
    /// screen reader say nothing of a state.
    pub fn scrolled(&self) {
        if !self.is_scrolling.get() {
            self.has_moved.set(true);
        }
    }

    /// In `Screen::later`.
    pub fn later(&self, env: &mut Env, list: &List, id: impl Fn(usize) -> jlong) -> Result<()> {
        if self.has_moved.take() {
            let places = Self::places(env, list, id)?;
            self.aim.borrow_mut().went(places);
        }
        Ok(())
    }

    /// Somebody wanted other rows in place of these, and doesn't aim at the old ones any more.
    pub fn begin_anew(&self) {
        self.aim.take();
    }

    /// What the last touch counts for. A long press that does nothing goes on as a tap.
    pub fn meant(&self) -> Meant {
        self.aim.borrow().meant()
    }

    /// The same, for what is done now.
    pub fn take(&self) -> Meant {
        self.aim.borrow_mut().take()
    }
}
