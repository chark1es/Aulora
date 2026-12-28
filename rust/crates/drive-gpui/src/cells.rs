//! How the chosen cells of a workbook look, and changing that: a row of buttons, and under it
//! number formats, colours or sizes. What can be changed, `aulora_client_edit::cells` knows.

use aulora_api::documents::{Content, Edits};
use aulora_client_edit::{
    canvas::Look,
    cells::{Chosen, Join},
    format::at_cells,
    look::Table,
};
use aulora_ui_gpui::kit::{self, Kind};
use gpui::{Context, Div, Stateful, Window, div, prelude::*};

use crate::{
    canvas::swatch,
    grid::{Grids, WAITS},
    paper::{Held, Shows},
};

/// What there is too much of to be shown all the time. One of them is open at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Numbers,
    Colors,
    Sizes,
}

const GROUPS: [(Group, &str, &str); 3] = [
    (Group::Numbers, "form.numbers", "Number format"),
    (Group::Colors, "form.colors", "Colours"),
    (Group::Sizes, "form.sizes", "Sizes"),
];

/// What a view has open of all this.
#[derive(Default)]
pub struct Form {
    open: bool,
    group: Option<Group>,
    /// Cells that hold something would be emptied by showing all as one: how many, and the steps.
    pub joins: Option<(usize, Edits)>,
}

/// A view that shows a table whose cells can look in different ways.
pub trait Forms: Grids {
    /// Opens the formats for what is chosen. A CSV file has none.
    fn form_button(&self, held: &Held, cx: &Context<Self>) -> Option<Stateful<Div>> {
        if !matches!(held.content, Content::Workbook(_)) || !self.may_change(cx) {
            return None;
        }
        let open = self.paper().grid.form.open;
        let button = self.press("form", "Format", true, cx, |this, _, cx| {
            let form = &mut this.paper_mut().grid.form;
            (form.open, form.joins) = (!form.open, None);
            cx.notify();
        });
        Some(button.aria_expanded(open))
    }

    fn has_form(&self) -> bool {
        self.paper().grid.form.open
    }

    /// All that can be changed about how the chosen cells look.
    fn drawn_form(&self, held: &Held, table: &Table, cx: &Context<Self>) -> Div {
        let grid = &self.paper().grid;
        let all = Chosen {
            content: &held.content,
            table,
            layout: &grid.layout,
            at: grid.chosen,
            area: grid.area(),
        };
        if !all.is_book() || !self.may_change(cx) {
            return div();
        }
        let may = self.may_restructure(cx);
        let marks = at_cells(&held.content, table, all.at, &all.area);
        let groups = GROUPS.map(|(group, key, words)| {
            let open = grid.form.group == Some(group);
            self.press(key, words, true, cx, move |this, _, cx| {
                this.paper_mut().grid.form.group = (!open).then_some(group);
                cx.notify();
            })
            .aria_expanded(open)
        });
        let join = all.can_join().then(|| {
            self.press(
                "do.join",
                "Show them as one cell",
                may,
                cx,
                Self::join_cells,
            )
        });
        let split = all.split().map(|offer| {
            self.press("do.split", offer.words, may, cx, move |this, w, cx| {
                this.restructure(offer.edits.clone(), w, cx);
            })
        });
        let line = |looks: Vec<Look>| {
            let looks = looks.into_iter().map(|look| self.drawn_form_look(look, cx));
            let looks: Vec<_> = looks.collect();
            div().flex().flex_wrap().gap_1().children(looks)
        };
        let group = match grid.form.group {
            None => vec![],
            Some(Group::Numbers) => vec![line(all.numbers())],
            Some(Group::Colors) => vec![line(all.inks()), line(all.fills())],
            Some(Group::Sizes) => vec![line(all.sizes()), line(all.lines())],
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .gap_2()
            .child(self.styles(marks, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(groups)
                    .children(join)
                    .children(split),
            )
            .children(group)
            .children(self.join_question(may, cx))
    }

    fn drawn_form_look(&self, look: Look, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.at().colors(cx);
        let may = self.may_restructure(cx);
        let id = self.part(&format!("look.{}", look.key));
        let is_ink = look.key.starts_with("ink.");
        let button = if is_ink || look.key.starts_with("fill.") {
            swatch(colors, id, &look, is_ink)
        } else {
            let kind = if look.on { Kind::Main } else { Kind::Other };
            kit::button(colors, id, look.words, kind, may)
        };
        let edits = look.edits;
        button.aria_selected(look.on).when(may, |x| {
            x.on_click(cx.listener(move |this, _, _, cx| this.form_cells(edits.clone(), cx)))
        })
    }

    /// Changes how the chosen cells look. They stay chosen.
    fn form_cells(&mut self, edits: Edits, cx: &mut Context<Self>) {
        let paper = self.paper();
        let table = paper.held.as_ref().and_then(|held| {
            let table = held.tables.get(paper.table)?;
            Some((held, table))
        });
        let Some((held, table)) = table else { return };
        let all = Chosen {
            content: &held.content,
            table,
            layout: &paper.grid.layout,
            at: paper.grid.chosen,
            area: paper.grid.area(),
        };
        if let Some(why) = all.too_many() {
            self.complain(why.into());
            cx.notify();
            return;
        }
        self.restyle(edits, cx);
    }

    /// Shows the chosen cells as one, or asks first if something would go by that.
    fn join_cells(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        let paper = self.paper();
        let Some(held) = &paper.held else { return };
        let Some(table) = held.tables.get(paper.table) else {
            return;
        };
        let all = Chosen {
            content: &held.content,
            table,
            layout: &paper.grid.layout,
            at: paper.grid.chosen,
            area: paper.grid.area(),
        };
        // Nobody knows what would go of cells that aren't here.
        let join = if self.is_here(&all.area) {
            all.join()
        } else {
            Join::No(WAITS)
        };
        match join {
            Join::Now(edits) => self.restructure(edits, w, cx),
            Join::Empties(count, edits) => {
                self.paper_mut().grid.form.joins = Some((count, edits));
                cx.notify();
            }
            Join::No(why) => {
                self.complain(why.into());
                cx.notify();
            }
        }
    }

    fn join_question(&self, may: bool, cx: &Context<Self>) -> Option<Div> {
        let (count, edits) = self.paper().grid.form.joins.clone()?;
        let colors = self.at().colors(cx);
        let words = match count {
            1 => "Only what is in the first cell is kept. One other cell holds something, and that goes.".to_owned(),
            _ => format!("Only what is in the first cell is kept. {count} other cells hold something, and that goes."),
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(kit::status(colors, self.part("join.asks"), words, true))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(self.press(
                            "join.do",
                            "Empty them and show all as one",
                            may,
                            cx,
                            move |this, w, cx| {
                                this.paper_mut().grid.form.joins = None;
                                this.restructure(edits.clone(), w, cx);
                            },
                        ))
                        .child(
                            self.press("join.leave", "Leave them", true, cx, |this, _, cx| {
                                this.paper_mut().grid.form.joins = None;
                                cx.notify();
                            }),
                        ),
                ),
        )
    }
}

impl<T: Shows> Forms for T {}
