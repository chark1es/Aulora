//! What Rust does with each callback from the activity and the audio service. The
//! generated bridge calls these. Callbacks from views go to `aulora-ui-android`.
//!
//! Android calls all of them on its main thread. An error or a panic becomes a Java
//! exception.

pub mod activity;
pub mod service;
