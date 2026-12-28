//! Looks at an app from outside, in a process of its own, with what Apple's test runner has
//! loaded: XCTest and XCUIAutomation. Nothing here is linked against them, so every class is
//! found by its name.
//!
//! `prove.sh` runs them. Those in `server`, `talk` and `boards` need the real one, from `server.sh`.

#[cfg(target_os = "ios")]
mod boards;
#[cfg(target_os = "ios")]
mod check;
#[cfg(target_os = "ios")]
mod phone;
#[cfg(target_os = "ios")]
mod server;
#[cfg(target_os = "ios")]
mod talk;
