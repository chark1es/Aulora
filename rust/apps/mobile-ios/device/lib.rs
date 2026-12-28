//! Looks at an app from outside, in a process of its own, with what Apple's test runner has
//! loaded: XCTest and XCUIAutomation. Nothing here is linked against them, so every class is
//! found by its name.
//!
//! `prove.sh` runs them.

#[cfg(target_os = "ios")]
mod check;
#[cfg(target_os = "ios")]
mod phone;
