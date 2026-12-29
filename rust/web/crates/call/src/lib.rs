//! The call engine of the web client: a small client for a pinned LiveKit.
//!
//! The browser does media, codecs, echo and congestion. This does the rest: one
//! WebSocket, two peer connections, who is heard and seen, and coming back after
//! a loss. The first modules know no browser and have their tests beside them.
//! `Call` is the interface that the pages use, with `Page` for the way back, and
//! `livekit-client` could fill them too.
pub mod hearing;
pub mod layers;
pub mod plan;
pub mod room;
pub mod sdp;
pub mod sight;
pub mod signal;
pub mod wire;

#[cfg(target_family = "wasm")]
mod call;
#[cfg(target_family = "wasm")]
mod cover;
#[cfg(target_family = "wasm")]
mod engine;
#[cfg(target_family = "wasm")]
mod filter;
#[cfg(target_family = "wasm")]
mod js;
#[cfg(target_family = "wasm")]
mod mail;
#[cfg(target_family = "wasm")]
mod peer;
#[cfg(target_family = "wasm")]
mod preview;
#[cfg(target_family = "wasm")]
mod sending;
#[cfg(target_family = "wasm")]
mod socket;
#[cfg(target_family = "wasm")]
mod trouble;
#[cfg(target_family = "wasm")]
mod voice;

#[cfg(target_family = "wasm")]
pub use {
    aulora_client_calls::devices::Filter,
    call::{Call, Mine, Page, Status, Track, cameras, decodes, devices_of, relays},
    cover::{Behind, MakeCover, Told, UNCOVERED, behind, cover, is_uncovered, picture, uncovered},
    filter::Meter,
    preview::Preview,
    sending::Covering,
    trouble::Trouble,
    voice::{Clerk, Voice, Writer, named, notice_is_seen},
};
pub use {
    hearing::Sound,
    plan::{Over, State},
    signal::{Source, codec_name},
};
