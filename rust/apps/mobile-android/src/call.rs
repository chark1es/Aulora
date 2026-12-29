//! What Android needs while someone is in a call: a service in the foreground with its
//! notification, the sound's focus, and where the sound goes. Without the service, Android would
//! take the microphone away as soon as another app is in front.
//!
//! The call itself is `aulora-screens`' business, and libwebrtc has the microphone and the
//! speaker. [`follow`] runs after everything that happened, and brings the service in line with
//! the call that there is. All of it runs on the main thread.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use aulora_screens::{
    alerts::Allowed,
    calling::{self, Act, Call, Sound},
};
use jni::{
    Env,
    errors::Result,
    refs::{Global, Reference as _},
    sys::{jint, jlong},
};

use crate::{
    android::*,
    app::{self, App},
    model::voice::{Choice, Output, next, output_name, sound},
    notices, screen,
    voice::{self, notification, output, tidy},
};

/// The number of the notification. The trial has another one.
const NOTICE: jint = 2;
/// Of its own, because Android lets an app make a channel quieter and never louder again. In the
/// one of [`crate::notices`] no other call would ring after this.
const CHANNEL: &str = "ongoing-call";

/// What the notification itself does in the activity: it opens the call.
pub const OPEN: &str = "call";
// What the service is told, by the app and by the buttons of the notification. Those of the buttons
// have the number of their call behind them: see [`says`].
const BEGIN: &str = "call-begin";
pub const MUTE: &str = "call-mute";
pub const UNMUTE: &str = "call-unmute";
const UNSHARE: &str = "call-unshare";
pub const LEAVE: &str = "call-leave";

// Which question an answer is for.
const ASKS_MICROPHONE: jint = 2;
const ASKS_NOTIFICATIONS: jint = 3;
const ASKS_CAMERA: jint = 4;
const ASKS_PHOTO: jint = 5;

/// When to try again, in milliseconds, to show something that Android has refused.
pub const AGAIN: u64 = 2_000;

/// What others see while the phone's screen is shared.
const SHARES: &str = "Others see your screen.";
const REFUSED: &str = "Android didn’t let the call begin. Open Aulora and try again.";
const INTERRUPTED: &str = "Something else has the sound now.";

// Values of public constants in the Android SDK.
const PERMISSION_GRANTED: jint = 0;
const AUDIOFOCUS_REQUEST_DELAYED: jint = 2;

thread_local! {
    static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
    /// The service was asked for, and hasn't begun.
    static STARTS: Cell<bool> = const { Cell::new(false) };
    /// Someone is being asked for the microphone. Android takes one question at a time.
    static ASKS: Cell<bool> = const { Cell::new(false) };
    /// Someone was asked for the camera because of a photo since the app started.
    static ASKED_FOR_PHOTO: Cell<bool> = const { Cell::new(false) };
}

/// What Android holds during a call.
struct Held {
    /// The service's own number, which its listeners carry.
    id: jlong,
    service: Global<Service<'static>>,
    manager: Global<AudioManager<'static>>,
    request: Global<AudioFocusRequest<'static>>,
    routes: Option<Global<AudioRouteListener<'static>>>,
    changes: Option<Global<OutputListener<'static>>>,
    choice: Choice,
    /// The one that Android says it uses.
    output: Option<Output>,
    /// What Android shows. Nothing if it has refused it.
    notice: Option<Notice>,
    /// It has refused another one, and when.
    refused: Option<Instant>,
}

/// What the notification says.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Notice {
    /// Which call its buttons are for: [`Call::turn`].
    turn: u64,
    title: String,
    text: String,
    /// What the button about the microphone does, if there is one.
    mute: Option<bool>,
    /// Whether the service may use the microphone.
    records: bool,
    /// Whether it records the screen, or is about to.
    shares: bool,
}

/// Behind another app nobody can hold the button.
const HOLDS: &str = "The others hear you while you hold the button in the call.";

impl Notice {
    /// `allowed` says whether the app may use the microphone. Without that, nobody can be asked
    /// from a notification, so it has no button for it.
    fn of(call: &Call, allowed: bool, shares: bool) -> Self {
        let how = if call.is_interrupted {
            INTERRUPTED
        } else {
            call.state.unwrap_or(if call.is_muted {
                "You’re muted."
            } else if call.holds {
                HOLDS
            } else {
                "The others can hear you."
            })
        };
        let transcript = call.transcript.map(|about| about.sentence);
        let parts = [shares.then_some(SHARES), Some(how), transcript];
        Self {
            turn: call.turn,
            title: call.title.clone(),
            text: parts.into_iter().flatten().collect::<Vec<_>>().join(" "),
            mute: allowed.then_some(!call.is_muted),
            records: allowed,
            shares,
        }
    }

