//! The way to an identity provider and back. The page is gone in between, so
//! what it has to remember waits in `sessionStorage`, which only this tab sees.
use crate::{account, with_proof};
use aulora_api::{Id, identity::Return};
use aulora_web_client::{Origin, Section, may_lead, sign_in::PendingVisit};
use aulora_web_shell::{Part, Route, Shell};
use leptos::{prelude::*, task::spawn_local};
use serde::{Serialize, de::DeserializeOwned};
use std::cell::RefCell;
use wasm_bindgen::JsValue;

/// A visit that signs in, and one that connects a provider to the account of
/// whoever is signed in. The way back looks the same for both.
pub(crate) const SIGN_IN: &str = "aulora.visit";
const CONNECT: &str = "aulora.connect";
/// One that connects an account at another service, such as GitHub.
const SERVICE: &str = "aulora.service";
const FAILED: &str = "The visit to the provider didn't work. Try again.";

thread_local! {
    /// The address that this page began at, if it had a secret in it.
    static ARRIVED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Takes a secret out of the address, before anything can log it, keep it in
/// the history or replace it. Call this first.
pub fn arrive() {
    let place = window().location();
    let (Ok(path), Ok(hash), Ok(address)) = (place.pathname(), place.hash(), place.href()) else {
        return;
    };
    let secret = match path.as_str() {
        "/" => hash.contains("server="),
        "/reset" => hash.contains("token="),
        _ => false,
    };
    if !secret {
        return;
    }
    ARRIVED.set(Some(address));
    if let Ok(history) = window().history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&path));
    }
}

/// The address with the secret. It can be taken once.
pub(crate) fn arrived(path: &str) -> Option<String> {
    let begun = |address: &String| {
        let address = address.split('#').next().unwrap_or_default();
        address.ends_with(path)
    };
    ARRIVED.with_borrow_mut(|arrived| arrived.take_if(|address| begun(address)))
}

/// Where someone connects accounts at other services.
pub(crate) fn connections() -> Route {
    Route::Settings(Section::new("connections"))
}

pub fn origin() -> Option<Origin> {
    Origin::parse(&window().location().origin().ok()?).ok()
}

/// From the browser's source for secrets.
pub fn random() -> Option<[u8; 64]> {
    let mut bytes = [0; 64];
    let crypto = window().crypto().ok()?;
    crypto.get_random_values_with_u8_array(&mut bytes).ok()?;
    Some(bytes)
}

pub(crate) fn now() -> i64 {
    js_sys::Date::now() as i64
}

/// What a sign-in remembers: the visit, and where in this client the person wanted to go, such as
/// an invitation.
pub(crate) type Way = (PendingVisit, Option<String>);

/// Where to go on after the visit. It is never an address elsewhere: only what this client knows
/// as one of its own places counts, whatever stands there.
pub(crate) fn wanted(way: Option<String>) -> Option<Route> {
    let route = Route::parse(&way?)?;
    (!matches!(route, Route::Home | Route::Reset)).then_some(route)
}

/// Remembers the visit and leaves for the provider. False if this browser
/// can't remember it, because the way back would lead nowhere.
pub(crate) fn leave(kind: &str, visit: &impl Serialize, page: &str) -> bool {
    // The last gate, whoever said where to go.
    if !origin().is_some_and(|origin| may_lead(&origin, page)) {
        return false;
    }
    let Ok(Some(storage)) = window().session_storage() else {
        return false;
    };
    let Ok(text) = serde_json::to_string(visit) else {
        return false;
    };
    for other in [SIGN_IN, CONNECT, SERVICE] {
        let _ = storage.remove_item(other);
    }
    storage.set_item(kind, &text).is_ok() && window().location().assign(page).is_ok()
}

/// What this tab remembers of a visit. It is forgotten with this.
pub(crate) fn remembered<T: DeserializeOwned>(kind: &str) -> Option<T> {
    let storage = window().session_storage().ok()??;
    let text = storage.get_item(kind).ok()??;
    let _ = storage.remove_item(kind);
    aulora_api::decode(text.as_bytes())
}

/// Goes to a provider to connect it to this account.
pub(crate) fn connect(shell: Shell, provider: &str) {
    let begun = origin().zip(random()).and_then(|(origin, random)| {
        PendingVisit::to_connect(&origin, Return::Web, provider, now(), random)
    });
    let user = shell.user().get_untracked();
    let left = begun
        .zip(user)
        .is_some_and(|((page, visit), user)| leave(CONNECT, &(user, visit), &page));
    if !left {
        shell.tell("This browser couldn't start a secure visit to the provider.");
    }
}

/// The way to another service and back, for `aulora-web-connections`.
pub struct Trip;

impl Trip {
    /// Remembers the visit in this tab and leaves for `page`. False if this browser can't
    /// remember it, because the way back would lead nowhere.
    pub fn leave(visit: &impl Serialize, page: &str) -> bool {
        leave(SERVICE, visit, page)
    }

    /// The visit that this tab came back from, and the address with its result. It can be
    /// taken once.
    pub fn returned<T: DeserializeOwned>() -> Option<(T, String)> {
        // Without a visit, the address is for somebody else.
        let visit = remembered(SERVICE)?;
        Some((visit, arrived("/")?))
    }
}

/// Someone is signed in, so a visit that was to sign in is over. It would sign
/// its person in as soon as this one signs out. One that was to connect a
/// provider goes on, in its part.
pub(crate) fn settle(shell: Shell, visit: Part) {
    let storage = window().session_storage().ok().flatten();
    let has = |kind| {
        let storage = storage.as_ref();
        storage.is_some_and(|storage| matches!(storage.get_item(kind), Ok(Some(_))))
    };
    if has(SERVICE) && ARRIVED.with_borrow(Option::is_some) {
        // The page for connected accounts takes both.
        shell.replace(&connections());
        return;
    }
    if let Some(storage) = &storage {
        let _ = storage.remove_item(SIGN_IN);
    }
    let connects = has(CONNECT);
    if !connects {
        arrived("/");
        return;
    }
    spawn_local(async move {
        match visit().await {
            Some(finish) => {
                let _ = finish(shell, None);
            }
            None => shell.tell(FAILED),
        }
    });
}

/// Back from the provider that someone wanted to connect. Another tab can have
/// changed who is signed in.
pub fn finish_visit(shell: Shell) {
    let address = arrived("/");
    let Some((own, visit)) = remembered::<(Id, PendingVisit)>(CONNECT) else {
        return;
    };
    let Some(address) = address else { return };
    if shell.user().get_untracked().as_ref() != Some(&own) {
        shell.tell("The provider wasn't connected, because someone else is signed in now.");
        return;
    }
    let Some(result) = visit.connect(&address, now()) else {
        shell.tell(FAILED);
        return;
    };
    let request = match result {
        Ok(request) => request,
        Err(problem) => {
            shell.tell(problem);
            return;
        }
    };
    spawn_local(async move {
        let http = shell.http();
        match with_proof(|| http.finish(&request)).await {
            Ok(()) => {
                account().refresh();
                shell.tell("The provider is connected. You can sign in with it now.");
            }
            Err(failure) => shell.tell(failure.message),
        }
    });
}
