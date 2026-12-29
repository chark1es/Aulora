//! The life of the app's activity. What it shows is in [`crate::app`], which outlives it.

use std::rc::Rc;

use aulora_ui_android::Host;
use jni::{
    Env,
    errors::Result,
    objects::{JClass, JIntArray, JObjectArray, JString},
    refs::Reference as _,
    sys::{jboolean, jint, jlong},
};

use crate::{
    android::{Activity, Bundle, Intent, MainActivity, MotionEvent, PrintWriter},
    app::{self, App},
    call, notices,
};

// Values of `Intent`.
const SEND: &str = "android.intent.action.SEND";
const SEND_MULTIPLE: &str = "android.intent.action.SEND_MULTIPLE";

pub fn on_create<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    activity: MainActivity<'local>,
    state: Bundle<'local>,
) -> Result<()> {
    let activity = env.cast_local::<Activity>(activity)?;
    let app = app::start(env, activity.as_ref())?;
    let host = Host::open(env, id, &activity)?;
    app.open(env, host)?;
    // Android gives a recreated activity the address that it first began with.
    if state.is_null() {
        let intent = activity.get_intent(env)?;
        arrive(env, &app, &intent)?;
    }
    Ok(())
}

pub fn on_new_intent<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    _: MainActivity<'local>,
    intent: Intent<'local>,
) -> Result<()> {
    match app::running() {
        Some(app) => arrive(env, &app, &intent),
        None => Ok(()),
    }
}

/// Any app can send any address here. The client believes only the one that it waits for.
fn arrive(env: &mut Env, app: &Rc<App>, intent: &Intent) -> Result<()> {
    // Android gives the same intent again to someone who comes back from the list of apps, and
    // nobody has shared or opened anything then.
    const FROM_HISTORY: jint = 0x10_0000;
    if intent.is_null() || intent.get_flags(env)? & FROM_HISTORY != 0 {
        return Ok(());
    }
    let action = intent.get_action(env)?;
    let action = if action.is_null() {
        String::new()
    } else {
        action.try_to_string(env)?
    };
    if action == call::OPEN {
        return app.open_call(env);
    }
    if matches!(action.as_str(), SEND | SEND_MULTIPLE) {
        return app.share(env, intent);
    }
    if let Some(touch) = notices::touched(env, app.context(), intent)? {
        return app.touched(env, touch);
    }
    let address = intent.get_data_string(env)?;
    if address.is_null() {
        return Ok(());
    }
    let address = address.try_to_string(env)?;
    app.returned(env, address)
}

pub fn on_start<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: MainActivity<'local>,
) -> Result<()> {
    let Some(app) = app::running() else {
        return Ok(());
    };
    // Also a small window, which is never in front.
    app.is_seen(env, id);
    app.shown(env, true)
}

/// It is in front now, and nothing lies over it.
pub fn on_resume<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: MainActivity<'local>,
) -> Result<()> {
    if let Some(app) = app::running() {
        app.is_seen(env, id);
    }
    Ok(())
}

/// Something else is in front, or will be at once.
pub fn on_pause<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: MainActivity<'local>,
) -> Result<()> {
    if let Some(app) = app::running() {
        app.pauses(env, id);
    }
    Ok(())
}

/// Someone goes to another app, or Android puts a question over this one.
pub fn on_user_leave_hint<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: MainActivity<'local>,
) -> Result<()> {
    if let Some(app) = app::running() {
        app.leaves(env, id);
    }
    Ok(())
}

pub fn on_picture_in_picture_mode_changed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: MainActivity<'local>,
    small: jboolean,
) -> Result<()> {
    match app::running() {
        Some(app) => app.small(env, id, small),
        None => Ok(()),
    }
}

pub fn on_stop<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: MainActivity<'local>,
) -> Result<()> {
    let Some(app) = app::running() else {
        return Ok(());
    };
    let Some(host) = app.host(id) else {
        return Ok(());
    };
    app.stops(env, id);
    host.collect(env)?;
    // The next activity follows at once.
    if host.activity.is_changing_configurations(env)? || !host.is_newest() {
        return Ok(());
    }
    app.shown(env, false)
}

pub fn on_destroy<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: MainActivity<'local>,
) -> Result<()> {
    match app::running() {
        Some(app) => app.close(env, id),
        None => Ok(()),
    }
}

/// Another app gave back what someone picked there, or nothing.
pub fn on_activity_result<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    _: MainActivity<'local>,
    code: jint,
    result: jint,
    intent: Intent<'local>,
) -> Result<()> {
    // A value of `Activity`.
    const RESULT_OK: jint = -1;
    match app::running() {
        Some(app) if code == app::PICK => app.picked(env, &intent, result == RESULT_OK),
        Some(app) if code == app::SCREEN => app.screen_answered(env, result, &intent),
        Some(app) if code == app::PICK_PORTRAIT => app.portrait(env, &intent, result == RESULT_OK),
        _ => Ok(()),
    }
}

/// Someone answered whether the app may do something, such as show notices.
pub fn on_request_permissions_result<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    _: MainActivity<'local>,
    code: jint,
    _: JObjectArray<'local, JString<'local>>,
    results: JIntArray<'local>,
) -> Result<()> {
    let mut answers = vec![-1; results.len(env)?];
    results.get_region(env, 0, &mut answers)?;
    match app::running() {
        Some(app) => {
            // A call asks for notices too, so that one can show that it goes on.
            app.look_at_permission(env)?;
            call::answered(env, &app, code, &answers)
        }
        None => Ok(()),
    }
}

/// Only before Android 13. Newer versions ask whoever has registered.
pub fn on_back_pressed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: MainActivity<'local>,
) -> Result<()> {
    match app::running().and_then(|app| app.host(id)) {
        Some(host) => host.go_back(env),
        None => Ok(()),
    }
}

/// Before anything in the window gets it.
pub fn dispatch_touch_event<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: MainActivity<'local>,
    touch: MotionEvent<'local>,
) -> Result<jboolean> {
    match app::running() {
        Some(app) => app.keeps(env, id, &touch),
        None => Ok(false),
    }
}

/// `adb shell dumpsys activity`, which only the shell and the system can ask for.
pub fn dump<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: MainActivity<'local>,
    writer: PrintWriter<'local>,
) -> Result<()> {
    let Some((app, host)) = app::running().and_then(|app| Some((app.clone(), app.host(id)?)))
    else {
        return Ok(());
    };
    let line = env.new_string(host.report(app.report()))?;
    writer.println(env, &line)
}
