//! The server, for its owners: how it is, its limits and settings, backups,
//! updates and the license. The words and the rules for amounts are in
//! `aulora-client-settings`, for every client.
#![cfg(target_family = "wasm")]
mod backups;
mod license;
mod overview;
mod storage;
mod updates;
mod variables;

use aulora_web_shell::{Place, Shell};
use aulora_web_workspace::administration;
use leptos::prelude::*;

/// Draws the page at this address.
pub fn page(shell: Shell, place: Place) -> AnyView {
    administration(shell, place, |shell, name, _| match name {
        "storage" => storage::page(shell),
        "variables" => variables::page(shell),
        "backups" => backups::page(shell),
        "updates" => updates::page(shell),
        "license" => license::page(shell),
        _ => overview::page(shell),
    })
}
