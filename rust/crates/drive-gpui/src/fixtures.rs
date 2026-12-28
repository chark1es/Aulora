//! For the tests of whole windows. GPUI keeps what `debug_selector` names only in debug builds,
//! and how long a frame takes is measured in a release build.

use std::cell::Cell;

use gpui::{Bounds, Pixels};

thread_local! {
    static DRAWN: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

pub(crate) fn drawn(room: Bounds<Pixels>) {
    DRAWN.set(Some(room));
}

/// The room in the window for the cells of a table, or for a slide, as this thread drew it last.
pub fn room() -> Option<Bounds<Pixels>> {
    DRAWN.get()
}
