//! Moving a card with the mouse. It does the same as the keys and the card's menu.

use aulora_api::Id;
use gpui::{Context, DragMoveEvent, EntityId, SharedString, Window, div, prelude::*, px};

use super::BoardView;
use crate::desk::Colors;
use aulora_ui_gpui::kit;

/// How near the edge of a column the pointer makes it scroll, and by how much each time.
const EDGE: f32 = 32.;
const STEP: f32 = 24.;

pub(super) struct DragCard {
    /// Whose board it is. Another account can have one with the same ID.
    pub model: EntityId,
    pub board: Id,
    pub card: Id,
}

/// The card under the pointer.
pub(super) struct Ghost(pub SharedString, pub Colors);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let colors = self.1;
        div()
            .max_w(kit::space(60))
            .p_2()
            .rounded(kit::space(1))
            .bg(kit::color(colors.surface_3))
            .border_1()
            .border_color(kit::color(colors.accent))
            .text_color(kit::color(colors.text))
            .truncate()
            .child(self.0.clone())
    }
}

/// Where a card would go if it were let go now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Over {
    pub lane: usize,
    /// In front of this card, or at the end.
    pub before: Option<Id>,
}

impl BoardView {
    pub(super) fn drag(
        &mut self,
        lane: usize,
        event: &DragMoveEvent<DragCard>,
        cx: &mut Context<Self>,
    ) {
        let drag = event.drag(cx);
        if drag.board != self.id || drag.model != self.desk.model.entity_id() {
            return;
        }
        let at = event.event.position;
        let next = if event.bounds.contains(&at) {
            let list = &self.lanes[lane].list;
            let view = list.viewport_bounds();
            if at.y < view.top() + px(EDGE) {
                list.scroll_by(px(-STEP));
            } else if at.y > view.bottom() - px(EDGE) {
                list.scroll_by(px(STEP));
            }
            let before = self.slot(lane, at.y).before;
            Some(Over { lane, before })
        } else if self.over.as_ref().is_some_and(|over| over.lane == lane) {
            None
        } else {
            // Another column has it.
            return;
        };
        if self.over != next {
            self.over = next;
            cx.notify();
        }
    }

    pub(super) fn drop_on(&mut self, lane: usize, drag: &DragCard, cx: &mut Context<Self>) {
        let over = self.over.take().filter(|over| over.lane == lane);
        cx.notify();
        let before = over.and_then(|over| over.before);
        // In front of itself is where it is.
        if before.as_ref() == Some(&drag.card) {
            return;
        }
        let to = aulora_client_board::Slot {
            column: self.lanes[lane].column.clone(),
            before,
        };
        let desk = self.desk.clone();
        desk.with(cx, |boards, now| boards.go(&drag.card, to, now));
    }
}
