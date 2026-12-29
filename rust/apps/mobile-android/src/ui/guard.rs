//! Keeps touches from what has just come by itself. A call rings and its card lies over everything,
//! the others hang up and another screen is where "Leave call" was, or a question takes the place of
//! the buttons in a call. Whoever touches the screen right then meant something else, and nobody
//! gets that touch. `aulora-screens` decides how long that goes on.
//!
//! What a screen reader presses doesn't come this way, so it counts at once.

use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};

use aulora_api::Id;
use aulora_screens::aim::{Came, Over};
use aulora_ui_android::{Host, widgets::place_of};
use jni::{Env, errors::Result, sys::jint};

use crate::android::*;

// Values of `MotionEvent`.
const ACTION_DOWN: jint = 0;
const ACTION_UP: jint = 1;
const ACTION_CANCEL: jint = 3;
/// Another finger, while the first one is still there.
const ACTION_POINTER_DOWN: jint = 5;
/// The window of another app lies where the finger is, and lets it through.
const FLAG_WINDOW_IS_OBSCURED: jint = 0x1;

/// For one window.
#[derive(Default)]
pub struct Guard {
    /// The card of a call that rings.
    card: RefCell<Over<Id>>,
    /// From where to where it reached when somebody could see it last.
    place: Cell<Option<(jint, jint)>>,
    /// Everything else on the screen.
    came: Cell<Option<Came>>,
    /// When the finger came down that is there.
    began: Cell<Option<Instant>>,
    /// Nobody gets anything of it.
    is_kept: Cell<bool>,
    /// Because another app covers what it was for.
    is_covered: Cell<bool>,
}

impl Guard {
    /// Before anything changes: where the card is now.
    pub fn look(&self, env: &mut Env, host: &Host) -> Result<()> {
        if let Some(place) = host.over_place(env)? {
            self.place.set(Some(place));
        }
        Ok(())
    }

    /// The call whose card lies over the screen now.
    pub fn rings(&self, call: Option<Id>) {
        self.card.borrow_mut().shows(call, Instant::now());
    }

    /// Somebody presses a button of the card. Say it before that does anything.
    pub fn card_used(&self) {
        self.card.borrow_mut().used();
    }

    /// Something else is on the screen by itself, or other buttons are.
    pub fn came(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.came.set(Some(Came::at(Instant::now())));
        // A click waits for its turn once the finger is gone, and would press what is there then.
        let all = host.activity.get_window(env)?.get_decor_view(env)?;
        all.cancel_pending_input_events(env)
    }

    /// Whether nobody may get this. Every touch of the window comes here first.
    pub fn keeps(&self, env: &mut Env, host: &Host, touch: &MotionEvent) -> Result<bool> {
        match touch.get_action_masked(env)? {
            ACTION_DOWN => {
                let began = began(env, touch)?;
                let height = touch.get_y(env)?;
                self.began.set(Some(began));
                let counts = self.counts(env, host, began, Some(height as jint))?;
                let is_covered = counts && is_covered(env, host, touch)?;
                self.is_covered.set(is_covered);
                self.is_kept.set(!counts || is_covered);
            }
            // Its place would be that of the first one, so it doesn't matter where it is.
            ACTION_POINTER_DOWN => {
                let began = began(env, touch)?;
                return Ok(self.is_kept.get() || !self.counts(env, host, began, None)?);
            }
            ACTION_UP if !self.is_kept.get() => {
                let came = self.came.get();
                if came.is_some_and(|came| !came.counts(self.began.get())) {
                    // The button under the finger has become another one.
                    touch.set_action(env, ACTION_CANCEL)?;
                }
            }
            _ => {}
        }
        Ok(self.is_kept.get())
    }

    /// Whether the finger that came down now gets nothing because another app lies over what it was
    /// for. It says so once.
    pub fn takes_covered(&self) -> bool {
        self.is_covered.take()
    }

    /// Whether a finger that came down then, at this height, was for what is there.
    fn counts(
        &self,
        env: &mut Env,
        host: &Host,
        began: Instant,
        height: Option<jint>,
    ) -> Result<bool> {
        let began = Some(began);
        if self.came.get().is_some_and(|came| !came.counts(began)) {
            return Ok(false);
        }
        if self.card.borrow().counts(began) {
            return Ok(true);
        }
        let Some((top, bottom)) = host.over_place(env)?.or(self.place.get()) else {
            return Ok(true);
        };
        Ok(height.is_some_and(|height| !(top..bottom).contains(&height)))
    }
}

/// Whether another app covers something that costs more than an ordinary tap. Android drops such a
/// touch by itself, and says nothing.
fn is_covered(env: &mut Env, host: &Host, touch: &MotionEvent) -> Result<bool> {
    if touch.get_flags(env)? & FLAG_WINDOW_IS_OBSCURED == 0 {
        return Ok(false);
    }
    let place = (touch.get_x(env)? as jint, touch.get_y(env)? as jint);
    let all = host.activity.get_window(env)?.get_decor_view(env)?;
    wants_clear(env, &all, place)
}

/// Whether what lies at this place of the window only takes touches that nothing covers.
fn wants_clear(env: &mut Env, view: &View, place: (jint, jint)) -> Result<bool> {
    if view.get_filter_touches_when_obscured(env)? {
        return Ok(true);
    }
    let own = env.new_local_ref(view)?;
    let Ok(group) = env.cast_local::<ViewGroup>(own) else {
        return Ok(false);
    };
    // The last one lies on top.
    for at in (0..group.get_child_count(env)?).rev() {
        let child = group.get_child_at(env, at)?;
        if child.is_shown(env)? && lies_at(env, &child, place)? {
            return wants_clear(env, &child, place);
        }
    }
    Ok(false)
}

fn lies_at(env: &mut Env, view: &View, (x, y): (jint, jint)) -> Result<bool> {
    let (left, top) = place_of(env, view)?;
    let (wide, high) = (view.get_width(env)?, view.get_height(env)?);
    Ok((left..left + wide).contains(&x) && (top..top + high).contains(&y))
}

/// When a finger came down. Android can say it late, if the app had something else to do.
fn began(env: &mut Env, touch: &MotionEvent) -> Result<Instant> {
    let since = SystemClock::uptime_millis(env)? - touch.get_event_time(env)?;
    let since = Duration::from_millis(u64::try_from(since).unwrap_or_default());
    let now = Instant::now();
    Ok(now.checked_sub(since).unwrap_or(now))
}
