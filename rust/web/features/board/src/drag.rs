//! Dragging a card with a mouse, a pen or a finger.
//!
//! A mouse can take the whole card. A finger takes the button for moving,
//! because everywhere else it scrolls. Nothing moves before the pointer has
//! gone a little, so that a click stays a click.
use crate::model::Open;
use aulora_api::Id;
use aulora_client_board::Slot;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, PointerEvent};

/// Pixels until a press is a drag.
const START: f64 = 5.;
/// This close to the side of the board, it scrolls.
const EDGE: f64 = 48.;
const SPEED: f64 = 14.;

#[derive(Clone, Debug, PartialEq)]
struct Held {
    card: Id,
    pointer: i32,
    /// Where it was pressed.
    from: (f64, f64),
    /// The card's corner from there, and its width.
    corner: (f64, f64),
    width: f64,
    at: (f64, f64),
    dragging: bool,
    to: Option<Slot>,
}

#[derive(Clone, Copy)]
pub struct Drag {
    open: Open,
    held: RwSignal<Option<Held>>,
    /// The click that ends a drag isn't one.
    dropped: StoredValue<bool>,
}

impl Drag {
    /// Listens to the page, because a pointer leaves the card at once.
    pub fn new(open: Open) -> Self {
        let drag = Self {
            open,
            held: RwSignal::new(None),
            dropped: StoredValue::new(false),
        };
        let moved = window_event_listener_untyped("pointermove", move |event| {
            drag.moved(event.unchecked_ref());
        });
        let up = window_event_listener_untyped("pointerup", move |event| {
            drag.up(event.unchecked_ref());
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

    pub fn press(&self, card: &Id, event: &PointerEvent) {
        self.dropped.set_value(false);
        if event.button() != 0 || !event.is_primary() {
            return;
        }
        let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return;
        };
        let on_button = target.closest(".move").ok().flatten().is_some();
        if event.pointer_type() == "touch" && !on_button {
            return;
        }
        let Some(tile) = target.closest("[data-card]").ok().flatten() else {
            return;
        };
        let place = tile.get_bounding_client_rect();
        let from = (f64::from(event.client_x()), f64::from(event.client_y()));
        self.held.set(Some(Held {
            card: card.clone(),
            pointer: event.pointer_id(),
            from,
            corner: (place.left() - from.0, place.top() - from.1),
            width: place.width(),
            at: from,
            dragging: false,
            to: None,
        }));
    }

    fn moved(&self, event: &PointerEvent) {
        let at = (f64::from(event.client_x()), f64::from(event.client_y()));
        let ours = self.held.with_untracked(|held| {
            held.as_ref().is_some_and(|held| {
                let (x, y) = (at.0 - held.from.0, at.1 - held.from.1);
                let far = x * x + y * y >= START * START;
                held.pointer == event.pointer_id() && (held.dragging || far)
            })
        });
        if !ours {
            return;
        }
        // No text is selected on the way.
        event.prevent_default();
        self.held.update(|held| {
            if let Some(held) = held {
                held.at = at;
                held.dragging = true;
            }
        });
        let to = self.under(at);
        self.held.update(|held| {
            if let Some(held) = held {
                held.to = to;
            }
        });
        scroll_near_edge(at.0);
    }

    /// The place that the pointer is over.
    fn under(&self, (x, y): (f64, f64)) -> Option<Slot> {
        let column = document()
            .element_from_point(x as f32, y as f32)?
            .closest("[data-column]")
            .ok()??;
        let id = column.get_attribute("data-column")?;
        let card = self
            .held
            .with_untracked(|held| held.as_ref().map(|held| held.card.clone()))?;
        let full = self.open.read(|live| {
            let columns = &live.board().columns;
            let own = columns.iter().find(|own| own.id == id);
            own.is_none_or(|own| live.is_full(own, Some(&card)))
        });
        if full != Some(false) {
            return None;
        }
        let tiles = column.query_selector_all("[data-card]").ok()?;
        let before = (0..tiles.length())
            .filter_map(|at| tiles.get(at)?.dyn_into::<Element>().ok())
            .filter(|tile| tile.get_attribute("data-card").as_deref() != Some(card.as_str()))
            .find(|tile| {
                let place = tile.get_bounding_client_rect();
                y < place.top() + place.height() / 2.
            })
            .and_then(|tile| Id::new(tile.get_attribute("data-card")?));
        Some(Slot { column: id, before })
    }

    fn up(&self, event: &PointerEvent) {
        let held = self.held.get_untracked();
        let Some(held) = held.filter(|held| held.pointer == event.pointer_id()) else {
            return;
        };
        self.held.set(None);
        if !held.dragging {
            return;
        }
        self.dropped.set_value(true);
        if let Some(to) = held.to {
            self.open.go(&held.card, to);
        }
    }

    pub fn cancel(&self) {
        if self.held.with_untracked(Option::is_some) {
            self.held.set(None);
        }
    }

    /// Whether the last press ended as a drag. Asking forgets it.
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

    pub fn holds(&self, card: &Id) -> bool {
        self.read(|held| held.card == *card)
    }

    pub fn is_before(&self, card: &Id) -> bool {
        self.read(|held| {
            let to = held.to.as_ref();
            to.is_some_and(|to| to.before.as_ref() == Some(card))
        })
    }

    pub fn is_at_end(&self, column: &str) -> bool {
        self.read(|held| {
            let to = held.to.as_ref();
            to.is_some_and(|to| to.before.is_none() && to.column == column)
        })
    }

    // The dragged card follows the pointer. An empty value takes a style away.

    fn pixels(&self, card: &Id, read: impl FnOnce(&Held) -> f64) -> String {
        self.read(|held| (held.card == *card).then(|| format!("{}px", read(held))))
            .unwrap_or_default()
    }

    pub fn left(&self, card: &Id) -> String {
        self.pixels(card, |held| held.at.0 + held.corner.0)
    }

    pub fn top(&self, card: &Id) -> String {
        self.pixels(card, |held| held.at.1 + held.corner.1)
    }

    pub fn width(&self, card: &Id) -> String {
        self.pixels(card, |held| held.width)
    }
}

fn scroll_near_edge(x: f64) {
    let found = document().query_selector("[data-view]:not([inert]) .columns");
    let Some(board) = found.ok().flatten() else {
        return;
    };
    let board: HtmlElement = board.unchecked_into();
    let place = board.get_bounding_client_rect();
    let by = if x < place.left() + EDGE {
        -SPEED
    } else if x > place.right() - EDGE {
        SPEED
    } else {
        return;
    };
    board.scroll_by_with_x_and_y(by, 0.);
}
