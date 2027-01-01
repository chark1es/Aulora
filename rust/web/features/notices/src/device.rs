//! What belongs to this browser: what someone chose for it, and whether the server can wake
//! it while no page is open.
use crate::{engine, goal};
use aulora_api::{
    Code, Failure, Id,
    notifications::{
        Devices, GetPushSettings, PushKeys, PushTarget, REGISTER_DEVICE, RegisterDevice,
        Registered, RevokeDevice,
    },
};
use aulora_client_notices::Settings;
use aulora_web_shell::{
    Shared, Shell,
    push::{self, Refused, Subscription, Way},
};
use js_sys::{Function, JSON, Promise, Reflect};
use leptos::{prelude::*, task::spawn_local};
use serde_json::json;
use std::cell::Cell;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{ServiceWorkerRegistration, StorageEvent};

/// None of these says who someone is or what they wrote.
const SETTINGS: &str = "aulora.notices";
/// Who turned push on here, and which device they are for the server.
const DEVICE: &str = "aulora.push";
/// Until when nobody wants to be asked.
const LATER: &str = "aulora.push-later";
const FAILED: &str = "The browser couldn't turn notifications on. Try again.";
const MONTH: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Unknown,
    /// The server didn't say how it is. Somebody has to ask again.
    Lost,
    Off,
    Working,
    On,
    /// Only the browser's settings can change it.
    Blocked,
    /// An iPhone wants the page on its home screen first.
    Install,
    Unsupported,
    /// The operator has turned it off.
    NoKey,
}

#[derive(Clone, Copy)]
struct Device {
    state: Shared<State>,
    /// Why the last try didn't work.
    problem: Shared<Option<String>>,
    /// Something came while nobody could be told.
    missed: Shared<bool>,
    key: StoredValue<Option<String>>,
    user: StoredValue<Option<Id>>,
    /// Another one with each account, so that a late answer isn't used for the next.
    turn: StoredValue<u32>,
    /// Somebody is finding out how it is.
    looks: StoredValue<bool>,
    /// Grows when the list of devices is another one.
    changed: Shared<u32>,
}

thread_local! {
    static HERE: Cell<Option<Device>> = const { Cell::new(None) };
}

fn here() -> Device {
    HERE.get().expect("make ran first")
}

fn read(key: &str) -> Option<String> {
    window().local_storage().ok()??.get_item(key).ok()?
}

fn write(key: &str, value: Option<&str>) {
    if let Ok(Some(storage)) = window().local_storage() {
        // Without storage it counts until the page goes.
        let _ = match value {
            Some(value) => storage.set_item(key, value),
            None => storage.remove_item(key),
        };
    }
}

pub(crate) fn parsed(text: &str) -> Settings {
    Settings::read(text).unwrap_or_default()
}

pub(crate) fn load() -> Settings {
    read(SETTINGS).map(|text| parsed(&text)).unwrap_or_default()
}

/// Returns what is stored now.
pub(crate) fn save(settings: &Settings) -> Option<String> {
    let text = serde_json::to_string(settings).ok()?;
    write(SETTINGS, Some(&text));
    Some(text)
}

/// Once, where the page keeps what lives as long as it does.
pub(crate) fn make() {
    HERE.set(Some(Device {
        state: Shared::new(State::Unknown),
        problem: Shared::new(None),
        missed: Shared::new(false),
        key: StoredValue::new(None),
        user: StoredValue::new(None),
        turn: StoredValue::new(0),
        looks: StoredValue::new(false),
        changed: Shared::new(0),
    }));
    let _ = window_event_listener_untyped("storage", |event| {
        let event: &StorageEvent = event.unchecked_ref();
        if event.key().as_deref() == Some(SETTINGS)
            && let Some(text) = event.new_value()
        {
            engine::take(parsed(&text));
        }
    });
}

async fn registration() -> Option<ServiceWorkerRegistration> {
    if !push::supported() {
        return None;
    }
    let ready = window().navigator().service_worker().ready().ok()?;
    Some(JsFuture::from(ready).await.ok()?.unchecked_into())
}

/// The service worker has to be quiet too when no page is open. It gets the times, and not
/// the rule for them.
pub(crate) fn tell_worker(settings: &Settings) {
    let times = goal::quiet(settings, engine::unix(), engine::zone());
    let message = json!({
        "type": "quiet",
        "times": {"calls": settings.calls_ring, "times": times},
    });
    spawn_local(async move {
        let worker = registration().await.and_then(|found| found.active());
        if let (Some(worker), Ok(message)) = (worker, JSON::parse(&message.to_string())) {
            let _ = worker.post_message(&message);
        }
    });
}

