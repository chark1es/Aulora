//! What every client needs to offer emojis: the list, search, `:codes:`, what someone
//! used recently, and a picker without any drawing. See the README for how to use it.
//!
//! [`recent`] doesn't touch the list. So a client can show a few emojis beside a message
//! before it has loaded the rest.
mod data;
pub mod picker;
pub mod recent;
pub mod search;
pub mod shortcode;
mod support;
mod tone;

pub use data::{Emoji, Found, Group, all, find, spoken};
pub use picker::{Cell, Key, Move, Picker, Place, Row, Section};
pub use recent::Recent;
pub use support::Support;
pub use tone::Tone;
