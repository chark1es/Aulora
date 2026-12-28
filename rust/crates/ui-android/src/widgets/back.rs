//! Android asks for Back only while something is registered. Without that, it can
//! show where Back leads, such as the home screen, before the finger lifts.
//!
//! Before Android 13 there is nothing to register. The activity is asked every time, and
//! [`Host::go_back`] answers.

use std::cell::Cell;

use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use crate::{android::*, host::Host};

const PRIORITY_DEFAULT: jint = 0;
/// Android 14, the first to report the gesture itself.
const GESTURES: u32 = 34;
/// Android 13, the first where a callback can be registered.
const REGISTERS: u32 = 33;

pub struct Back {
    listener: Option<Global<OnBackInvokedCallback<'static>>>,
    registered: Cell<bool>,
}

impl Back {
    pub fn new(env: &mut Env, session: jlong, screen: jint) -> Result<Self> {
        if !since(REGISTERS) {
            return Ok(Self {
                listener: None,
                registered: Cell::new(false),
            });
        }
        let listener: OnBackInvokedCallback = if since(GESTURES) {
            BackGestureListener::new(env, session, screen)?.into()
        } else {
            BackListener::new(env, session, screen)?.into()
        };
        Ok(Self {
            listener: Some(env.new_global_ref(&listener)?),
            registered: Cell::new(false),
        })
    }

    /// Whether the app has something to go back to.
    pub fn take(&self, env: &mut Env, host: &Host, wanted: bool) -> Result<()> {
        if self.registered.replace(wanted) == wanted {
            return Ok(());
        }
        host.set_goes_back(wanted);
        let Some(listener) = &self.listener else {
            return Ok(());
        };
        let dispatcher = host.activity.get_on_back_invoked_dispatcher(env)?;
        if wanted {
            dispatcher.register_on_back_invoked_callback(env, PRIORITY_DEFAULT, listener)
        } else {
            dispatcher.unregister_on_back_invoked_callback(env, listener)
        }
    }
}
