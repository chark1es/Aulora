//! Who is signed in: signing in and out, the account and its settings, and what
//! an owner sets for the whole server. The rules of a sign-in are in
//! `aulora-api-client`.
#![cfg(target_family = "wasm")]
mod account;
mod act;
mod preferences;
mod profile;
mod security;
mod server;
mod sessions;
mod sign_in;
mod visits;
pub use account::{Account, account};
pub use act::{act, run, with_proof};
pub use preferences::Preferences;
pub use server::{MailPage, SignInPage, unfinished};
pub(crate) use sessions::NOTHING;
pub use sessions::{moment, sign_out};
pub use sign_in::{Recovery, sign_in};
pub use visits::arrive;

use aulora_web_shell::Shell;
use leptos::prelude::*;

/// Once, before anything is drawn.
pub fn begin(shell: Shell) {
    account::begin(shell);
    act::begin(shell);
    server::begin(shell);
    let user = shell.account();
    let user = Memo::new(move |_| user.get());
    Effect::new(move |_| {
        if let Some(user) = user.get() {
            visits::finish(shell, &user);
        }
    });
}

/// Above every view.
pub fn above(shell: Shell) -> AnyView {
    view! { <act::Prove shell /> }.into_any()
}
