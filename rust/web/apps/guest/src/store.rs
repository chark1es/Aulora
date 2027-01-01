//! What this tab keeps, and only until it is closed: a computer that others use too
//! must not remember a guest. Without storage, a reload asks to join again.
use crate::dom::window;
use aulora_api::{
    Id,
    guests::{LINK_PREFIX, TOKEN_PREFIX, well_formed},
};
use aulora_web_client::new_id;
use web_sys::Storage;

const TOKEN: &str = "aulora.guest";
/// Only until somebody has asked to be let in with it.
const CODE: &str = "aulora.guest.code";
/// Which link the visit began with. It is a small part of the code, so it opens nothing.
const LINK: &str = "aulora.guest.link";
/// Somebody has opened half a link while a visit goes on, and hasn't said yet what they want.
const BROKEN: &str = "aulora.guest.broken";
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

fn forget(key: &str) {
    if let Some(storage) = storage() {
        let _ = storage.remove_item(key);
    }
}

/// The code of a link that was opened here and not used yet. The address has lost it by then.
pub fn code() -> Option<String> {
    get(CODE).filter(|code| well_formed(code, LINK_PREFIX))
}

pub fn keep_code(code: &str) {
    set(CODE, code);
}

pub fn forget_code() {
    forget(CODE);
}

pub fn is_broken() -> bool {
    get(BROKEN).is_some()
}

pub fn keep_broken() {
    set(BROKEN, "1");
}

pub fn forget_broken() {
    forget(BROKEN);
}

/// The secret of a visit that goes on.
pub fn token() -> Option<String> {
    get(TOKEN).filter(|token| well_formed(token, TOKEN_PREFIX))
}

/// `code` is the link that it was made with.
pub fn keep_token(token: &str, code: &str) {
    set(TOKEN, token);
    set(LINK, mark(code));
}

/// Enough to tell two links from each other, and nothing that helps to guess one.
fn mark(code: &str) -> &str {
    let code = code.strip_prefix(LINK_PREFIX).unwrap_or(code);
    code.get(..8).unwrap_or_default()
}

/// Whether the visit that goes on began with this link.
pub fn began_with(code: &str) -> bool {
    get(LINK).as_deref() == Some(mark(code))
}

pub fn background() -> Option<String> {
    get(BACKGROUND)
}

pub fn keep_background(background: &str) {
    set(BACKGROUND, background);
}

/// With everything that was only for this visit.
pub fn forget_token() {
    forget(TOKEN);
    forget(LINK);
    forget(BACKGROUND);
}

/// A random name for this browser, which says nothing about anybody.
pub fn browser() -> Id {
    get(BROWSER).and_then(Id::new).unwrap_or_else(|| {
        let id = new_id();
        set(BROWSER, id.as_str());
        id
    })
}
