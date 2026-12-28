//! Who is signed in: the account, its sessions and proofs. The rules of a
//! sign-in are in `aulora-api-client`.
#![cfg(target_family = "wasm")]
mod account;
mod act;
mod sessions;
pub use account::{Account, account};
pub use act::{act, run, with_proof};
pub use sessions::{moment, sign_out};

use aulora_web_shell::Shell;
use leptos::prelude::*;

/// Once, before anything is drawn.
pub fn begin(shell: Shell) {
    account::begin(shell);
    act::begin();
}

/// Above every view.
pub fn above(shell: Shell) -> AnyView {
    view! { <act::Prove shell /> }.into_any()
}
