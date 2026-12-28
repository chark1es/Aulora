//! The browser side of [`aulora_storage`]: one account's encrypted store,
//! kept in memory and written to IndexedDB. The rules are all in that crate.
//! This loads its cells, stores its pending writes and says when they are safe.
mod cells;
#[cfg(target_family = "wasm")]
mod database;
mod journal;
#[cfg(target_family = "wasm")]
mod local;
#[cfg(target_family = "wasm")]
mod unicode;
#[cfg(target_family = "wasm")]
mod vault;
#[cfg(target_family = "wasm")]
pub use database::Turn;
#[cfg(target_family = "wasm")]
pub use local::{Local, Saving};
#[cfg(target_family = "wasm")]
pub use unicode::BrowserUnicode;
