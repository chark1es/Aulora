//! Tests the release APK on a device or emulator, from another process.
//!
//! They see the app as a screen reader does, through accessibility nodes, and type
//! as a keyboard does, through Android's input connection. The app is built
//! as it ships, except that it can fill a conversation with synthetic messages. `run.sh` runs them.
#![cfg(target_os = "android")]

mod android;
mod callbacks;
mod checks;
mod heap;
mod phone;