    fn build<'local>(
        &self,
        env: &mut Env<'local>,
        context: &Context,
    ) -> Result<Notification<'local>> {
        let open = env.new_string(OPEN)?;
        let open = notification::intent::<MainActivity>(env, context)?.set_action(env, &open)?;
        let mut buttons = Vec::new();
        match self.mute {
            Some(true) => buttons.push(("Mute", MUTE)),
            Some(false) => buttons.push(("Unmute", UNMUTE)),
            None => {}
        }
        if self.shares {
            buttons.push(("Stop sharing", UNSHARE));
        }
        buttons.push(("Leave call", LEAVE));
        let buttons = buttons.into_iter();
        let buttons: Vec<_> = buttons
            .map(|(name, action)| (name, says(action, self.turn)))
            .collect();
        let buttons: Vec<_> = buttons
            .iter()
            .map(|(name, action)| (*name, action.as_str()))
            .collect();
        let content = notification::Content {
            channel: (CHANNEL, "Ongoing calls"),
            title: &self.title,
            text: &self.text,
            open,
            buttons: &buttons,
        };
        notification::build(env, context, &content)
    }

    /// Android ends an app that doesn't do this soon after it has asked for a service.
    fn promote(&self, env: &mut Env, service: &Service) -> Result<()> {
        let notice = self.build(env, service.as_ref())?;
        // Android 11 brought the type for the microphone, and Android 14 refuses it to an app
        // that may not use that. Whoever says no can still listen.
        let kind = if since(30) {
            let mut kind = voice::FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK;
            if self.records {
                kind |= voice::FOREGROUND_SERVICE_TYPE_MICROPHONE;
            }
            if self.shares {
                // Only after someone has allowed it, or Android 14 ends the app.
                kind |= voice::FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION;
            }
            kind
        } else {
            voice::FOREGROUND_SERVICE_TYPE_MANIFEST
        };
        service.start_foreground(env, NOTICE, &notice, kind)
    }
}

/// What a button outside of the app tells the service. Android can deliver it when that call is over
/// and the next one is there, so it says which one it means.
pub fn says(action: &str, turn: u64) -> String {
    format!("{action} {turn}")
}

/// What a button wants, and of which call. Nothing if it is none of ours.
fn wanted(action: &str) -> Option<(Act, u64)> {
    let (action, turn) = action.split_once(' ')?;
    let act = match action {
        MUTE => Act::Mute(true),
        UNMUTE => Act::Mute(false),
        UNSHARE => Act::Share(false),
        LEAVE => Act::Leave,
        _ => return None,
    };
    Some((act, turn.parse().ok()?))
}

fn is_held() -> bool {
    HELD.with_borrow(Option::is_some)
}

/// Whether a callback is about the call. The trial uses the same service.
pub fn is_mine(id: jlong) -> bool {
    HELD.with_borrow(|held| held.as_ref().is_some_and(|held| held.id == id))
}

/// Whether the app may use the microphone or the camera now.
fn is_allowed(env: &mut Env, context: &Context, permission: &str) -> Result<bool> {
    let permission = env.new_string(permission)?;
    Ok(context.check_self_permission(env, &permission)? == PERMISSION_GRANTED)
}

/// The call that someone is in or comes into.
fn current(app: &App) -> Option<Call> {
    app.call().filter(Call::is_on)
}

/// Starts the service when a call begins, keeps its notification as the call is, and ends it
/// with the call.
pub fn follow(env: &mut Env, app: &Rc<App>) -> Result<()> {
    match (current(app), is_held()) {
        (Some(call), true) => update(env, &call),
        (Some(_), false) => start(env, app),
        (None, true) => {
            release(env);
            Ok(())
        }
        (None, false) => Ok(()),
    }
}

fn start(env: &mut Env, app: &Rc<App>) -> Result<()> {
    let Some(host) = app.front() else {
        return Ok(());
    };
    if STARTS.replace(true) {
        return Ok(());
    }
    let context: &Context = host.activity.as_ref();
    let started = notification::service_intent(env, context, Some(BEGIN))
        .and_then(|intent| context.start_foreground_service(env, &intent).map(drop));
    if started.is_ok() {
        return Ok(());
    }
    // Android has rules for when a service may start, and they change.
    env.exception_clear();
    STARTS.set(false);
    app.leave_call(env, Some(REFUSED))
}

