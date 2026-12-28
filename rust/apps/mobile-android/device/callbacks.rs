//! What the generated classes in the test APK call.

/// The instrumentation, which Android starts and which runs the checks.
pub mod tests {
    use jni::{Env, errors::Result, objects::JClass, sys::jlong};

    use crate::{
        android::{Bundle, DeviceTests, Instrumentation},
        checks,
    };

    pub fn on_create<'local>(
        env: &mut Env<'local>,
        _: JClass<'local>,
        _: jlong,
        tests: DeviceTests<'local>,
        _: Bundle<'local>,
    ) -> Result<()> {
        let instrumentation: &Instrumentation = tests.as_ref();
        instrumentation.start(env)
    }

    /// On a thread of its own, so it can wait for the app.
    pub fn on_start<'local>(
        env: &mut Env<'local>,
        _: JClass<'local>,
        _: jlong,
        tests: DeviceTests<'local>,
    ) -> Result<()> {
        let instrumentation: &Instrumentation = tests.as_ref();
        let instrumentation = env.new_global_ref(instrumentation)?;
        checks::run(env, instrumentation)
    }
}

pub mod field;
pub mod keyboard;
