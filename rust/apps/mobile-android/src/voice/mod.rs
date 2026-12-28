//! Records and plays in a foreground service, and gives way to other apps.
//!
//! `model::voice` decides, the audio thread in `engine` moves the samples, and
//! this file does what Android needs in between. All of it but the audio thread
//! runs on the main thread. The sound is synthetic: the call engine is another
//! package's work.

mod engine;
mod notification;

use std::cell::{Cell, RefCell};

use jni::{
    Env,
    errors::Result,
    objects::{JObjectArray, JString},
    refs::{Global, Reference as _},
    sys::{jint, jlong},
};

use self::engine::Engine;
use crate::{
    android::*,
    model::voice::{Order, Phase, Reason, Voice, next, preferred},
    session,
};

const MICROPHONE: &str = "android.permission.RECORD_AUDIO";
const NOTIFICATIONS: &str = "android.permission.POST_NOTIFICATIONS";
/// The action on the notification's button.
const END: &str = "end";

// Values of public constants in the Android SDK.
const AUDIO_SERVICE: &str = "audio";
const FOREGROUND_SERVICE_TYPE_MICROPHONE: jint = 128;
const STOP_FOREGROUND_REMOVE: jint = 1;
const AUDIOFOCUS_GAIN_TRANSIENT: jint = 2;
const AUDIOFOCUS_REQUEST_GRANTED: jint = 1;
const MODE_NORMAL: jint = 0;
const MODE_IN_COMMUNICATION: jint = 3;
const USAGE_VOICE_COMMUNICATION: jint = 2;
const CONTENT_TYPE_SPEECH: jint = 1;

thread_local! {
    static STATE: Cell<Voice> = const { Cell::new(Voice {
        phase: Phase::Off,
        output: None,
        outputs: 0,
        hidden: false,
    }) };
    static CALL: RefCell<Option<Call>> = const { RefCell::new(None) };
}

/// What Android holds while audio is on.
struct Call {
    /// The service's own number, which its listeners carry.
    id: jlong,
    service: Global<Service<'static>>,
    manager: Global<AudioManager<'static>>,
    request: Global<AudioFocusRequest<'static>>,
    routes: Global<AudioRouteListener<'static>>,
    /// The output that the person chose, until it is gone.
    picked: Option<jint>,
    engine: Option<Engine>,
}

pub fn state() -> Voice {
    STATE.get()
}

fn change(env: &mut Env, change: impl FnOnce(&mut Voice)) -> Result<()> {
    let mut state = STATE.get();
    change(&mut state);
    if STATE.replace(state) == state {
        return Ok(());
    }
    for session in session::all() {
        if let Some(shown) = session.shown() {
            shown.audio_changed(env, &session)?;
        }
    }
    Ok(())
}

/// Asks for the microphone, and for a notification while it is on. Android
/// answers at once if the person decided before.
pub fn ask(env: &mut Env, activity: &Activity) -> Result<()> {
    let array = JObjectArray::<JString>::new(env, 2, JString::null())?;
    for (index, name) in [MICROPHONE, NOTIFICATIONS].into_iter().enumerate() {
        let name = env.new_string(name)?;
        array.set_element(env, index, &name)?;
    }
    activity.request_permissions(env, &array, 1)
}

pub fn answered(env: &mut Env, activity: &Activity, answers: &[(String, bool)]) -> Result<()> {
    // There is no answer if something interrupted the question.
    let microphone = answers.iter().find(|(name, _)| name == MICROPHONE);
    match microphone {
        Some((_, true)) => {
            let context: &Context = activity.as_ref();
            let intent = notification::service_intent(env, context, None)?;
            context.start_foreground_service(env, &intent)?;
            Ok(())
        }
        Some((_, false)) => change(env, |state| {
            state.phase = Phase::Stopped(Reason::MicrophoneDenied);
        }),
        None => Ok(()),
    }
}

/// Whether a service was started by the notification's button.
pub fn is_end(env: &mut Env, intent: &Intent) -> Result<bool> {
    let action = intent.get_action(env)?;
    Ok(!action.is_null() && action.try_to_string(env)? == END)
}

