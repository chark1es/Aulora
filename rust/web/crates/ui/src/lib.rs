//! Ember Loam components for the browser. Each one is a native element with
//! its own role, so the browser supplies focus, text editing, composition,
//! selection and the accessibility tree.
mod avatar;
mod composer;
mod dialog;
mod draft;
mod drag;
mod field;
mod grid;
mod heights;
mod icon;
mod latest;
mod menu;
mod near;
mod once;
mod rows;
mod saves;
mod text;
pub use aulora_web_theme::icons::{self, Icon};
pub use avatar::{Face, Paint, Painter, avatar, begin as begin_faces, for_good};
pub use composer::{Assist, Composer, composes, sends};
pub use dialog::{Confirm, Dialog, Question};
pub use draft::Taken;
pub use drag::{Drag, Point, scroll_near_edge};
pub use field::{Choice, Field, TextArea, TextField, Toggle, empties, focus_when_drawn, set_back};
pub use grid::{Grid, GridCell};
pub use heights::Heights;
pub use icon::{IconButton, empty, icon};
pub use latest::{Latest, Outcome};
pub use menu::{Menu, MenuItem};
pub use near::{follows, when_near};
pub use once::{For, Show};
pub use rows::{Rows, Timeline};
pub use saves::Saves;
pub use text::{Flag, Text, merged};

use leptos::{
    prelude::{Effect, untrack},
    task::{spawn_local, tick},
};
use std::sync::atomic::{AtomicU32, Ordering};

/// Runs `then` once everything that has just changed is in the page, in the same
/// turn of the browser, before the next key. Whatever takes the focus belongs
/// here and not into an animation frame: keys that come before the frame are
/// lost, or do something to what had the focus before.
pub fn once_drawn(then: impl FnOnce() + 'static) {
    spawn_local(async move {
        // What changes something can draw something that changes more.
        tick().await;
        tick().await;
        then();
    });
}

/// Runs `then` now, and again each time that `what` gives another value. Only what `what`
/// reads is followed, and not what `then` reads.
///
/// A memo with `track()` in an effect looks the same and isn't: if nobody else reads the
/// memo, it is never worked out, and the effect sleeps for good.
pub fn follow<T: PartialEq + 'static>(what: impl Fn() -> T + 'static, then: impl Fn() + 'static) {
    Effect::new(move |before: Option<T>| {
        let now = what();
        if before.is_none_or(|before| before != now) {
            untrack(&then);
        }
        now
    });
}

/// A number as text, by the browser. Rust's own way (`{}` or `to_string()` of an `f64`) brings
/// 20 kB that nothing else in the first screen needs, about 7 kB of what is downloaded.
pub fn decimal(value: f64) -> String {
    let text = js_sys::Number::from(value).to_string_with_radix(10);
    text.map(String::from).unwrap_or_default()
}

/// The same as a length for a style.
pub fn px(value: f64) -> String {
    let mut text = decimal(value);
    text.push_str("px");
    text
}

/// An element ID that nothing else in the page has.
pub fn fresh_id(stem: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("{stem}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}
