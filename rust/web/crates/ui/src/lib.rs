//! Ember Loam components for the browser. Each one is a native element with
//! its own role, so the browser supplies focus, text editing, composition,
//! selection and the accessibility tree.
mod composer;
mod dialog;
mod field;
mod heights;
mod once;
mod rows;
pub use composer::{Assist, Composer, sends};
pub use dialog::{Confirm, Dialog};
pub use field::{Choice, Field, TextArea, TextField, Toggle, focus_when_drawn};
pub use heights::Heights;
pub use once::{For, Show};
pub use rows::{Rows, Timeline};

use std::sync::atomic::{AtomicU32, Ordering};

/// An element ID that nothing else in the page has.
pub fn fresh_id(stem: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("{stem}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}
