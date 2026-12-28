//! The call engine, without a user interface.
//!
//! [`engine::Engine`] owns the account's one call. It talks to the server
//! through [`control::CallControl`], to the media room through
//! [`transport::Transport`] and to the machine through the host traits, and
//! gives the window a view, pictures and levels to draw.

pub mod audio;
pub mod camera;
pub mod control;
pub mod engine;
pub mod logging;
pub mod pip;
pub mod quality;
pub mod session;
pub mod settings;
pub mod share;
pub mod synthetic;
pub mod transcriber;
pub mod transport;
pub mod video;

#[cfg(feature = "livekit")]
pub mod livekit;

#[cfg(all(
    feature = "devices",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub mod desktop;

#[cfg(all(feature = "livekit", any(target_os = "android", target_os = "ios")))]
pub mod phone;