fn update(env: &mut Env, call: &Call) -> Result<()> {
    let service = HELD.with_borrow(|held| match held {
        Some(held) => env.new_local_ref(&held.service).map(Some),
        None => Ok(None),
    })?;
    let Some(service) = service else {
        return Ok(());
    };
    let context: &Context = service.as_ref();
    let allowed = is_allowed(env, context, voice::MICROPHONE)?;
    let new = Notice::of(call, allowed, screen::is_held());
    let (old, refused) = HELD.with_borrow(|held| {
        let held = held.as_ref();
        held.map_or((None, None), |held| (held.notice.clone(), held.refused))
    });
    let is_early = refused.is_some_and(|at| at.elapsed() < Duration::from_millis(AGAIN));
    if old.as_ref() == Some(&new) {
        Held::update(|held| held.refused = None);
        return Ok(());
    }
    if is_early {
        return Ok(());
    }
    let shown = if old.is_some_and(|old| (old.records, old.shares) == (new.records, new.shares)) {
        new.build(env, context)
            .and_then(|notice| notification::show(env, context, NOTICE, &notice))
    } else {
        new.promote(env, &service)
    };
    let is_shown = shown.is_ok();
    if !is_shown {
        // The call goes on with the notification that there is, and this one is tried again.
        env.exception_clear();
    }
    Held::update(|held| {
        held.refused = (!is_shown).then(Instant::now);
        if is_shown {
            held.notice = Some(new);
        }
    });
    Ok(())
}

/// Whether Android has to be asked again to show how the call is.
pub fn is_refused() -> bool {
    HELD.with_borrow(|held| held.as_ref().is_some_and(|held| held.refused.is_some()))
}

/// Android started the service. False if that wasn't for a call.
pub fn began(env: &mut Env, id: jlong, service: &Service, intent: &Intent) -> Result<bool> {
    if intent.is_null() {
        return Ok(false);
    }
    let action = intent.get_action(env)?;
    if action.is_null() {
        return Ok(false);
    }
    let action = action.try_to_string(env)?;
    if action == BEGIN {
        return begin(env, id, service).map(|()| true);
    }
    let Some((act, turn)) = wanted(&action) else {
        return Ok(false);
    };
    match app::running() {
        Some(app) if is_mine(id) => {
            // Nobody has seen buttons for the next one yet.
            if current(&app).is_some_and(|call| call.turn == turn) {
                app.act_in_call(env, act)?;
            }
        }
        // A notification of a process that has ended, whose service Android started for this.
        _ => service.stop_self(env)?,
    }
    Ok(true)
}

fn begin(env: &mut Env, id: jlong, service: &Service) -> Result<()> {
    STARTS.set(false);
    let context: &Context = service.as_ref();
    let app = app::running();
    let call = app.as_ref().and_then(|app| current(app));
    let allowed = is_allowed(env, context, voice::MICROPHONE)?;
    let notice = match &call {
        Some(call) => Notice::of(call, allowed, screen::is_held()),
        // It has ended meanwhile, and Android wants to see a notification all the same.
        None => Notice {
            turn: 0,
            title: "Call".into(),
            text: "The call has ended.".into(),
            mute: None,
            records: false,
            shares: false,
        },
    };
    let promoted = notice.promote(env, service);
    let (Some(app), Some(_)) = (app, call) else {
        if promoted.is_err() {
            env.exception_clear();
        }
        voice::leave_foreground(env, service);
        return Ok(());
    };
    if is_held() {
        return promoted;
    }
    let begun = promoted.and_then(|()| Held::take(env, id, service, notice));
    let Ok(sound) = begun else {
        env.exception_clear();
        if is_held() {
            release(env);
        } else {
            voice::leave_foreground(env, service);
        }
        return app.leave_call(env, Some(REFUSED));
    };
    if allowed {
        // Nobody has to be asked, also when they unmute from the notification.
        app.microphone(env, true)?;
    }
    app.call_sound(env, sound)?;
    outputs_changed(env, id)?;
    ask_for_notifications(env, &app)
}

