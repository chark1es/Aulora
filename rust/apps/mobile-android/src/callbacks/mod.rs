//! What Rust does with each callback from the activities, the network and the audio
//! service. The
//! generated bridge calls these. Callbacks from views go to `aulora-ui-android`.
//!
//! Android calls all but `pictures`, `push` and most of `play` on its main thread. An error or a
//! panic becomes a Java exception.

pub mod activity;
pub mod main;
pub mod net;
pub mod pictures;
pub mod play;
pub mod push;
pub mod service;
pub mod unified;
pub mod windows;
