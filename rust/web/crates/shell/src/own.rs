//! What a person chose in this browser and what isn't in their encrypted store, such as their
//! devices for calls or the picture behind them. It goes with them when they sign out, and
//! nobody else ever finds it.
use leptos::prelude::*;
use web_sys::Storage;

/// Everything of the client begins with it. The store's own keys don't.
const OURS: &str = "aulora.";
/// Whose the rest is: the name of their store, which says no more than the database's does.
const OWNER: &str = "aulora.owner";
/// What says nothing about anybody. Everything else goes, so that a new key can't be forgotten.
const STAYS: [&str; 6] = [
    // How the page looks, from before the first sign-in on.
    "aulora.theme",
    "aulora.ownSide",
    // What this browser knows of letters.
    "aulora.unicode",
    // How tabs tell each other of signing in and out: see `session.rs`.
    "aulora.leaving",
    "aulora.deleting",
    "aulora.signed-in",
];
/// A guest in the same tab is somebody else.
const GUEST: &str = "aulora.guest";

fn clear(storage: &Storage) {
    let count = storage.length().unwrap_or_default();
    // Taking one away changes the places of the others.
    let keys: Vec<String> = (0..count)
        .filter_map(|at| storage.key(at).ok().flatten())
        .filter(|key| key.starts_with(OURS) && !key.starts_with(GUEST))
        .filter(|key| !STAYS.contains(&key.as_str()))
        .collect();
    for key in keys {
        let _ = storage.remove_item(&key);
    }
}

fn storage() -> Option<Storage> {
    window().local_storage().ok().flatten()
}

fn owner(storage: &Storage) -> Option<String> {
    storage.get_item(OWNER).ok().flatten()
}

/// This account uses the browser now. What another one left without signing out goes.
pub(crate) fn begin(name: &str) {
    let Some(storage) = storage() else { return };
    let before = owner(&storage);
    if before.as_ref().is_some_and(|before| before != name) {
        clear(&storage);
    }
    if before.as_deref() != Some(name) {
        let _ = storage.set_item(OWNER, name);
    }
}

/// What only this tab knows, such as a visit to another service that has begun.
pub(crate) fn forget_tab() {
    if let Ok(Some(tab)) = window().session_storage() {
        clear(&tab);
    }
}

/// The account with this name has signed out, or whoever it was if there is no name. What
/// somebody else has here by now stays.
pub(crate) fn forget(name: &str) {
    let Some(storage) = storage() else { return };
    let is_another = owner(&storage).is_some_and(|owner| owner != name);
    if name.is_empty() || !is_another {
        clear(&storage);
    }
}
