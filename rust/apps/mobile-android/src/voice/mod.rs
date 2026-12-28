//! Records and plays in a foreground service, and gives way to other apps.
//!
//! `model::voice` decides, the audio thread in `engine` moves the samples, and
//! this file does what Android needs in between. All of it but the audio thread
//! runs on the main thread. The sound is synthetic: the call engine is another
//! package's work.

mod engine;
pub mod notification;
pub mod output;

use std::cell::{Cell, RefCell};

use aulora_ui_android::Host;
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
    model::voice::{Choice, Order, Output, Phase, Reason, Voice, next},
};

/// Only in builds with calls. A permission that the manifest names and nobody has given also
/// keeps the app from asking the camera app for a photo.
pub const CAMERA: &str = "android.permission.CAMERA";
pub const MICROPHONE: &str = "android.permission.RECORD_AUDIO";
const NOTIFICATIONS: &str = "android.permission.POST_NOTIFICATIONS";
/// The action of the notification itself, which leads back to the audio screen.
const OPEN: &str = "audio";
/// The action on the notification's button.
const END: &str = "end";

// Values of public constants in the Android SDK.
pub const AUDIO_SERVICE: &str = "audio";
pub const FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK: jint = 2;
pub const FOREGROUND_SERVICE_TYPE_MICROPHONE: jint = 128;
pub const FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION: jint = 32;
/// Whatever the manifest says.
pub const FOREGROUND_SERVICE_TYPE_MANIFEST: jint = -1;
const STOP_FOREGROUND_REMOVE: jint = 1;
pub const AUDIOFOCUS_GAIN_TRANSIENT: jint = 2;
pub const AUDIOFOCUS_REQUEST_GRANTED: jint = 1;
pub const MODE_NORMAL: jint = 0;
pub const MODE_IN_COMMUNICATION: jint = 3;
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
    static LATE: Cell<u64> = const { Cell::new(0) };
    /// Whether this run has asked for notifications.
    static ASKED: Cell<bool> = const { Cell::new(false) };
}

/// What Android holds while audio is on.
struct Call {
    /// The service's own number, which its listeners carry.
    id: jlong,
    service: Global<Service<'static>>,
    manager: Global<AudioManager<'static>>,
    request: Global<AudioFocusRequest<'static>>,
    routes: Option<Global<AudioRouteListener<'static>>>,
    changes: Option<Global<OutputListener<'static>>>,
    choice: Choice,
    engine: Option<Engine>,
    /// It is ending, and this is what to say then.
    ending: Option<Phase>,
}

/// Marks the answers to the trial's questions.
const ASKS: jint = 1;

/// Takes one step of cleaning up, whatever happened before it and whatever comes of it.
/// The steps after it are as important.
pub fn tidy<T>(env: &mut Env, step: impl FnOnce(&mut Env) -> Result<T>) {
    env.exception_clear();
    if step(env).is_err() {
        env.exception_clear();
    }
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
    // The audio screen may be open.
    Host::refresh_all(env)
}

/// Asks for the microphone. Android answers at once if the person decided before.
pub fn ask(env: &mut Env, activity: &Activity) -> Result<()> {
    request(env, activity, MICROPHONE, ASKS)
}

/// Android gives the answer to the activity, with the number `code`.
pub fn request(env: &mut Env, activity: &Activity, permission: &str, code: jint) -> Result<()> {
    let permission = env.new_string(permission)?;
    let array = JObjectArray::<JString>::new(env, 1, &permission)?;
    activity.request_permissions(env, &array, code)
}

/// Asks for the notification that shows while the microphone is on. Sound never waits for the
/// answer, and Android repeats the question after a first no, so each run asks once at most.
pub fn ask_for_notifications(env: &mut Env, activity: &Activity, code: jint) -> Result<()> {
    // Before Android 13, notifications are allowed until someone turns them off.
    if !since(33) || ASKED.get() || notification::allowed(env, activity.as_ref())? {
        return Ok(());
    }
    ASKED.set(true);
    request(env, activity, NOTIFICATIONS, code)
}

pub fn answered(env: &mut Env, activity: &Activity, answers: &[(String, bool)]) -> Result<()> {
    // There is no answer if something interrupted the question.
    let said = |wanted: &str| answers.iter().find(|(name, _)| name == wanted);
    if said(NOTIFICATIONS).is_some() {
        return notifications_answered(env, activity);
    }
    match said(MICROPHONE) {
        Some((_, true)) => {
            let context: &Context = activity.as_ref();
            let started = notification::service_intent(env, context, None)
                .and_then(|intent| context.start_foreground_service(env, &intent).map(drop));
            if started.is_err() {
                // Android has rules for when a service may start, and they change.
                env.exception_clear();
                return change(env, |state| state.phase = Phase::Stopped(Reason::Refused));
            }
            ask_for_notifications(env, activity, ASKS)
        }
        Some((_, false)) => change(env, |state| {
            state.phase = Phase::Stopped(Reason::MicrophoneDenied);
        }),
        None => Ok(()),
    }
}

