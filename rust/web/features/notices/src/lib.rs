//! What this person is told about: which messages, calls and cards, with which sound, and
//! where. The rules are in `aulora-client-notices`, which every client shares.
//!
//! This much is in the first screen. Everything else is a part that is loaded a little later:
//! [`engine`], [`settings`] and [`channel`].
#[cfg(any(test, target_family = "wasm"))]
mod goal;

#[cfg(target_family = "wasm")]
mod choose;
#[cfg(target_family = "wasm")]
mod device;
#[cfg(target_family = "wasm")]
mod engine;
#[cfg(target_family = "wasm")]
mod page;
#[cfg(target_family = "wasm")]
mod settings;
#[cfg(target_family = "wasm")]
mod sound;
#[cfg(target_family = "wasm")]
mod stage;
#[cfg(target_family = "wasm")]
mod start;

#[cfg(target_family = "wasm")]
pub use {
    choose::channel,
    engine::engine,
    settings::settings,
    start::{ChannelNotices, Parts, above, begin, declined, feed, in_chat, silence},
};
