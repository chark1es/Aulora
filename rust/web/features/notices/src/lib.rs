//! What this person is told about: which messages, calls and cards, with which sound, and
//! where. The rules are in `aulora-client-notices`, which every client shares.
//!
//! This much is in the first screen. [`engine`] is a part that every page loads a little later,
//! and [`settings`] and [`channel`] are one for whoever opens them. `rules.rs` is all that they
//! know of each other.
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
mod rules;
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
    start::{
        CallSound, ChannelNotices, Parts, above, begin, call_sound, declined, feed, in_chat,
        silence,
    },
};