/// Usually sound is on by now. If it isn't, it finds out itself when it begins.
fn notifications_answered(env: &mut Env, activity: &Activity) -> Result<()> {
    if CALL.with_borrow(Option::is_none) {
        return Ok(());
    }
    let context: &Context = activity.as_ref();
    let allowed = notification::allowed(env, context)?;
    change(env, |state| state.hidden = !allowed)?;
    if !allowed {
        return Ok(());
    }
    // Android didn't show the one that is there already.
    notification::update(env, context, STATE.get().phase)
}

/// Whether a service was started by the notification's button.
pub fn is_end(env: &mut Env, intent: &Intent) -> Result<bool> {
    has_action(env, intent, END)
}

/// Whether an activity was opened by the notification.
pub fn is_open(env: &mut Env, intent: &Intent) -> Result<bool> {
    has_action(env, intent, OPEN)
}

fn has_action(env: &mut Env, intent: &Intent, wanted: &str) -> Result<bool> {
    let action = intent.get_action(env)?;
    Ok(!action.is_null() && action.try_to_string(env)? == wanted)
}

pub fn begin(env: &mut Env, id: jlong, service: &Service) -> Result<()> {
    let context: &Context = service.as_ref();
    let hidden = !notification::allowed(env, context)?;
    let started = notification::of_trial(env, context, Phase::Live).and_then(|notification| {
        // Android 11 brought the type for the microphone.
        let kind = if since(30) {
            FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK | FOREGROUND_SERVICE_TYPE_MICROPHONE
        } else {
            FOREGROUND_SERVICE_TYPE_MANIFEST
        };
        // Android ends an app that doesn't do this soon after every start.
        service.start_foreground(env, notification::ID, &notification, kind)
    });
    if CALL.with_borrow(Option::is_some) {
        if started.is_err() {
            env.exception_clear();
        }
        return Ok(());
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
    if CALL.with_borrow(Option::is_none) {
        leave_foreground(env, service);
    }
    end(env, Phase::Stopped(refused))
}

pub fn leave_foreground(env: &mut Env, service: &Service) {
    tidy(env, |env| {
        service.stop_foreground(env, STOP_FOREGROUND_REMOVE)
    });
    tidy(env, |env| service.stop_self(env));
}

pub fn stop(env: &mut Env) -> Result<()> {
    end(env, Phase::Off)
}

/// The service is gone. Usually because the audio had ended, and else whoever ended it.
pub fn ended(env: &mut Env, id: jlong) -> Result<()> {
    let is_on = CALL.with_borrow(|call| call.as_ref().is_some_and(|call| call.id == id));
    if is_on { end(env, Phase::Off) } else { Ok(()) }
}

/// The audio thread has released the microphone and the speaker, and is done.
pub fn engine_ended(env: &mut Env, id: jlong) -> Result<()> {
    if !is_current(id) {
        return Ok(());
    }
    let engine = CALL.with_borrow_mut(|call| call.as_mut().and_then(|call| call.engine.take()));
    let failed = engine.is_some_and(|engine| engine.failed());
    release(
        env,
        if failed {
            Phase::Stopped(Reason::Failed)
        } else {
            Phase::Off
        },
    )
}

/// Whether a callback is about the audio that is on now. Otherwise it came too late,
/// which is counted.
fn is_current(id: jlong) -> bool {
    let current = CALL.with_borrow(|call| call.as_ref().is_some_and(|call| call.id == id));
    if !current {
        LATE.set(LATE.get() + 1);
    }
    current
}

/// Ends the sound, and says `phase` once that is true. Until the audio thread is done,
/// the microphone may be on, and the notification has to stay.
fn end(env: &mut Env, phase: Phase) -> Result<()> {
    let waits = CALL.with_borrow_mut(|call| {
        let Some(call) = call else { return false };
        // The first reason is the one that explains it.
        call.ending.get_or_insert(phase);
        if let Some(engine) = &call.engine {
            engine.order(Order::Stop);
        }
        call.engine.is_some()
    });
    if waits {
        change(env, |state| state.phase = Phase::Stopping)
    } else {
        release(env, phase)
    }
}

/// Gives everything back to Android, and says how it ended.
fn release(env: &mut Env, phase: Phase) -> Result<()> {
    let call = CALL.take();
    let phase = call.as_ref().and_then(|call| call.ending).unwrap_or(phase);
    if let Some(call) = call {
        call.release(env);
    }
    change(env, |state| {
        *state = Voice {
            phase,
            ..Voice::default()
        };
    })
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
        return end(env, state.phase);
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

/// Something was plugged in or removed.
pub fn outputs_changed(env: &mut Env, id: jlong) -> Result<()> {
    if !is_current(id) {
        return Ok(());
    }
    let current = STATE.get().output;
    route(env, |outputs, choice| choice.among(outputs, current))
}

/// Goes to the next output.
pub fn switch_output(env: &mut Env) -> Result<()> {
    let current = STATE.get().output.map(|output| output.id);
    route(env, |outputs, choice| {
        let ids: Vec<_> = outputs.iter().map(|output| output.id).collect();
        let next = next(&ids, current)?;
        choice.picked = Some(ids[next]);
        Some(next)
    })
}

/// Android changed the output, now or some time after it was asked to.
pub fn output_confirmed(env: &mut Env, id: jlong) -> Result<()> {
    if !is_current(id) {
        return Ok(());
    }
    match manager(env)? {
        Some(manager) => show_output(env, &manager, STATE.get().outputs),
        None => Ok(()),
    }
}

fn manager<'local>(env: &mut Env<'local>) -> Result<Option<AudioManager<'local>>> {
    CALL.with_borrow(|call| match call {
        Some(call) => env.new_local_ref(&call.manager).map(Some),
        None => Ok(None),
    })
}

