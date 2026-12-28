//! What the generated classes in the test APK call.

/// The instrumentation, which Android starts and which runs the checks.
pub mod tests {
    use std::sync::OnceLock;

    use jni::{Env, errors::Result, objects::JClass, refs::Reference as _, sys::jlong};

    use crate::{
        android::{Bundle, DeviceTests, Instrumentation},
        checks,
    };

    /// Which checks to run, as `am instrument -e suite <name>` says.
    static SUITE: OnceLock<String> = OnceLock::new();

    pub fn on_create<'local>(
        env: &mut Env<'local>,
        _: JClass<'local>,
        _: jlong,
        tests: DeviceTests<'local>,
        arguments: Bundle<'local>,
    ) -> Result<()> {
        let key = env.new_string("suite")?;
        let suite = arguments.get_string(env, &key)?;
        if !suite.is_null() {
            let _ = SUITE.set(suite.try_to_string(env)?);
        }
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
        let suite = SUITE.get().map_or("", String::as_str);
        checks::run(env, instrumentation, suite)
    }
}

pub mod distributor;
pub mod keyboard;
pub mod leaky;