impl Held {
    /// Asks for the sound. After an error, whatever was taken by then is in [`HELD`].
    fn take(env: &mut Env, id: jlong, service: &Service, notice: Notice) -> Result<Sound> {
        let context: &Context = service.as_ref();
        let name = env.new_string(voice::AUDIO_SERVICE)?;
        let manager = context.get_system_service(env, &name)?;
        let manager = env.cast_local::<AudioManager>(manager)?;
        let listener = AudioFocusListener::new(env, id, 0)?;
        let attributes = voice::attributes(env)?;
        // During a phone call Android gives the sound later, and says when.
        let request = AudioFocusRequestBuilder::new(env, voice::AUDIOFOCUS_GAIN_TRANSIENT)?
            .set_audio_attributes(env, &attributes)?
            .set_accepts_delayed_focus_gain(env, true)?
            .set_on_audio_focus_change_listener(env, &listener)?
            .set_will_pause_when_ducked(env, true)?
            .build(env)?;
        let answer = manager.request_audio_focus(env, &request)?;
        HELD.set(Some(Self {
            id,
            service: env.new_global_ref(service)?,
            manager: env.new_global_ref(&manager)?,
            request: env.new_global_ref(&request)?,
            routes: None,
            changes: None,
            choice: Choice::default(),
            output: None,
            notice: Some(notice),
            refused: None,
        }));
        let sound = match answer {
            voice::AUDIOFOCUS_REQUEST_GRANTED => Sound::Began,
            AUDIOFOCUS_REQUEST_DELAYED => Sound::Interrupted,
            _ => return Ok(Sound::Ended),
        };
        if sound == Sound::Began {
            manager.set_mode(env, voice::MODE_IN_COMMUNICATION)?;
        }
        let looper = Looper::get_main_looper(env)?;
        let handler = Handler::new(env, &looper)?;
        let routes = AudioRouteListener::new(env, id, 0)?;
        let kept = env.new_global_ref(&routes)?;
        Self::update(|held| held.routes = Some(kept));
        manager.register_audio_device_callback(env, &routes, &handler)?;
        let changes = output::listen(env, context, &manager, id)?;
        Self::update(|held| held.changes = changes);
        Ok(sound)
    }

    fn update(change: impl FnOnce(&mut Self)) {
        HELD.with_borrow_mut(|held| {
            if let Some(held) = held {
                change(held);
            }
        });
    }
}

/// Gives everything back to Android. Every step on its own, because one that fails must not
/// keep the notification, the focus or the call mode.
fn release(env: &mut Env) {
    let Some(held) = HELD.take() else { return };
    if let Some(routes) = &held.routes {
        tidy(env, |env| {
            held.manager.unregister_audio_device_callback(env, routes)
        });
    }
    output::release(env, &held.manager, held.changes.as_ref());
    tidy(env, |env| held.manager.set_mode(env, voice::MODE_NORMAL));
    tidy(env, |env| {
        held.manager.abandon_audio_focus_request(env, &held.request)
    });
    voice::leave_foreground(env, &held.service);
}

/// The service is gone. Usually because the call had ended, and else whoever stopped it.
pub fn ended(env: &mut Env, id: jlong) -> Result<()> {
    if !is_mine(id) {
        return Ok(());
    }
    release(env);
    match app::running() {
        Some(app) => app.leave_call(env, None),
        None => Ok(()),
    }
}

pub fn focus_changed(env: &mut Env, change: jint) -> Result<()> {
    match (app::running(), sound(change)) {
        (Some(app), Some(sound)) => now_has(env, &app, sound),
        _ => Ok(()),
    }
}

/// Asks for the sound again, after something else had it. Whoever took it for a moment can forget
/// to give it back, and Android would wait for that for ever. During a phone call it says no.
pub fn take_back(env: &mut Env, app: &Rc<App>) -> Result<()> {
    let asks = HELD.with_borrow(|held| {
        let held = held.as_ref()?;
        let both = env.new_local_ref(&held.manager).and_then(|manager| {
            let request = env.new_local_ref(&held.request)?;
            Ok((manager, request))
        });
        Some(both)
    });
    // Not while it is borrowed, because Android can answer at once.
    let Some((manager, request)) = asks.transpose()? else {
        return Ok(());
    };
    let answer = manager.request_audio_focus(env, &request)?;
    let sound = if answer == voice::AUDIOFOCUS_REQUEST_GRANTED {
        Sound::Returned
    } else {
        Sound::Interrupted
    };
    now_has(env, app, sound)
}

fn now_has(env: &mut Env, app: &Rc<App>, sound: Sound) -> Result<()> {
    if sound == Sound::Returned
        && let Some(manager) = manager(env)?
    {
        // A phone call had its own.
        manager.set_mode(env, voice::MODE_IN_COMMUNICATION)?;
    }
    app.call_sound(env, sound)?;
    if sound == Sound::Returned {
        route(env, |outputs, choice, current| {
            choice.among(outputs, current)
        })?;
    }
    Ok(())
}

