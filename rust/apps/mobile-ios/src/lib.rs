//! The iPhone app. `aulora-screens` decides what is shown and what a tap means, without
//! UIKit. `app` runs it on the main thread and carries out what it wants, and `form`, `list`
//! and `talk` draw what it describes on the stacks of `aulora-ui-uikit`. `vault`, `keychain` and
//! `trust` are what iOS adds to the network's thread of `aulora-account`.

#[cfg(target_os = "ios")]
pub mod app;
pub mod copies;
#[cfg(target_os = "ios")]
mod form;
#[cfg(target_os = "ios")]
pub mod keychain;
#[cfg(target_os = "ios")]
mod list;
#[cfg(target_os = "ios")]
mod message;
#[cfg(target_os = "ios")]
mod network;
#[cfg(target_os = "ios")]
mod scene;
#[cfg(target_os = "ios")]
mod screen;
#[cfg(target_os = "ios")]
mod talk;
#[cfg(target_os = "ios")]
pub mod trust;
pub mod vault;
#[cfg(target_os = "ios")]
mod visit;