pub fn begin(env: &mut Env, id: jlong, service: &Service) -> Result<()> {
    let context: &Context = service.as_ref();
    let hidden = !notification::allowed(env, context)?;
    let started = notification::build(env, context, Phase::Live).and_then(|notification| {
        // Android ends an app that doesn't do this soon after every start.
        service.start_foreground(
            env,
            notification::ID,
            &notification,
            FOREGROUND_SERVICE_TYPE_MICROPHONE,
        )
    });
    if CALL.with_borrow(Option::is_some) {
        return started;
    }
    let refused = match started.and_then(|()| Call::start(env, id, service)) {
        Ok(true) => {
            return change(env, |state| {
                state.phase = Phase::Live;
                state.hidden = hidden;
            });
        }
        Ok(false) => Reason::Busy,
        Err(_) => {
            // Such as when the microphone was taken away again. The screen says so.
            env.exception_clear();
            Reason::Failed
        }
    };
    finish(env, Phase::Stopped(refused))?;
    service.stop_foreground(env, STOP_FOREGROUND_REMOVE)?;
    service.stop_self(env)
}

pub fn stop(env: &mut Env) -> Result<()> {
    finish(env, Phase::Off)
}

/// The service is gone, whoever ended it.
pub fn ended(env: &mut Env, id: jlong) -> Result<()> {
    if is_current(id) {
        finish(env, Phase::Off)
    } else {
        Ok(())
    }
}

pub fn failed(env: &mut Env, id: jlong) -> Result<()> {
    if is_current(id) {
        finish(env, Phase::Stopped(Reason::Failed))
    } else {
        Ok(())
    }
}

fn is_current(id: jlong) -> bool {
    CALL.with_borrow(|call| call.as_ref().is_some_and(|call| call.id == id))
}

/// Gives everything back to Android, and says how it ended.
fn finish(env: &mut Env, phase: Phase) -> Result<()> {
    let call = CALL.take();
    let released = match call {
        Some(call) => call.release(env),
        None => Ok(()),
    };
    change(env, |state| {
        *state = Voice {
            phase,
            ..Voice::default()
        };
    })?;
    released
}

pub fn focus_changed(env: &mut Env, id: jlong, gain: jint) -> Result<()> {
    if !is_current(id) {
        return Ok(());
    }
    let mut state = STATE.get();
    let Some(order) = state.focus(gain) else {
        return Ok(());
    };
    if order == Order::Stop {
        return finish(env, state.phase);
    }
    CALL.with_borrow(|call| {
        if let Some(engine) = call.as_ref().and_then(|call| call.engine.as_ref()) {
            engine.order(order);
        }
    });
    change(env, |now| now.phase = state.phase)?;
    let service = CALL.with_borrow(|call| match call {
        Some(call) => env.new_local_ref(&call.service).map(Some),
        None => Ok(None),
    })?;
    match service {
        Some(service) => notification::update(env, service.as_ref(), state.phase),
        None => Ok(()),
    }
}

/// Something was plugged in or removed. What the person chose stays, if it is
/// still there.
pub fn outputs_changed(env: &mut Env, id: jlong) -> Result<()> {
    if !is_current(id) {
        return Ok(());
    }
    let picked = CALL.with_borrow(|call| call.as_ref().and_then(|call| call.picked));
    route(env, |outputs| {
        let kept = outputs.iter().position(|&(id, _)| Some(id) == picked);
        let kinds: Vec<_> = outputs.iter().map(|&(_, kind)| kind).collect();
        kept.or_else(|| preferred(&kinds))
    })?;
    Ok(())
}

/// Goes to the next output.
pub fn switch_output(env: &mut Env) -> Result<()> {
    let picked = route(env, |outputs| {
        let current = STATE.get().output;
        let at = outputs.iter().find(|&&(_, kind)| Some(kind) == current);
        let ids: Vec<_> = outputs.iter().map(|&(id, _)| id).collect();
        next(&ids, at.map(|&(id, _)| id))
    })?;
    CALL.with_borrow_mut(|call| {
        if let Some(call) = call {
            call.picked = picked;
        }
    });
    Ok(())
}

