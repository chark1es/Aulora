//! One column: its name, how many cards it has, and its rows. Only those in view are drawn.

use std::cell::OnceCell;

use aulora_boards::{Key, Row};
use aulora_client_board::Slot;
use aulora_ui_gpui::{
    kit::{self, Kind},
    rows::{ListState, RowKey, list},
};
use gpui::{
    AnyElement, Context, Div, DragMoveEvent, FocusHandle, Role, Stateful, Window, div, prelude::*,
    px,
};

use super::{BoardView, drag::DragCard};
use crate::desk::{col, row, small};

/// How wide a column is, in steps of four pixels. A narrow window has less.
const WIDTH: u16 = 72;

pub(super) struct Lane {
    pub column: String,
    pub rows: Vec<Row>,
    pub list: ListState,
    /// The button that opens the field for a new card.
    pub opener: OnceCell<FocusHandle>,
}

impl Lane {
    pub fn new(column: String) -> Self {
        Self {
            column,
            rows: vec![],
            list: ListState::new(0, px(400.)).from_top(),
            opener: OnceCell::new(),
        }
    }
}

/// What to put in the place of what: the rows that stay at both ends don't change.
pub(super) fn different(old: &[Row], new: &[Row]) -> (usize, usize) {
    let same = |(a, b): &(&Row, &Row)| a.key == b.key;
    let head = old.iter().zip(new).take_while(same).count();
    let left = old[head..].iter().rev().zip(new[head..].iter().rev());
    (head, left.take_while(same).count())
}

impl BoardView {
    /// Takes over the rows of a column that are different.
    pub(super) fn fill(&mut self, at: usize, cx: &mut Context<Self>) {
        let column = self.lanes[at].column.clone();
        let open = self.open(cx);
        let rows = open.map_or(vec![], |open| open.rows(&column, &self.filter));
        for row in &rows {
            self.focus
                .entry(row.key.clone())
                .or_insert_with(|| cx.focus_handle());
            let next = self.numbers.len() as u64;
            self.numbers.entry(row.key.clone()).or_insert(next);
        }
        let key = |row: &Row| RowKey {
            id: self.numbers[&row.key],
            revision: row.revision as u32,
        };
        let lane = &mut self.lanes[at];
        let (head, tail) = different(&lane.rows, &rows);
        let range = head..lane.rows.len() - tail;
        let new = &rows[head..rows.len() - tail];
        if !range.is_empty() || !new.is_empty() {
            let new = new
                .iter()
                .map(|row| (key(row), self.focus.get(&row.key).cloned()));
            lane.list.splice_rows(range, new);
        }
        let ends = (0..head).chain(rows.len() - tail..rows.len());
        let before = lane.rows.len();
        for now in ends {
            // Counted from the end behind what is different.
            let then = if now < head {
                now
            } else {
                now + before - rows.len()
            };
            if lane.rows[then].revision != rows[now].revision {
                lane.list.change(now, key(&rows[now]));
            }
        }
        lane.rows = rows;
    }

    /// The row that Tab leads to: where someone was last, or else the first one in view.
    fn stop(&self) -> Option<(usize, usize)> {
        let seen = |(lane, at): &(usize, usize)| self.lanes[*lane].list.in_view().contains(at);
        let current = self.current.as_ref().and_then(|key| self.find(key));
        current.filter(seen).or_else(|| {
            let mut lanes = self.lanes.iter().enumerate();
            let (at, lane) = lanes.find(|(_, lane)| !lane.rows.is_empty())?;
            let top = lane.list.logical_scroll_top().item_ix;
            Some((at, top.min(lane.rows.len() - 1)))
        })
    }

    pub(super) fn columns(&self, w: &Window, cx: &Context<Self>) -> AnyElement {
        let stop = self.stop();
        let lanes = (0..self.lanes.len()).map(|at| {
            let stop = stop.filter(|(lane, _)| *lane == at).map(|(_, row)| row);
            self.column(at, stop, w, cx)
        });
        let lanes: Vec<_> = lanes.collect();
        div()
            .id(self.desk.id("columns"))
            .flex()
            .size_full()
            .gap_2()
            .p_2()
            .overflow_x_scroll()
            .track_scroll(&self.across)
            .children(lanes.into_iter().flatten())
            .into_any_element()
    }