/// The number on the icon of an installed page. Few browsers have it.
pub(crate) fn badge(count: u32) {
    let navigator = window().navigator();
    let (name, value) = if count > 0 {
        ("setAppBadge", JsValue::from(count))
    } else {
        ("clearAppBadge", JsValue::UNDEFINED)
    };
    let set = Reflect::get(&navigator, &name.into()).ok();
    let set = set.and_then(|set| set.dyn_into::<Function>().ok());
    let set = set.and_then(|set| set.call1(&navigator, &value).ok());
    if let Some(done) = set.and_then(|done| done.dyn_into::<Promise>().ok()) {
        spawn_local(async move {
            let _ = JsFuture::from(done).await;
        });
    }
}

// Push.

/// Someone is signed in now, or nobody. Whoever turned push on here before is registered
/// again, which also says that the device is still in use.
pub(crate) fn begin(shell: Shell, user: Option<Id>) {
    let own = here();
    if user.is_none() && own.user.with_value(Option::is_some) {
        // The server's entry goes with the session. Whoever comes back after it ended wants it
        // again, and that isn't the same as if someone had taken this device off the list.
        // Whoever signed out has nothing here any more.
        let saved = read(DEVICE).unwrap_or_default();
        if let Some((who, _)) = saved.split_once(' ') {
            write(DEVICE, Some(&format!("{who} ")));
        }
    }
    own.user.set_value(user.clone());
    own.state.set(State::Unknown);
    own.problem.set(None);
    own.missed.set(false);
    own.turn.update_value(|turn| *turn = turn.wrapping_add(1));
    own.looks.set_value(false);
    look(shell);
}

/// Finds out how it is for whoever is signed in. What is known until then stays.
fn look(shell: Shell) {
    let own = here();
    let Some(user) = own.user.get_value() else {
        return;
    };
    if own.looks.get_value() {
        return;
    }
    own.looks.set_value(true);
    let turn = own.turn.get_value();
    spawn_local(async move {
        let (state, problem) = find(shell, &user).await;
        // Someone else can have signed in meanwhile.
        if own.turn.get_value() != turn {
            return;
        }
        own.looks.set_value(false);
        own.state.set(state);
        own.problem.set(problem);
        own.changed.update(|n| *n = n.wrapping_add(1));
    });
}

/// Asks once more if the server didn't say it the last time.
pub(crate) fn look_again(shell: Shell) {
    if here().state.get_untracked() == State::Lost {
        look(shell);
    }
}

/// What the server said when it didn't take this browser. The browser allows notifications, so
/// without these words nobody would know why none come.
fn untaken(failure: &Failure) -> String {
    format!(
        "This browser allows notifications, but the server didn't take it. {}",
        failure.message
    )
}

/// Second is why nobody knows it, or why it is off for someone who had turned it on.
async fn find(shell: Shell, user: &Id) -> (State, Option<String>) {
    match found(shell, user).await {
        Ok(state) => (state, None),
        Err((state, why)) => (state, Some(why)),
    }
}

async fn found(shell: Shell, user: &Id) -> Result<State, (State, String)> {
    match push::way() {
        Way::Open => {}
        Way::Blocked => return Ok(State::Blocked),
        Way::Install => return Ok(State::Install),
        Way::None => return Ok(State::Unsupported),
    }
    let http = shell.http();
    let lost = |failure: Failure| (State::Lost, failure.message);
    let server = http.ask(&GetPushSettings {}).await.map_err(lost)?;
    let Some(key) = server.web_key else {
        return Ok(State::NoKey);
    };
    here().key.set_value(Some(key.clone()));
    let saved = read(DEVICE).unwrap_or_default();
    let device = match saved.split_once(' ') {
        Some((own, device)) if own == user.as_str() && push::allowed() => device.to_owned(),
        _ => return Ok(State::Off),
    };
    // Somebody can have taken it off the list, so without that nobody knows whether it is on.
    let devices = http.ask(&Devices {}).await.map_err(lost)?;
    let known = devices.iter().any(|one| one.id.as_str() == device);
    let subscribed = push::is_subscribed().await;
    if !known && subscribed && !device.is_empty() {
        // Someone took this device off the list, from here or from another one.
        write(DEVICE, None);
        let _ = push::unsubscribe().await;
        return Ok(State::Off);
    }
    let found = match push::renew(&key).await {
        Ok(found) => found,
        Err(_) => return Err((State::Off, FAILED.to_owned())),
    };
    match register(shell, user, found).await {
        Ok(()) => Ok(State::On),
        // The server still has it from before, and the next visit tells it again.
        Err(failure)
            if known
                && subscribed
                && matches!(failure.code, Code::Unavailable | Code::RateLimited) =>
        {
            Ok(State::On)
        }
        Err(failure) => Err((State::Off, untaken(&failure))),
    }
}

