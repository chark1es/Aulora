//! What the app says that wakes this one in place of Google. Any app on the phone can send this.

use jni::{Env, errors::Result, objects::JClass, sys::jlong};

use crate::{
    android::{BroadcastReceiver, Context, Intent, UnifiedReceiver},
    unified,
};

pub fn on_receive<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    receiver: UnifiedReceiver<'local>,
    context: Context<'local>,
    intent: Intent<'local>,
) -> Result<()> {
    let receiver: &BroadcastReceiver = receiver.as_ref();
    if unified::hear(env, receiver, &context, &intent).is_err() {
        // Something in an intent that Android can't read must not end the app.
        env.exception_clear();
    }
    Ok(())
}