/// Something was plugged in or removed.
pub fn outputs_changed(env: &mut Env, id: jlong) -> Result<()> {
    if !is_mine(id) {
        return Ok(());
    }
    route(env, |outputs, choice, current| {
        choice.among(outputs, current)
    })
}

/// Goes to the next output.
pub fn switch_output(env: &mut Env) -> Result<()> {
    route(env, |outputs, choice, current| {
        let ids: Vec<_> = outputs.iter().map(|output| output.id).collect();
        let next = next(&ids, current.map(|output| output.id))?;
        choice.picked = Some(ids[next]);
        Some(next)
    })
}

/// Android changed the output, now or some time after it was asked to.
pub fn output_confirmed(env: &mut Env) -> Result<()> {
    match manager(env)? {
        Some(manager) => tell_outputs(env, &manager),
        None => Ok(()),
    }
}

fn manager<'local>(env: &mut Env<'local>) -> Result<Option<AudioManager<'local>>> {
    HELD.with_borrow(|held| match held {
        Some(held) => env.new_local_ref(&held.manager).map(Some),
        None => Ok(None),
    })
}

/// Asks for one of the outputs, and tells which one Android then uses.
fn route(
    env: &mut Env,
    choose: impl FnOnce(&[Output], &mut Choice, Option<Output>) -> Option<usize>,
) -> Result<()> {
    let Some(manager) = manager(env)? else {
        return Ok(());
    };
    let devices = output::available(env, &manager)?;
    let outputs: Vec<Output> = devices.iter().map(|(output, _)| *output).collect();
    let chosen = HELD.with_borrow_mut(|held| {
        let held = held.as_mut()?;
        choose(&outputs, &mut held.choice, held.output)
    });
    if let Some(index) = chosen {
        output::choose(env, &manager, &devices[index])?;
    }
    tell_outputs(env, &manager)
}

fn tell_outputs(env: &mut Env, manager: &AudioManager) -> Result<()> {
    let devices = output::available(env, manager)?;
    let current = output::current(env, manager)?;
    Held::update(|held| held.output = current);
    let outputs = devices.iter().map(|(output, _)| calling::Output {
        id: output.id,
        name: output_name(output.kind).into(),
    });
    let outputs = outputs.collect();
    match app::running() {
        Some(app) => app.outputs(env, outputs, current.map(|output| output.id)),
        None => Ok(()),
    }
}

/// Whether one of Android's questions stands over the app. Going there isn't leaving it.
pub fn is_asking() -> bool {
    ASKS.get() || screen::is_asking()
}

/// Someone wants to be heard. Android asks once, and later only in its settings.
pub fn ask_for_microphone(env: &mut Env, app: &Rc<App>, activity: &Activity) -> Result<()> {
    if is_allowed(env, activity.as_ref(), voice::MICROPHONE)? {
        return app.microphone(env, true);
    }
    ASKS.set(true);
    voice::request(env, activity, voice::MICROPHONE, ASKS_MICROPHONE)
}

/// Someone wants to be seen. Also when Android was asked before, because people change it in its
/// settings.
pub fn ask_for_camera(env: &mut Env, app: &Rc<App>, activity: &Activity) -> Result<()> {
    if is_allowed(env, activity.as_ref(), voice::CAMERA)? {
        return app.camera(env, true);
    }
    ASKS.set(true);
    voice::request(env, activity, voice::CAMERA, ASKS_CAMERA)
}

/// Whether someone can take a photo with the phone's camera app. In a build with calls Android
/// allows even that only to an app that may use the camera itself.
pub fn can_take_photo(env: &mut Env, activity: &Activity) -> Result<bool> {
    Ok(!cfg!(feature = "calls") || is_allowed(env, activity.as_ref(), voice::CAMERA)?)
}

/// Asks for the camera before someone adds a photo. False if they were asked already, and then
/// there are only the files.
pub fn ask_for_photo(env: &mut Env, activity: &Activity) -> Result<bool> {
    if ASKED_FOR_PHOTO.replace(true) {
        return Ok(false);
    }
    voice::request(env, activity, voice::CAMERA, ASKS_PHOTO).map(|()| true)
}