async fn register(shell: Shell, user: &Id, found: Subscription) -> Result<(), Failure> {
    let device = RegisterDevice {
        platform: "web".into(),
        target: PushTarget::Web {
            endpoint: found.endpoint,
            keys: Some(PushKeys {
                p256dh: found.p256dh,
                auth: found.auth,
            }),
        },
        beside: vec![],
    };
    let done: Registered = shell.http().call(REGISTER_DEVICE, &device).await?;
    write(DEVICE, Some(&format!("{user} {}", done.device)));
    Ok(())
}

/// For a click: browsers ignore a question that nobody asked for.
pub(crate) fn turn_on(shell: Shell) {
    let own = here();
    let (Some(key), Some(user)) = (own.key.get_value(), own.user.get_value()) else {
        return;
    };
    own.state.set(State::Working);
    own.problem.set(None);
    own.missed.set(false);
    spawn_local(async move {
        let (state, problem) = match push::subscribe(&key).await {
            Ok(found) => match register(shell, &user, found).await {
                Ok(()) => (State::On, None),
                Err(failure) => (State::Off, Some(untaken(&failure))),
            },
            // Someone can also close the question without an answer.
            Err(Refused::Blocked) if push::way() == Way::Blocked => (State::Blocked, None),
            Err(Refused::Blocked) => (State::Off, None),
            Err(Refused::Unsupported) => (State::Unsupported, None),
            Err(Refused::Failed) => (State::Off, Some(FAILED.to_owned())),
        };
        own.state.set(state);
        own.problem.set(problem);
        own.changed.update(|n| *n = n.wrapping_add(1));
        if state == State::On {
            shell.say("Notifications are on");
        }
    });
}

pub(crate) fn turn_off(shell: Shell) {
    let own = here();
    own.state.set(State::Working);
    spawn_local(async move {
        let saved = read(DEVICE).unwrap_or_default();
        let device = saved
            .split_once(' ')
            .and_then(|(_, device)| Id::new(device));
        write(DEVICE, None);
        // The browser's own end of it is enough. The server finds that out at the next wake.
        if let Some(device) = device {
            let _ = shell.live().run(&RevokeDevice { device }).await;
        }
        let _ = push::unsubscribe().await;
        own.state.set(State::Off);
        own.changed.update(|n| *n = n.wrapping_add(1));
        shell.say("Notifications are off");
    });
}

pub(crate) fn state() -> State {
    here().state.get()
}

pub(crate) fn problem() -> Option<String> {
    here().problem.get()
}

pub(crate) fn changed() -> u32 {
    here().changed.get()
}

// One question, at a moment when it makes sense: something came, and nobody could be told.

/// Something would have been shown, but the browser was never asked.
pub(crate) fn missed() {
    let own = here();
    let later = read(LATER).and_then(|at| at.parse::<i64>().ok());
    if later.is_none_or(|at| at < engine::unix()) {
        own.missed.set(true);
    }
}

pub(crate) fn offers() -> bool {
    here().missed.get() && matches!(state(), State::Off | State::Install)
}

fn not_now() {
    write(LATER, Some(&(engine::unix() + MONTH).to_string()));
    here().missed.set(false);
}

pub(crate) const ON_IPHONE: &str = "On an iPhone or iPad this works only for a page on the home screen. \
     Tap Share, then Add to Home Screen, and open Aulora from there.";

pub(crate) fn offer(shell: Shell) -> AnyView {
    let install = state() == State::Install;
    view! {
        <section class="notice-card offer" aria-label="Notifications are off">
            <p>
                "Something came for you while nobody was looking at Aulora. Shall this browser tell you next time? You choose what a notification shows."
            </p>
            {install.then(|| view! { <p class="hint">{ON_IPHONE}</p> })}
            <div class="actions">
                {(!install)
                    .then(|| {
                        view! {
                            <button
                                class="button primary"
                                type="button"
                                on:click=move |_| turn_on(shell)
                            >
                                "Turn on notifications"
                            </button>
                        }
                    })}
                <button class="button" type="button" on:click=move |_| not_now()>
                    {if install { "OK" } else { "Not now" }}
                </button>
            </div>
        </section>
    }
    .into_any()
}