    fn column(
        &self,
        at: usize,
        stop: Option<usize>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let colors = self.desk.colors(cx);
        let lane = &self.lanes[at];
        let board = self.board(cx)?;
        let own = board.columns.iter().find(|own| own.id == lane.column)?;
        let (all, shown) = self.open(cx)?.count(&lane.column, &self.filter);
        let cards = if all == 1 { "card" } else { "cards" };
        let count = if self.filter.is_empty() {
            all.to_string()
        } else {
            format!("{shown} of {all}")
        };
        let limit = own.wip_limit;
        let spoken = match limit {
            Some(limit) => format!("{}, {count} {cards}, at most {limit}", own.name),
            None => format!("{}, {count} {cards}", own.name),
        };
        let full = limit.is_some_and(|limit| all >= limit as usize);
        let count = match limit {
            Some(limit) => format!("{count}, at most {limit}"),
            None => count,
        };
        let id = |part: &str| self.desk.id(&format!("column.{part}.{}", lane.column));
        let arranges = self.arranges(cx).is_ok();
        let adding = self.adding.as_ref();
        let adding = adding.filter(|adding| adding.column == lane.column);
        let opener = lane.opener.get_or_init(|| cx.focus_handle().tab_stop(true));
        let column = lane.column.clone();
        let head = row()
            .flex_none()
            .gap_2()
            .px_2()
            .child(
                kit::section(id("name"), own.name.clone())
                    .min_w_0()
                    .truncate(),
            )
            .child(small(colors, count).flex_1())
            .when(arranges, |x| {
                let words = if adding.is_some() { "Close" } else { "Add" };
                x.child(
                    kit::button(colors, id("add"), words, Kind::Quiet, true)
                        .aria_label(format!("Add a card to {}", own.name))
                        .aria_expanded(adding.is_some())
                        .track_focus(opener)
                        .on_click(cx.listener(move |this, _, _, cx| this.add_to(&column, cx))),
                )
            });
        let form = adding.map(|adding| {
            let field = adding.field.show_bare(colors, w, cx);
            let ready = !adding.known.trim().is_empty();
            let spot = aulora_boards::BoardSpot::NewCard(lane.column.clone());
            let form = self.open(cx).and_then(|open| open.form(&spot));
            let refused = form.and_then(|form| match &form.state {
                aulora_boards::FormState::Refused(why) => Some(why.clone()),
                _ => None,
            });
            let refused = refused.or_else(|| full.then(|| "This column is full.".to_owned()));
            col()
                .flex_none()
                .gap_2()
                .px_2()
                .child(field)
                .children(refused.map(|why| kit::status(colors, id("problem"), why, true)))
                .child(
                    kit::button(colors, id("save"), "Add card", Kind::Main, ready)
                        .when(ready, |x| {
                            x.on_click(cx.listener(|this, _, _, cx| this.add(cx)))
                        }),
                )
        });
        let view = cx.entity().downgrade();
        let rows = list(lane.list.clone(), move |row, w, cx| {
            let drawn = view.update(cx, |this, cx| this.tile(at, row, stop, w, cx));
            drawn.unwrap_or_else(|_| div().into_any_element())
        });
        let empty = lane.rows.is_empty().then(|| {
            let words = if all > 0 {
                "The filter shows none of its cards."
            } else {
                "No cards here."
            };
            kit::note(colors, id("empty"), words)
                .absolute()
                .top_0()
                .px_2()
        });
        let over = self.over.as_ref().filter(|over| over.lane == at);
        let ends = over.is_some_and(|over| over.before.is_none());
        let takes = (self.id.clone(), self.desk.model.entity_id());
        Some(
            col()
                .id(id("lane"))
                .flex_none()
                .w(kit::space(WIDTH))
                .max_w_full()
                .h_full()
                .gap_2()
                .py_2()
                .rounded(kit::space(2))
                .border_1()
                .border_color(gpui::transparent_black())
                .bg(kit::color(colors.surface_1))
                .when(over.is_some(), |x| {
                    x.border_color(kit::color(colors.accent))
                })
                .can_drop(move |drag, _, _| {
                    let drag = drag.downcast_ref::<DragCard>();
                    arranges
                        && drag.is_some_and(|drag| (&drag.board, drag.model) == (&takes.0, takes.1))
                })
                .on_drag_move(
                    cx.listener(move |this, event: &DragMoveEvent<DragCard>, _, cx| {
                        this.drag(at, event, cx);
                    }),
                )
                .on_drop(cx.listener(move |this, drag: &DragCard, _, cx| {
                    this.drop_on(at, drag, cx);
                }))
                .child(head)
                .children(form)
                .child(
                    div()
                        .id(id("cards"))
                        .accessibility_id(id("cards"))
                        .role(Role::List)
                        .aria_label(spoken)
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(rows.size_full())
                        .children(empty),
                )
                .when(ends, |x| {
                    x.child(
                        div()
                            .flex_none()
                            .mx_2()
                            .h(px(2.))
                            .bg(kit::color(colors.accent)),
                    )
                }),
        )
    }

    /// In front of which card a place on screen is. Nothing for the end of the column.
    pub(super) fn slot(&self, at: usize, y: gpui::Pixels) -> Slot {
        let lane = &self.lanes[at];
        let top = lane.list.logical_scroll_top().item_ix;
        let mut before = None;
        for (row, own) in lane.rows.iter().enumerate().skip(top) {
            let Some(bounds) = lane.list.bounds_for_item(row) else {
                break;
            };
            if y < bounds.center().y {
                if let Key::Card(card) = &own.key {
                    before = Some(card.clone());
                }
                break;
            }
        }
        Slot {
            column: lane.column.clone(),
            before,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::Id;

    fn rows(cards: &str) -> Vec<Row> {
        let row = |card: char| Row {
            key: Key::Card(Id::new(card).unwrap()),
            revision: 0,
        };
        cards.chars().map(row).collect()
    }

    #[test]
    fn only_the_rows_in_the_middle_are_put_in_again() {
        for (old, new, kept) in [
            ("", "abc", (0, 0)),
            ("abc", "abc", (3, 0)),
            ("abcd", "acd", (1, 2)),
            ("abcd", "abxcd", (2, 2)),
            ("abcd", "acbd", (1, 1)),
            // The same card is never counted at both ends.
            ("aa", "a", (1, 0)),
        ] {
            assert_eq!(different(&rows(old), &rows(new)), kept, "{old} {new}");
        }
    }
}