/// Asks for one of the outputs, and shows the one that Android then uses.
fn route(
    env: &mut Env,
    choose: impl FnOnce(&[Output], &mut Choice) -> Option<usize>,
) -> Result<()> {
    let Some(manager) = manager(env)? else {
        return Ok(());
    };
    let devices = output::available(env, &manager)?;
    let outputs: Vec<Output> = devices.iter().map(|(output, _)| *output).collect();
    let chosen = CALL.with_borrow_mut(|call| {
        let call = call.as_mut()?;
        choose(&outputs, &mut call.choice)
    });
    if let Some(index) = chosen {
        output::choose(env, &manager, &devices[index])?;
    }
    show_output(env, &manager, outputs.len())
}

fn show_output(env: &mut Env, manager: &AudioManager, outputs: usize) -> Result<()> {
    let output = output::current(env, manager)?;
    change(env, |state| {
        state.output = output;
        state.outputs = outputs;
    })
}

impl Call {
    /// False if another app keeps the audio, such as during a phone call. After an
    /// error, whatever was taken by then is in [`CALL`], and [`end`] gives it back.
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
        let call = Self {
            id,
            service: env.new_global_ref(service)?,
            manager: env.new_global_ref(&manager)?,
            request: env.new_global_ref(&request)?,
            routes: None,
            changes: None,
            choice: Choice::default(),
            engine: None,
            ending: None,
        };
        if manager.request_audio_focus(env, &request)? != AUDIOFOCUS_REQUEST_GRANTED {
            return Ok(false);
        }
        CALL.set(Some(call));
        manager.set_mode(env, MODE_IN_COMMUNICATION)?;
        let looper = Looper::get_main_looper(env)?;
        let handler = Handler::new(env, &looper)?;
        let routes = AudioRouteListener::new(env, id, 0)?;
        let kept = env.new_global_ref(&routes)?;
        Self::update(|call| call.routes = Some(kept));
        manager.register_audio_device_callback(env, &routes, &handler)?;
        let changes = output::listen(env, context, &manager, id)?;
        Self::update(|call| call.changes = changes);
        outputs_changed(env, id)?;
        let notice = EngineNotice::new(env, id, 0)?;
        let engine = Engine::start(env, &handler, &notice)?;
        Self::update(|call| call.engine = Some(engine));
        Ok(true)
    }

    fn update(change: impl FnOnce(&mut Self)) {
        CALL.with_borrow_mut(|call| {
            if let Some(call) = call {
                change(call);
            }
        });
    }

    /// Every step on its own, because one that fails must not keep the microphone's
    /// notification, the audio focus or the call mode.
    fn release(self, env: &mut Env) {
        if let Some(routes) = &self.routes {
            tidy(env, |env| {
                self.manager.unregister_audio_device_callback(env, routes)
            });
        }
        output::release(env, &self.manager, self.changes.as_ref());
        tidy(env, |env| self.manager.set_mode(env, MODE_NORMAL));
        tidy(env, |env| {
            self.manager.abandon_audio_focus_request(env, &self.request)
        });
        leave_foreground(env, &self.service);
    }
}

/// Speech in a call, for focus and for playback.
pub fn attributes<'local>(env: &mut Env<'local>) -> Result<AudioAttributes<'local>> {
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
        Phase::Stopping => 4,
    };
    [
        ("audio", phase),
        ("audio_late", LATE.get()),
        ("outputs", state.outputs as u64),
        ("output", state.output.map_or(0, |output| output.id as u64)),
    ]
    .into_iter()
    .chain(engine::report())
}
