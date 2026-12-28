//! What the screens of the iPhone app stand on. The README has the rules for who owns what
//! between Rust and UIKit, which nothing here may break.

#[cfg(target_os = "ios")]
pub mod callback;
#[cfg(target_os = "ios")]
pub mod deck;
#[cfg(target_os = "ios")]
pub mod input;
pub mod rows;
pub mod saved;
#[cfg(target_os = "ios")]
pub mod speech;
#[cfg(target_os = "ios")]
pub mod theme;
#[cfg(target_os = "ios")]
pub mod turn;
