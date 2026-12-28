//! Looks at an app from outside, in a process of its own, with what Apple's test runner has
//! loaded: XCTest and XCUIAutomation. Nothing here is linked against them, so every class is
//! found by its name.
//!
//! For now there is one check, which opens an app and looks for a text. See `prove.sh`.

#[cfg(target_os = "ios")]
mod check;
