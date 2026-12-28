//! Keeps what the app shows out of Android's list of open apps, if somebody wants that. Pictures of
//! the screen that they take in the app itself always work.
//!
//! From version 13 on an activity says so once. Before that there is only a mark for the whole
//! window, which also keeps every other picture away. So an older phone has it only while the app
//! isn't in front, which is when Android takes the picture for its list.

use std::cell::Cell;

use jni::{Env, errors::Result, sys::jint};

use crate::{android::*, small};

/// `FLAG_SECURE` of `WindowManager.LayoutParams`.
const SECURE: jint = 0x2000;

/// What Android has heard for one activity. It begins without either.
#[derive(Default)]
pub struct Told {
    /// It takes no picture for its list.
    hides: Cell<bool>,
    is_secure: Cell<bool>,
}

impl Told {
    /// Tells Android what has changed.
    pub fn follow(&self, env: &mut Env, activity: &Activity, hides: bool) {
        if !since(33) || self.hides.replace(hides) == hides {
            return;
        }
        if activity
            .set_recents_screenshot_enabled(env, !hides)
            .is_err()
        {
            env.exception_clear();
            // It is tried again with the next change on the screen.
            self.hides.set(!hides);
        }
    }

    /// The app isn't in front any more. The small window of a call goes on without the mark: over
    /// another app, it would spoil the pictures that somebody takes there.
    pub fn leaves(&self, env: &mut Env, activity: &Activity, hides: bool) {
        if hides && !since(33) && !small::is_in(env, activity) {
            self.mark(env, activity, true);
        }
    }

    /// Nobody sees anything of it any more, neither a small window.
    pub fn stops(&self, env: &mut Env, activity: &Activity, hides: bool) {
        if hides && !since(33) {
            self.mark(env, activity, true);
        }
    }

    /// Somebody sees it again.
    pub fn comes(&self, env: &mut Env, activity: &Activity) {
        self.mark(env, activity, false);
    }

    fn mark(&self, env: &mut Env, activity: &Activity, on: bool) {
        if self.is_secure.get() == on {
            return;
        }
        match mark(env, activity, on) {
            Ok(()) => self.is_secure.set(on),
            Err(_) => env.exception_clear(),
        }
    }
}

fn mark(env: &mut Env, activity: &Activity, on: bool) -> Result<()> {
    let window = activity.get_window(env)?;
    if on {
        window.add_flags(env, SECURE)
    } else {
        window.clear_flags(env, SECURE)
    }
}
