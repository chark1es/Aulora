//! Dragging a card with a mouse, a pen or a finger.
//!
//! A mouse can take the whole card. A finger takes the button for moving,
//! because everywhere else it scrolls.
use crate::model::Open;
use aulora_api::Id;
use aulora_client_board::Slot;
use aulora_web_ui::Point;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, PointerEvent};

#[derive(Clone, Copy)]
pub struct Drag {
    held: aulora_web_ui::Drag,
    /// Where the card goes if it is let go now.
    to: RwSignal<Option<Slot>>,
}

impl Drag {
    pub fn new(open: Open) -> Self {
        let to = RwSignal::new(None::<Slot>);
        let over = move |card: &str, at: Point| {
            to.set(Id::new(card).and_then(|card| under(open, &card, at)));
            let board = document().query_selector("[data-view]:not([inert]) .columns");
            if let Some(board) = board.ok().flatten() {
                aulora_web_ui::scroll_near_edge(&board, at);
            }
        };
        let dropped = move |card: &str| {
            let to = to.try_update(Option::take).flatten();
            if let (Some(card), Some(to)) = (Id::new(card), to) {
                open.go(&card, to);
            }
        };
        Self {
            held: aulora_web_ui::Drag::new(over, dropped),
            to,
        }
    }

    pub fn press(&self, card: &Id, event: &PointerEvent) {
        let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return;
        };
        let on_button = target.closest(".move").ok().flatten().is_some();
        if event.pointer_type() == "touch" && !on_button {
            return;
        }
        if let Some(tile) = target.closest("[data-card]").ok().flatten() {
            self.to.set(None);
            self.held.press(card.as_str(), &tile, event);
        }
    }

    pub fn cancel(&self) {
        self.held.cancel();
    }

    /// Whether the last press has just ended as a drag. Asking forgets it.
    pub fn just_dropped(&self) -> bool {
        self.held.just_dropped()
    }

    pub fn holds(&self, card: &Id) -> bool {
        self.held.holds(card.as_str())
    }

    fn goes(&self, there: impl FnOnce(&Slot) -> bool) -> bool {
        self.held.is_on() && self.to.with(|to| to.as_ref().is_some_and(there))
    }

    pub fn is_before(&self, card: &Id) -> bool {
        self.goes(|to| to.before.as_ref() == Some(card))
    }

    pub fn is_at_end(&self, column: &str) -> bool {
        self.goes(|to| to.before.is_none() && to.column == column)
    }

    pub fn left(&self, card: &Id) -> String {
        self.held.left(card.as_str())
    }

    pub fn top(&self, card: &Id) -> String {
        self.held.top(card.as_str())
    }

    pub fn width(&self, card: &Id) -> String {
        self.held.width(card.as_str())
    }
}

/// The place that the pointer is over.
fn under(open: Open, card: &Id, (x, y): Point) -> Option<Slot> {
    let column = document()
        .element_from_point(x as f32, y as f32)?
        .closest("[data-column]")
        .ok()??;
    let id = column.get_attribute("data-column")?;
    let full = open.read(|live| {
        let columns = &live.board().columns;
        let own = columns.iter().find(|own| own.id == id);
        own.is_none_or(|own| live.is_full(own, Some(card)))
    });
    if full != Some(false) {
        return None;
    }
    let tiles = column.query_selector_all("[data-card], [data-next]").ok()?;
    let before = (0..tiles.length())
        .filter_map(|at| tiles.get(at)?.dyn_into::<Element>().ok())
        .filter(|tile| tile.get_attribute("data-card").as_deref() != Some(card.as_str()))
        .find_map(|tile| {
            // Below all that are drawn comes the first that isn't, and not the end.
            if let Some(next) = tile.get_attribute("data-next") {
                return Some(next);
            }
            let place = tile.get_bounding_client_rect();
            let is_above = y < place.top() + place.height() / 2.;
            is_above.then(|| tile.get_attribute("data-card")).flatten()
        })
        .and_then(Id::new);
    Some(Slot { column: id, before })
}
