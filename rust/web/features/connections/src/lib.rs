//! Accounts at other services: GitHub, Google Calendar and Google Drive. The rules
//! and the words are in `aulora-client-connections`, for every client.
#![cfg(target_family = "wasm")]
mod model;
mod page;
mod setup;
mod visit;
pub use model::{Links, links};
pub use page::page;

use aulora_api::{Code, Failure};
use aulora_client_connections::day::MINUTE;
use aulora_web_shell::Shell;
use leptos::prelude::*;
use std::cell::RefCell;

thread_local! {
    static ROOT: RefCell<Option<(Shell, Owner)>> = const { RefCell::new(None) };
}

/// What becomes of something at GitHub that somebody chooses, by its address. Whoever loads the
/// part for choosing provides this.
#[derive(Clone, Copy)]
pub struct Picks(pub Callback<String>);

/// Once, before anything is drawn, and after the workspace's `begin`. The rest begins
/// with the first part that needs it.
pub fn begin(shell: Shell) {
    let owner = Owner::current().expect("a page that is being built");
    ROOT.set(Some((shell, owner)));
}

/// What lives as long as the page belongs to this owner, and not to the first view that
/// happens to need it.
pub fn page_owner() -> (Shell, Owner) {
    ROOT.with_borrow(|root| root.clone().expect("begin ran first"))
}

/// Whether this person may no longer see what they asked for. Then nothing of it may stay on
/// the page. After any other failure it stays, and the page says that it is old.
pub fn hides(failure: &Failure) -> bool {
    matches!(failure.code, Code::Denied | Code::NotFound)
}

/// How far this browser's clocks are ahead of UTC at a moment.
pub fn offset(at: i64) -> i64 {
    let there = js_sys::Date::new(&(at as f64).into());
    -(there.get_timezone_offset() as i64) * MINUTE
}
