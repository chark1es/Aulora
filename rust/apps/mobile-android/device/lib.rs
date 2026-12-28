//! Tests the release APK on a device or emulator, from another process.
//!
//! They see the app as a screen reader does, through accessibility nodes, and type
//! as a keyboard does, through Android's input connection. Nothing in the app is
//! built differently for them. `device.sh` runs them.
#![cfg(target_os = "android")]

mod android;
mod callbacks;
mod checks;
mod heap;
mod phone;