/// Sends the sound to one of the outputs, each an id and a type. Returns its id.
fn route(
    env: &mut Env,
    choose: impl FnOnce(&[(jint, jint)]) -> Option<usize>,
) -> Result<Option<jint>> {
    let manager = CALL.with_borrow(|call| match call {
        Some(call) => env.new_local_ref(&call.manager).map(Some),
        None => Ok(None),
    })?;
    let Some(manager) = manager else {
        return Ok(None);
    };
    let list = manager.get_available_communication_devices(env)?;
    let mut devices = Vec::new();
    let mut outputs = Vec::new();
    for index in 0..list.size(env)? {
        let device = list.get(env, index)?;
        let device = env.cast_local::<AudioDeviceInfo>(device)?;
        outputs.push((device.get_id(env)?, device.get_type(env)?));
        devices.push(device);
    }
    let mut used = None;
    if let Some(index) = choose(&outputs)
        && manager.set_communication_device(env, &devices[index])?
    {
        used = Some(outputs[index]);
    }
    change(env, |state| {
        state.output = used.map(|(_, kind)| kind);
        state.outputs = outputs.len();
    })?;
    Ok(used.map(|(id, _)| id))
}

impl Call {
    /// False if another app keeps the audio, such as during a phone call.
    fn start(env: &mut Env, id: jlong, service: &Service) -> Result<bool> {
        let context: &Context = service.as_ref();
        let name = env.new_string(AUDIO_SERVICE)?;
        let manager = context.get_system_service(env, &name)?;
        let manager = env.cast_local::<AudioManager>(manager)?;
        let listener = AudioFocusListener::new(env, id, 0)?;
        let attributes = attributes(env)?;
        let request = AudioFocusRequestBuilder::new(env, AUDIOFOCUS_GAIN_TRANSIENT)?
            .set_audio_attributes(env, &attributes)?
            .set_on_audio_focus_change_listener(env, &listener)?
            .set_will_pause_when_ducked(env, true)?
            .build(env)?;
        if manager.request_audio_focus(env, &request)? != AUDIOFOCUS_REQUEST_GRANTED {
            return Ok(false);
        }
        let routes = AudioRouteListener::new(env, id, 0)?;
        let call = Self {
            id,
            service: env.new_global_ref(service)?,
            manager: env.new_global_ref(&manager)?,
            request: env.new_global_ref(&request)?,
            routes: env.new_global_ref(&routes)?,
            picked: None,
            engine: None,
        };
        // From here on, `finish` gives back whatever was taken.
        CALL.set(Some(call));
        manager.set_mode(env, MODE_IN_COMMUNICATION)?;
        let looper = Looper::get_main_looper(env)?;
        let handler = Handler::new(env, &looper)?;
        manager.register_audio_device_callback(env, &routes, &handler)?;
        outputs_changed(env, id)?;
        let notice = EngineNotice::new(env, id, 0)?;
        let engine = Engine::start(env, &handler, &notice)?;
        CALL.with_borrow_mut(|call| {
            if let Some(call) = call {
                call.engine = Some(engine);
            }
        });
        Ok(true)
    }

    fn release(self, env: &mut Env) -> Result<()> {
        // Stops the thread, which then lets go of the streams.
        drop(self.engine);
        self.manager
            .unregister_audio_device_callback(env, &self.routes)?;
        self.manager.clear_communication_device(env)?;
        self.manager.set_mode(env, MODE_NORMAL)?;
        self.manager
            .abandon_audio_focus_request(env, &self.request)?;
        self.service.stop_foreground(env, STOP_FOREGROUND_REMOVE)?;
        self.service.stop_self(env)
    }
}

/// Speech in a call, for focus and for playback.
fn attributes<'local>(env: &mut Env<'local>) -> Result<AudioAttributes<'local>> {
    AudioAttributesBuilder::new(env)?
        .set_usage(env, USAGE_VOICE_COMMUNICATION)?
        .set_content_type(env, CONTENT_TYPE_SPEECH)?
        .build(env)
}

/// Numbers for `adb shell dumpsys activity`.
pub fn report() -> impl Iterator<Item = (&'static str, u64)> {
    let state = STATE.get();
    let phase = match state.phase {
        Phase::Off => 0,
        Phase::Live => 1,
        Phase::Interrupted => 2,
        Phase::Stopped(_) => 3,
    };
    [
        ("audio", phase),
        ("outputs", state.outputs as u64),
        ("output", state.output.unwrap_or(0) as u64),
    ]
    .into_iter()
    .chain(engine::report())
}
