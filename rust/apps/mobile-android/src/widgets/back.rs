//! Android asks for Back only while something is registered. Without that, it can
//! show where Back leads, such as the home screen, before the finger lifts.

use std::cell::Cell;

use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use crate::{android::*, session::Session};

const PRIORITY_DEFAULT: jint = 0;
/// Android 14, the first to report the gesture itself.
const GESTURES: jint = 34;

pub struct Back {
    listener: Global<OnBackInvokedCallback<'static>>,
    registered: Cell<bool>,
}

impl Back {
    pub fn new(env: &mut Env, session: jlong, screen: jint) -> Result<Self> {
        let listener: OnBackInvokedCallback = if BuildVersion::sdk(env)? >= GESTURES {
            BackGestureListener::new(env, session, screen)?.into()
        } else {
            BackListener::new(env, session, screen)?.into()
        };
        Ok(Self {
            listener: env.new_global_ref(&listener)?,
            registered: Cell::new(false),
        })
    }

    /// Whether the app has something to go back to.
    pub fn take(&self, env: &mut Env, session: &Session, wanted: bool) -> Result<()> {
        if self.registered.replace(wanted) == wanted {
            return Ok(());
        }
        let dispatcher = session.activity.get_on_back_invoked_dispatcher(env)?;
        if wanted {
            dispatcher.register_on_back_invoked_callback(env, PRIORITY_DEFAULT, &self.listener)
        } else {
            dispatcher.unregister_on_back_invoked_callback(env, &self.listener)
        }
    }
}
