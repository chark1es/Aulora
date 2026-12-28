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

/// The keyboard, whose connection to the app the checks type through.
pub mod keyboard {
    use std::sync::Mutex;

    use jni::{Env, errors::Result, objects::JClass, refs::Global, sys::jlong};

    use crate::android::{Context, InputMethodService, ScriptedKeyboard, View};

    pub static KEYBOARD: Mutex<Option<Global<InputMethodService<'static>>>> = Mutex::new(None);

    /// About as tall as an ordinary keyboard on these screens.
    const HEIGHT: i32 = 700;

    pub fn on_create_input_view<'local>(
        env: &mut Env<'local>,
        _: JClass<'local>,
        _: jlong,
        keyboard: ScriptedKeyboard<'local>,
    ) -> Result<View<'local>> {
        let service: &InputMethodService = keyboard.as_ref();
        let kept = env.new_global_ref(service)?;
        *KEYBOARD.lock().unwrap() = Some(kept);
        let context: &Context = service.as_ref();
        let view = View::new(env, context)?;
        view.set_minimum_height(env, HEIGHT)?;
        Ok(view)
    }

    pub fn on_destroy<'local>(
        _: &mut Env<'local>,
        _: JClass<'local>,
        _: jlong,
        _: ScriptedKeyboard<'local>,
    ) -> Result<()> {
        *KEYBOARD.lock().unwrap() = None;
        Ok(())
    }
}
