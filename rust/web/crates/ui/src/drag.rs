//! Dragging with a mouse, a pen or a finger. This follows the pointer. What
//! lies below it, and what letting go means, is up to the view.
//!
//! Nothing moves before the pointer has gone a little, so that a click stays a
//! click.
use crate::px;
use leptos::prelude::*;
use std::time::Duration;
use wasm_bindgen::JsCast;
use web_sys::{Element, PointerEvent};

/// Pixels until a press is a drag.
const START: f64 = 5.;
/// This close to its edge, a list scrolls.
const EDGE: f64 = 48.;
const SPEED: f64 = 14.;
/// The click that ends a drag comes well within this time.
const CLICK: Duration = Duration::from_millis(100);

pub type Point = (f64, f64);

#[derive(Clone, Debug, PartialEq)]
struct Held {
    key: String,
    pointer: i32,
    /// Where it was pressed.
    from: Point,
    /// The corner of the thing from there, and its width.
    corner: Point,
    width: f64,
    at: Point,
    dragging: bool,
}

#[derive(Clone, Copy)]
pub struct Drag {
    held: RwSignal<Option<Held>>,
    /// The click that ends a drag isn't one.
    dropped: StoredValue<bool>,
}

impl Drag {
    /// `over` hears where the pointer is while it holds the thing with this
    /// key, and `dropped` that it was let go. Both listen to the page, because
    /// a pointer leaves the thing at once. Escape gives a drag up.
    pub fn new(over: impl Fn(&str, Point) + 'static, dropped: impl Fn(&str) + 'static) -> Self {
        let drag = Self {
            held: RwSignal::new(None),
            dropped: StoredValue::new(false),
        };
        let moved = window_event_listener_untyped("pointermove", move |event| {
            if let Some((key, at)) = drag.moved(event.unchecked_ref()) {
                over(&key, at);
            }
        });
        let up = window_event_listener_untyped("pointerup", move |event| {
            if let Some(key) = drag.up(event.unchecked_ref()) {
                dropped(&key);
            }
        });
        let cancel = window_event_listener_untyped("pointercancel", move |_| drag.cancel());
        let key = window_event_listener(leptos::ev::keydown, move |event| {
            if event.key() == "Escape" {
                drag.cancel();
            }
        });
        on_cleanup(move || {
            for listener in [moved, up, cancel, key] {
                listener.remove();
            }
        });
        drag
    }

    /// The main button went down on `thing`. A finger scrolls where it presses,
    /// so call this for one only on a handle with `touch-action: none`.
    pub fn press(&self, key: impl Into<String>, thing: &Element, event: &PointerEvent) {
        self.dropped.set_value(false);
        if event.button() != 0 || !event.is_primary() {
            return;
        }
        let place = thing.get_bounding_client_rect();
        let from = point(event);
        self.held.set(Some(Held {
            key: key.into(),
            pointer: event.pointer_id(),
            from,
            corner: (place.left() - from.0, place.top() - from.1),
            width: place.width(),
            at: from,
            dragging: false,
        }));
    }

    fn moved(&self, event: &PointerEvent) -> Option<(String, Point)> {
        let at = point(event);
        let key = self.held.with_untracked(|held| {
            let held = held.as_ref()?;
            let (x, y) = (at.0 - held.from.0, at.1 - held.from.1);
            let far = x * x + y * y >= START * START;
            let ours = held.pointer == event.pointer_id() && (held.dragging || far);
            ours.then(|| held.key.clone())
        })?;
        // No text is selected on the way.
        event.prevent_default();
        self.held.update(|held| {
            if let Some(held) = held {
                held.at = at;
                held.dragging = true;
            }
        });
        Some((key, at))
    }

    fn up(&self, event: &PointerEvent) -> Option<String> {
        let held = self.held.get_untracked();
        let held = held.filter(|held| held.pointer == event.pointer_id())?;
        self.held.set(None);
        if !held.dragging {
            return None;
        }
        self.dropped.set_value(true);
        let dropped = self.dropped;
        set_timeout(
            move || {
                dropped.try_set_value(false);
            },
            CLICK,
        );
        Some(held.key)
    }

    pub fn cancel(&self) {
        if self.held.with_untracked(Option::is_some) {
            self.held.set(None);
        }
    }

    /// Whether the last press has just ended as a drag. Asking forgets it.
    pub fn just_dropped(&self) -> bool {
        self.dropped
            .try_update_value(std::mem::take)
            .unwrap_or(false)
    }

    fn read<T: Default>(&self, read: impl FnOnce(&Held) -> T) -> T {
        self.held.with(|held| {
            let held = held.as_ref().filter(|held| held.dragging);
            held.map(read).unwrap_or_default()
        })
    }

    pub fn is_on(&self) -> bool {
        self.read(|_| true)
    }

    pub fn holds(&self, key: &str) -> bool {
        self.read(|held| held.key == key)
    }

    // For a thing that follows the pointer. An empty value takes a style away.

    fn pixels(&self, key: &str, read: impl FnOnce(&Held) -> f64) -> String {
        self.read(|held| (held.key == key).then(|| px(read(held))))
            .unwrap_or_default()
    }

    pub fn left(&self, key: &str) -> String {
        self.pixels(key, |held| held.at.0 + held.corner.0)
    }

    pub fn top(&self, key: &str) -> String {
        self.pixels(key, |held| held.at.1 + held.corner.1)
    }

    pub fn width(&self, key: &str) -> String {
        self.pixels(key, |held| held.width)
    }
}

fn point(event: &PointerEvent) -> Point {
    (f64::from(event.client_x()), f64::from(event.client_y()))
}

/// Lets a list go on while something is held at its edge.
pub fn scroll_near_edge(list: &Element, at: Point) {
    let place = list.get_bounding_client_rect();
    let by = |at: f64, from: f64, to: f64| {
        if at < from + EDGE {
            -SPEED
        } else if at > to - EDGE {
            SPEED
        } else {
            0.
        }
    };
    list.scroll_by_with_x_and_y(
        by(at.0, place.left(), place.right()),
        by(at.1, place.top(), place.bottom()),
    );
}
