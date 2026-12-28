//! Looks at an app from outside, in a process of its own, with what Apple's test runner has
//! loaded: XCTest and XCUIAutomation. Nothing here is linked against them, so every class is
//! found by its name.
//!
//! `prove.sh` runs them. All but those in `check` need the real server, from `server.sh`.

#[cfg(target_os = "ios")]
mod account;
#[cfg(target_os = "ios")]
mod boards;
#[cfg(target_os = "ios")]
mod check;
#[cfg(target_os = "ios")]
mod drive;
#[cfg(target_os = "ios")]
mod meetings;
#[cfg(target_os = "ios")]
mod notes;
#[cfg(target_os = "ios")]
mod phone;
#[cfg(target_os = "ios")]
mod server;
#[cfg(target_os = "ios")]
mod talk;
