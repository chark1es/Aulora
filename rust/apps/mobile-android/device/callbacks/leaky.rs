//! An activity that leaks on purpose, to show that the check for leaks finds one.

use jni::{Env, errors::Result, objects::JClass, sys::jlong};

use crate::android::{Activity, Bundle, LeakyActivity};

pub fn on_create<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    activity: LeakyActivity<'local>,
    _: Bundle<'local>,
) -> Result<()> {
    let activity: &Activity = activity.as_ref();
    // Never deleted. This is the mistake that the app must not make.
    let _ = env.new_global_ref(activity)?.into_raw();
    Ok(())
}
