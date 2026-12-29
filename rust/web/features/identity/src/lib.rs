//! Who is signed in: signing in and out, the account and its settings, and what
//! an owner sets for the whole server. The rules of a sign-in are in
//! `aulora-api-client`.
#![cfg(target_family = "wasm")]
mod account;
mod act;
mod appearance;
mod elsewhere;
mod error_log;
mod preferences;
mod profile;
mod security;
mod server;
mod sessions;
mod sign_in;
mod status;
mod visits;
pub use account::{Account, account};
pub use act::{End, Once, act, proof, run, with_proof};
pub use error_log::error_log;
pub use preferences::{Group, Preferences};
pub use server::{MailPage, SignInPage, unfinished};
pub(crate) use sessions::NOTHING;
pub use sessions::{moment, sign_out};
pub use sign_in::{Recovery, sign_in};
pub use status::StatusForm;
pub use visits::{Trip, arrive, finish_visit, origin as visit_origin, random as visit_random};

use aulora_web_shell::{Part, Shell};
use leptos::prelude::*;

/// Once, before anything is drawn. `visit` is the part that calls
/// [`finish_visit`]. Few need it, and it brings all rules for addresses. `ask` is the one that
/// draws [`proof`].
pub fn begin(shell: Shell, visit: Part, ask: Part) {
    account::begin(shell);
    act::begin(shell, ask);
    server::begin(shell);
    let user = shell.account();
    let user = Memo::new(move |_| user.get());
    Effect::new(move |_| {
        if user.get().is_some() {
            visits::settle(shell, visit);
        }
    });
}

/// Above every view.
pub fn above(shell: Shell) -> AnyView {
    act::above(shell)
}
