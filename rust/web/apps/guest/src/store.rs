//! What this tab keeps, and only until it is closed: a computer that others use too
//! must not remember a guest. Without storage, a reload asks to join again.
use crate::dom::window;
use aulora_api::{Id, guests::TOKEN_PREFIX, guests::well_formed};
use aulora_web_client::new_id;
use web_sys::Storage;

const TOKEN: &str = "aulora.guest";
/// What is behind them, or a reload would show their room.
const BACKGROUND: &str = "aulora.guest.background";
const BROWSER: &str = "aulora.guest.browser";

fn storage() -> Option<Storage> {
    window().session_storage().ok().flatten()
}

fn get(key: &str) -> Option<String> {
    storage()?.get_item(key).ok().flatten()
}

fn set(key: &str, value: &str) {
    if let Some(storage) = storage() {
        let _ = storage.set_item(key, value);
    }
}

/// The secret of a visit that goes on.
pub fn token() -> Option<String> {
    get(TOKEN).filter(|token| well_formed(token, TOKEN_PREFIX))
}

pub fn keep_token(token: &str) {
    set(TOKEN, token);
}

pub fn background() -> Option<String> {
    get(BACKGROUND)
}

pub fn keep_background(background: &str) {
    set(BACKGROUND, background);
}

/// With everything that was only for this visit.
pub fn forget_token() {
    if let Some(storage) = storage() {
        for key in [TOKEN, BACKGROUND] {
            let _ = storage.remove_item(key);
        }
    }
}

/// A random name for this browser, which says nothing about anybody.
pub fn browser() -> Id {
    get(BROWSER).and_then(Id::new).unwrap_or_else(|| {
        let id = new_id();
        set(BROWSER, id.as_str());
        id
    })
}