/// Asks for the notification, which has the shortest way to leave. The call never waits for the
/// answer. Whoever was asked before, here or in the settings, isn't asked again.
fn ask_for_notifications(env: &mut Env, app: &Rc<App>) -> Result<()> {
    let Some(host) = app.front() else {
        return Ok(());
    };
    if ASKS.get() || !is_held() {
        return Ok(());
    }
    let files = app.notice_files();
    if notices::allowed(env, host.activity.as_ref(), files)? != Allowed::NotAsked {
        return Ok(());
    }
    voice::request(env, &host.activity, notices::PERMISSION, ASKS_NOTIFICATIONS)?;
    files.asked();
    Ok(())
}

/// What someone answered. There are no `results` if something interrupted the question, and it
/// comes again when they want to be heard.
pub fn answered(env: &mut Env, app: &Rc<App>, code: jint, results: &[jint]) -> Result<()> {
    match (code, results.first()) {
        (ASKS_MICROPHONE, answer) => {
            ASKS.set(false);
            if let Some(answer) = answer {
                app.microphone(env, *answer == PERMISSION_GRANTED)?;
            }
            ask_for_notifications(env, app)
        }
        (ASKS_CAMERA, answer) => {
            ASKS.set(false);
            if let Some(answer) = answer {
                app.camera(env, *answer == PERMISSION_GRANTED)?;
            }
            ask_for_notifications(env, app)
        }
        // Whatever they said, they still want to add something.
        (ASKS_PHOTO, _) => app.attach_now(env),
        (ASKS_NOTIFICATIONS, Some(&PERMISSION_GRANTED)) => {
            // Android didn't show the one that is there already.
            Held::update(|held| held.notice = None);
            follow(env, app)
        }
        _ => Ok(()),
    }
}

/// Numbers for `adb shell dumpsys activity`.
pub fn report() -> [(&'static str, u64); 2] {
    #[cfg(all(feature = "calls", target_os = "android"))]
    let turn = crate::camera::turn();
    #[cfg(not(all(feature = "calls", target_os = "android")))]
    let turn = 0_u8;
    [("call", is_held().into()), ("camera_turn", turn.into())]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call() -> Call {
        Call {
            account: 1,
            turn: 1,
            title: "general".into(),
            state: None,
            since: None,
            people: vec![],
            stage: vec![],
            is_muted: true,
            is_deafened: false,
            holds: false,
            is_talking: false,
            is_reduced: false,
            camera: None,
            can_float: false,
            screen: None,
            is_interrupted: false,
            wants_microphone: false,
            transcript: None,
            question: None,
            ended: None,
            goes_on: true,
            outputs: vec![],
            output: None,
        }
    }

    #[test]
    fn the_notification_says_whether_the_others_can_hear() {
        let muted = Notice::of(&call(), true, false);
        assert_eq!((muted.title.as_str(), muted.mute), ("general", Some(false)));
        assert_eq!(muted.text, "You’re muted.");
        let heard = Call {
            is_muted: false,
            ..call()
        };
        let notice = Notice::of(&heard, true, false);
        assert_eq!(notice.text, "The others can hear you.");
        assert_eq!(notice.mute, Some(true));
        let holds = Call {
            holds: true,
            ..heard.clone()
        };
        assert_eq!(Notice::of(&holds, true, false).text, HOLDS);
        // Nobody hears them during a phone call, whatever they chose.
        let waits = Call {
            is_interrupted: true,
            ..heard
        };
        assert_eq!(Notice::of(&waits, true, false).text, INTERRUPTED);
        // What others see comes first.
        let shares = Notice::of(&call(), true, true);
        assert_eq!(shares.text, "Others see your screen. You’re muted.");
    }

    #[test]
    fn a_button_is_for_the_call_that_it_was_shown_with() {
        let next = Call { turn: 2, ..call() };
        // The same words, and still another notification.
        assert_ne!(
            Notice::of(&call(), true, false),
            Notice::of(&next, true, false)
        );
        for (action, act) in [
            (MUTE, Act::Mute(true)),
            (UNMUTE, Act::Mute(false)),
            (UNSHARE, Act::Share(false)),
            (LEAVE, Act::Leave),
        ] {
            assert_eq!(wanted(&says(action, 2)), Some((act, 2)));
        }
        for other in [BEGIN, LEAVE, "call-leave ", "call-leave x", "audio-end 2"] {
            assert_eq!(wanted(other), None, "{other}");
        }
    }

    #[test]
    fn whoever_refused_the_microphone_gets_no_button_that_does_nothing() {
        let notice = Notice::of(&call(), false, false);
        assert_eq!((notice.mute, notice.records), (None, false));
    }
}
