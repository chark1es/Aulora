//! A table that scrolls in both directions to its real end, with the letters and numbers of its
//! columns and rows always in sight. Only the cells in view are drawn. Of a Google Sheet only
//! some are here, and the others are asked for once somebody rests at them.

use std::{
    cell::{Cell, OnceCell},
    ops::Range,
    rc::Rc,
    time::Duration,
};

use aulora_api::documents::Content;
use aulora_client_edit::look::{Table, letters, name_of};
use aulora_ui_gpui::kit;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollEvent, Stateful, Task,
    Window, canvas, div, prelude::*, px,
};

use crate::paper::{Held, Shows, marked};

/// The most rows and columns of a workbook.
const MOST: (usize, usize) = (1_048_576, 16_384);
/// So many empty rows and columns come after the last filled cell, for something new.
const EMPTY: (usize, usize) = (20, 5);
/// So many rows and columns around those in view are asked for as well.
const AHEAD: (usize, usize) = (100, 20);
/// Google answers only so often, so cells are asked for once nobody has scrolled for this long.
const RESTS: Duration = Duration::from_millis(150);
/// The shortest handle of a bar, in pixels.
const HANDLE: f64 = 24.;

const WAITS: &str = "These cells aren’t here yet.";
const ENDS: &str = "This row ends before that column, so there is no cell to change.";
const LOCKED: &str = "This cell can’t be changed here.";

/// Rows or columns, with how much room there is for them. Pixels are `f64`, since a million rows
/// have more of them than an `f32` can count.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Axis {
    /// How long each of them is.
    one: f64,
    count: usize,
    room: f64,
}

impl Axis {
    /// As far as it goes.
    fn end(&self) -> f64 {
        (self.one * self.count as f64 - self.room).max(0.)
    }

    fn within(&self, at: f64) -> f64 {
        at.clamp(0., self.end())
    }

    /// Those that are in view, also in part.
    fn visible(&self, at: f64) -> Range<usize> {
        let last = ((at + self.room) / self.one).ceil() as usize;
        let last = last.min(self.count);
        ((at / self.one).floor() as usize).min(last)..last
    }

    /// The nearest place where all of this one is in view.
    fn showing(&self, at: f64, index: usize) -> f64 {
        let from = index as f64 * self.one;
        let to = from + self.one;
        let near = if to > at + self.room {
            to - self.room
        } else {
            at
        };
        self.within(near.min(from))
    }

    /// How many a page has.
    fn page(&self) -> usize {
        ((self.room / self.one) as usize).saturating_sub(1).max(1)
    }

    /// Where the handle of the bar begins, and how long it is. Nothing if everything fits.
    fn handle(&self, at: f64) -> Option<(f64, f64)> {
        let end = self.end();
        if end <= 0. || self.room <= 0. {
            return None;
        }
        let part = self.room / (self.one * self.count as f64);
        let long = (self.room * part).max(HANDLE).min(self.room);
        Some(((self.room - long) * at / end, long))
    }

    /// The other way round: the place for a handle that begins here.
    fn pulled(&self, handle: f64) -> f64 {
        let long = self.handle(0.).map_or(self.room, |(_, long)| long);
        let way = self.room - long;
        if way <= 0. {
            return 0.;
        }
        self.within(handle / way * self.end())
    }
}

/// Which of the cells are here, of a sheet that is this large.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub rows: Range<usize>,
    pub columns: Range<usize>,
    pub size: (usize, usize),
}

impl Part {
    fn holds(&self, rows: &Range<usize>, columns: &Range<usize>) -> bool {
        let inside = |own: &Range<usize>, all: &Range<usize>| {
            own.is_empty() || (all.start <= own.start && own.end <= all.end)
        };
        inside(rows, &self.rows) && inside(columns, &self.columns)
    }
}

/// Where the first of so many is, and how many: those in view and some around them.
fn around(seen: &Range<usize>, ahead: usize, count: usize) -> (u32, u32) {
    let first = seen.start.saturating_sub(ahead);
    let last = (seen.end + ahead).min(count);
    (first as u32, last.saturating_sub(first) as u32)
}

/// A key goes to this cell. Nothing if it isn't one of the table's.
fn next(
    key: &str,
    (row, column): (usize, usize),
    (down, right): (&Axis, &Axis),
    far: bool,
    aside: bool,
) -> Option<(usize, usize)> {
    let last = (down.count.checked_sub(1)?, right.count.checked_sub(1)?);
    let (row, column) = match key {
        "up" if far => (0, column),
        "down" if far => (last.0, column),
        "left" if far => (row, 0),
        "right" if far => (row, last.1),
        "up" => (row.saturating_sub(1), column),
        "down" => (row + 1, column),
        "left" => (row, column.saturating_sub(1)),
        "right" => (row, column + 1),
        "home" if far => (0, 0),
        "end" if far => last,
        "home" => (row, 0),
        "end" => (row, last.1),
        "pageup" if aside => (row, column.saturating_sub(right.page())),
        "pagedown" if aside => (row, column + right.page()),
        "pageup" => (row.saturating_sub(down.page()), column),
        "pagedown" => (row + down.page(), column),
        _ => return None,
    };
    Some((row.min(last.0), column.min(last.1)))
}

/// The handle of a bar that somebody holds.
#[derive(Clone, Copy, Debug)]
struct Pull {
    down: bool,
    /// Where on the handle they took it.
    off: f64,
}

/// What a view has of the table that it shows.
#[derive(Default)]
pub struct Grid {
    /// So many pixels are above the view, and to the left of it.
    at: (f64, f64),
    /// The row and the column that the keyboard is at.
    chosen: (usize, usize),
    /// Where the cells are in the window.
    area: Rc<Cell<Bounds<Pixels>>>,
    focus: OnceCell<FocusHandle>,
    pull: Option<Pull>,
    asks: Option<Task<()>>,
}

impl Grid {
    /// Another table is shown, from its beginning.
    pub fn begin(&mut self) {
        (self.at, self.chosen) = ((0., 0.), (0, 0));
        (self.pull, self.asks) = (None, None);
    }

    pub fn focus(&self, cx: &App) -> &FocusHandle {
        self.focus.get_or_init(|| cx.focus_handle().tab_stop(true))
    }

    fn axes(&self, (rows, columns): (usize, usize)) -> (Axis, Axis) {
        let room = self.area.get().size;
        let axis = |one: Pixels, count: usize, room: Pixels| Axis {
            one: f64::from(one.as_f32()),
            count,
            room: f64::from(room.as_f32()),
        };
        (
            axis(kit::space(8), rows, room.height),
            axis(kit::space(30), columns, room.width),
        )
    }
}

/// A view that shows a table.
pub trait Grids: Shows {
    /// How many rows and columns can be scrolled to.
    fn extent(&self, held: &Held, cx: &App) -> (usize, usize) {
        let paper = self.paper();
        if let Some(part) = &paper.part {
            return part.size;
        }
        let Some(table) = held.tables.get(paper.table) else {
            return (0, 0);
        };
        if matches!(held.content, Content::Workbook(_)) && self.may_change(cx) {
            let grown = |own: usize, more: usize, most: usize| (own + more).min(most.max(own));
            return (
                grown(table.rows, EMPTY.0, MOST.0),
                grown(table.columns, EMPTY.1, MOST.1),
            );
        }
        (table.rows, table.columns)
    }

    /// Both axes of what is shown.
    fn axes(&self, cx: &App) -> Option<(Axis, Axis)> {
        let paper = self.paper();
        let held = paper.held.as_ref()?;
        Some(paper.grid.axes(self.extent(held, cx)))
    }

    /// Why this cell can't be changed.
    fn no_change(&self, held: &Held, (row, column): (usize, usize)) -> Option<&'static str> {
        let paper = self.paper();
        let (rows, columns) = (row..row + 1, column..column + 1);
        let here = paper.part.as_ref();
        // What it holds isn't known, and somebody would type over it.
        if here.is_some_and(|part| !part.holds(&rows, &columns)) {
            return Some(WAITS);
        }
        let cell = held.tables.get(paper.table)?.get(row, column);
        match cell {
            Some(cell) => cell.locked.then_some(LOCKED),
            None => matches!(held.content, Content::Grid(_)).then_some(ENDS),
        }
    }

    /// Goes to a cell, and brings it into view.
    fn choose_cell(&mut self, to: (usize, usize), cx: &mut Context<Self>) {
        let Some((down, right)) = self.axes(cx) else {
            return;
        };
        let grid = &mut self.paper_mut().grid;
        grid.chosen = to;
        grid.at = (
            down.showing(grid.at.0, to.0),
            right.showing(grid.at.1, to.1),
        );
        self.rest_at(cx);
        cx.notify();
    }

    fn scroll_to(&mut self, to: (f64, f64), cx: &mut Context<Self>) {
        let Some((down, right)) = self.axes(cx) else {
            return;
        };
        let to = (down.within(to.0), right.within(to.1));
        let grid = &mut self.paper_mut().grid;
        if grid.at != to {
            grid.at = to;
            self.rest_at(cx);
            cx.notify();
        }
    }

    /// The rows and columns in view, if some of them aren't here.
    fn missing(&self, cx: &App) -> Option<(Range<usize>, Range<usize>, (usize, usize))> {
        let (paper, (down, right)) = (self.paper(), self.axes(cx)?);
        let at = (down.within(paper.grid.at.0), right.within(paper.grid.at.1));
        let (rows, columns) = (down.visible(at.0), right.visible(at.1));
        let part = paper.part.as_ref()?;
        (!part.holds(&rows, &columns)).then_some((rows, columns, part.size))
    }

    /// Asks for cells that are in view and not here, as soon as nobody scrolls any more.
    fn rest_at(&mut self, cx: &mut Context<Self>) {
        let asks = self.missing(cx).map(|_| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(RESTS).await;
                let _ = this.update(cx, |this, cx| this.ask_for_cells(cx));
            })
        });
        self.paper_mut().grid.asks = asks;
    }

    fn ask_for_cells(&mut self, cx: &mut Context<Self>) {
        // Other cells would come over what somebody types. They are asked for after that.
        if self.paper().is_changing(cx) {
            return;
        }
        let Some((rows, columns, size)) = self.missing(cx) else {
            return;
        };
        let rows = around(&rows, AHEAD.0, size.0);
        let columns = around(&columns, AHEAD.1, size.1);
        self.read_cells((rows.0, columns.0), (rows.1, columns.1), cx);
    }

    fn change_chosen(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.may_change(cx) || self.is_busy(cx) {
            return;
        }
        let paper = self.paper();
        let (row, column) = paper.grid.chosen;
        let Some(held) = &paper.held else { return };
        if let Some(why) = self.no_change(held, (row, column)) {
            self.complain(why.into());
            cx.notify();
            return;
        }
        self.enter_cell(row, column, w, cx);
    }

    fn grid_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        if mods.shift || mods.function {
            return;
        }
        let far = mods.control || mods.platform;
        let key = stroke.key.as_str();
        if matches!(key, "enter" | "f2") && !far && !mods.alt {
            if !event.is_held {
                self.change_chosen(w, cx);
            }
            return cx.stop_propagation();
        }
        // With Alt only the page keys, which go sideways then.
        if mods.alt && !key.starts_with("page") {
            return;
        }
        let Some((down, right)) = self.axes(cx) else {
            return;
        };
        let chosen = self.paper().grid.chosen;
        if let Some(to) = next(key, chosen, (&down, &right), far, mods.alt) {
            self.choose_cell(to, cx);
            cx.stop_propagation();
        }
    }

    /// The same keys from elsewhere on the page. They scroll, and nothing is chosen by them.
    fn turn_grid(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some((down, _)) = self.axes(cx) else {
            return false;
        };
        let at = self.paper().grid.at;
        let to = match key {
            "pageup" => at.0 - down.room,
            "pagedown" => at.0 + down.room,
            "up" => at.0 - down.one,
            "down" => at.0 + down.one,
            "home" => 0.,
            "end" => down.end(),
            _ => return false,
        };
        self.scroll_to((to, at.1), cx);
        true
    }

    fn wheel(&mut self, event: &ScrollEvent, w: &Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(w.line_height());
        let (mut y, mut x) = (f64::from(delta.y.as_f32()), f64::from(delta.x.as_f32()));
        // A mouse has only one wheel.
        if event.modifiers.shift && x == 0. {
            (y, x) = (0., y);
        }
        let at = self.paper().grid.at;
        self.scroll_to((at.0 - y, at.1 - x), cx);
        cx.stop_propagation();
    }

    /// Where the pointer is on a bar, from its beginning.
    fn on_bar(&self, at: Point<Pixels>, down: bool) -> f64 {
        let from = at - self.paper().grid.area.get().origin;
        f64::from(if down { from.y } else { from.x }.as_f32())
    }

    fn press_bar(&mut self, event: &MouseDownEvent, down: bool, cx: &mut Context<Self>) {
        let Some((rows, columns)) = self.axes(cx) else {
            return;
        };
        let (axis, at) = match (down, self.paper().grid.at) {
            (true, at) => (rows, at.0),
            (false, at) => (columns, at.1),
        };
        let here = self.on_bar(event.position, down);
        let Some((from, long)) = axis.handle(axis.within(at)) else {
            return;
        };
        // Beside the handle, its middle comes there.
        let on = (from..from + long).contains(&here);
        let off = if on { here - from } else { long / 2. };
        self.paper_mut().grid.pull = Some(Pull { down, off });
        self.pull_bar(event.position, cx);
        cx.notify();
    }

    fn pull_bar(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        let grid = &self.paper().grid;
        let (Some(pull), at) = (grid.pull, grid.at) else {
            return;
        };
        let Some((down, right)) = self.axes(cx) else {
            return;
        };
        let handle = self.on_bar(to, pull.down) - pull.off;
        let to = match pull.down {
            true => (down.pulled(handle), at.1),
            false => (at.0, right.pulled(handle)),
        };
        self.scroll_to(to, cx);
    }

    // What is drawn.

    /// The cell that the keyboard is at, and a way to change it for whoever uses a pointer.
    fn drawn_chosen(&self, held: &Held, table: &Table, cx: &Context<Self>) -> Div {
        let place = self.paper().grid.chosen;
        let cell = table.get(place.0, place.1);
        let cell = cell.as_deref();
        let holds = cell.map(|cell| cell.typed.as_str()).unwrap_or_default();
        let why = self.no_change(held, place);
        let name = name_of(place.0, place.1);
        let words = match why {
            Some(WAITS) => format!("{name}: {WAITS}"),
            _ => format!("{name}: {holds}"),
        };
        let words = kit::paragraph(self.part("chosen"), words).line_clamp(2);
        let row = div().flex().flex_none().items_center().gap_2();
        let row = row.child(div().flex_1().min_w_0().child(words));
        row.when(self.may_change(cx), |x| {
            x.child(self.press(
                "change",
                "Change this cell",
                why.is_none(),
                cx,
                Self::change_chosen,
            ))
        })
    }

    fn drawn_grid(
        &self,
        held: &Held,
        table: &Table,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.at().colors(cx);
        let grid = &self.paper().grid;
        let size = self.extent(held, cx);
        let (down, right) = grid.axes(size);
        let at = (down.within(grid.at.0), right.within(grid.at.1));
        // Before the first frame nobody knows how much room there is. The window has more.
        let most = w.viewport_size();
        let whole = |axis: Axis, room: Pixels| Axis {
            room: f64::from(room.as_f32()),
            ..axis
        };
        let rows = whole(down, most.height).visible(at.0);
        let columns = whole(right, most.width).visible(at.1);
        let off = |axis: Axis, index: usize, at: f64| px((index as f64 * axis.one - at) as f32);

        let digits = size.0.to_string().len() as u16;
        let (side, top, bar) = (kit::space(4 + 2 * digits), kit::space(7), kit::space(3));
        let head = |own: Div| {
            own.absolute()
                .overflow_hidden()
                .text_size(kit::small())
                .bg(kit::color(colors.surface_1))
        };
        let strong = |x: Div| x.font_weight(gpui::FontWeight::BOLD);
        let chosen = grid.chosen;
        let above = columns.clone().map(|column| {
            div()
                .absolute()
                .left(off(right, column, at.1))
                .w(kit::space(30))
                .px_2()
                .when(column == chosen.1, strong)
                .child(letters(column))
        });
        let beside = rows.clone().map(|row| {
            div()
                .absolute()
                .top(off(down, row, at.0))
                .h(kit::space(8))
                .w_full()
                .px_1()
                .flex()
                .items_center()
                .justify_end()
                .when(row == chosen.0, strong)
                .child((row + 1).to_string())
        });
        let lines = rows.clone().map(|row| {
            let cells = columns.clone();
            div()
                .absolute()
                .top(off(down, row, at.0))
                .left(off(right, columns.start, at.1))
                .h(kit::space(8))
                .flex()
                .children(cells.map(|column| self.drawn_cell(table, (row, column), cx)))
        });
        let id = self.part("grid");
        let named = match table.name.as_str() {
            "" => "Table".to_owned(),
            name => format!("Table {name}"),
        };
        div()
            .id(id.clone())
            .accessibility_id(id)
            .debug_selector(|| "grid".into())
            .role(Role::Grid)
            .aria_label(named)
            .aria_row_count(size.0)
            .aria_column_count(size.1)
            .track_focus(grid.focus(cx))
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .border_2()
            .border_color(gpui::transparent_black())
            .focus_visible(|x| x.border_color(kit::color(colors.focus)))
            .on_key_down(cx.listener(Self::grid_key))
            .on_scroll_wheel(cx.listener(|this, event, w, cx| this.wheel(event, w, cx)))
            .child(
                div()
                    .absolute()
                    .top(top)
                    .left(side)
                    .right(bar)
                    .bottom(bar)
                    .overflow_hidden()
                    .child(self.measured(cx))
                    .children(lines),
            )
            .child(
                head(div())
                    .top_0()
                    .left(side)
                    .right(bar)
                    .h(top)
                    .children(above),
            )
            .child(
                head(div())
                    .top(top)
                    .left_0()
                    .bottom(bar)
                    .w(side)
                    .children(beside),
            )
            .children(self.drawn_bar(true, down.handle(at.0), (side, top, bar), cx))
            .children(self.drawn_bar(false, right.handle(at.1), (side, top, bar), cx))
    }

    /// Says where the cells are, and follows a pointer that holds a bar wherever it goes.
    fn measured(&self, cx: &Context<Self>) -> AnyElement {
        let grid = &self.paper().grid;
        let (area, pulls) = (grid.area.clone(), grid.pull.is_some());
        let (first, second) = (cx.weak_entity(), cx.weak_entity());
        canvas(
            move |bounds, _, cx| {
                if area.replace(bounds) == bounds {
                    return;
                }
                // The bars were drawn for another room.
                cx.defer(move |cx| {
                    let _ = first.update(cx, |this, cx| {
                        this.rest_at(cx);
                        cx.notify();
                    });
                });
            },
            move |_, (), w, _| {
                if !pulls {
                    return;
                }
                let moves = second.clone();
                w.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase.bubble() {
                        let _ = moves.update(cx, |this, cx| {
                            if event.pressed_button == Some(MouseButton::Left) {
                                this.pull_bar(event.position, cx);
                            } else {
                                this.let_bar_go(cx);
                            }
                        });
                    }
                });
                w.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.bubble() {
                        let _ = second.update(cx, |this, cx| this.let_bar_go(cx));
                    }
                });
            },
        )
        .size_full()
        .into_any_element()
    }

    fn let_bar_go(&mut self, cx: &mut Context<Self>) {
        self.paper_mut().grid.pull = None;
        cx.notify();
    }

    /// Nothing if everything fits. The keyboard goes through the cells instead.
    fn drawn_bar(
        &self,
        down: bool,
        handle: Option<(f64, f64)>,
        (side, top, bar): (Pixels, Pixels, Pixels),
        cx: &Context<Self>,
    ) -> Option<Div> {
        let (from, long) = handle?;
        let (from, long) = (px(from as f32), px(long as f32));
        let colors = self.at().colors(cx);
        let own = div()
            .absolute()
            .rounded_full()
            .bg(kit::color(colors.control));
        let track = div()
            .absolute()
            .right_0()
            .bottom_0()
            .bg(kit::color(colors.surface_2))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, w, cx| {
                    // The keyboard stays where it is.
                    w.prevent_default();
                    this.press_bar(event, down, cx);
                }),
            );
        Some(match down {
            true => track
                .top(top)
                .bottom(bar)
                .w(bar)
                .child(own.top(from).h(long).w_full()),
            false => track
                .left(side)
                .right(bar)
                .h(bar)
                .child(own.left(from).w(long).h_full()),
        })
    }

    fn drawn_cell(
        &self,
        table: &Table,
        (row, column): (usize, usize),
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.at().colors(cx);
        let paper = self.paper();
        let part = paper.part.as_ref();
        let here = part.is_none_or(|part| part.holds(&(row..row + 1), &(column..column + 1)));
        let cell = table.get(row, column).filter(|_| here);
        let cell = cell.as_deref();
        let shown = match cell {
            _ if !here => "…",
            Some(cell) => cell.shown.as_str(),
            None => "",
        };
        let note = cell.and_then(|cell| cell.note.as_deref());
        let name = name_of(row, column);
        let spoken = match note {
            _ if !here => format!("{name}: {WAITS}"),
            Some(note) => format!("{name}: {shown}. {note}"),
            None => format!("{name}: {shown}"),
        };
        let chosen = paper.grid.chosen == (row, column);
        let id = self.part(&format!("cell.{name}"));
        let marks = cell.map(|cell| cell.marks).unwrap_or_default();
        let edge = if chosen { colors.focus } else { colors.border };
        div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::GridCell)
            .aria_label(spoken)
            .aria_row_index(row + 1)
            .aria_column_index(column + 1)
            .aria_selected(chosen)
            .when(chosen, |x| x.aria_active_descendant().border_2())
            .when(!chosen, |x| x.border_1())
            .border_color(kit::color(edge))
            .flex()
            .flex_none()
            .items_center()
            .w(kit::space(30))
            .h_full()
            .px_2()
            .overflow_hidden()
            .when(!here, |x| x.text_color(kit::color(colors.text_muted)))
            .child(marked(div().truncate(), marks).child(shown.to_owned()))
            .when(note.is_some(), |x| x.child("*"))
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                if this.is_busy(cx) {
                    return;
                }
                this.choose_cell((row, column), cx);
                if event.click_count() == 2 {
                    this.change_chosen(w, cx);
                }
            }))
    }
}

impl<T: Shows> Grids for T {}

#[cfg(test)]
mod tests {
    use super::*;

    /// As many rows as a workbook can have.
    const ROWS: Axis = Axis {
        one: 32.,
        count: 1_048_576,
        room: 600.,
    };
    const COLUMNS: Axis = Axis {
        one: 120.,
        count: 16_384,
        room: 1_000.,
    };

    #[test]
    fn the_last_row_of_the_largest_sheet_is_reached_exactly() {
        let end = ROWS.end();
        assert_eq!(end, 1_048_576. * 32. - 600.);
        let seen = ROWS.visible(end);
        assert_eq!((seen.end, seen.len()), (1_048_576, 19));
        // The last one ends where the room does, to the pixel.
        assert_eq!(1_048_576. * ROWS.one - end, ROWS.room);
        assert_eq!(ROWS.showing(0., 1_048_575), end);
        assert_eq!(ROWS.showing(end, 0), 0.);
        // What is in view already stays where it is.
        assert_eq!(ROWS.showing(100., 5), 100.);
        assert_eq!(ROWS.within(end + 1.), end);
    }

    #[test]
    fn a_table_that_fits_does_not_scroll() {
        let small = Axis { count: 3, ..ROWS };
        assert_eq!((small.end(), small.visible(0.)), (0., 0..3));
        assert_eq!((small.handle(0.), small.pulled(50.)), (None, 0.));
        let empty = Axis { count: 0, ..ROWS };
        assert_eq!(empty.visible(0.), 0..0);
        assert_eq!(next("down", (0, 0), (&empty, &small), false, false), None);
        // Nobody knows the room before the first frame.
        let unknown = Axis { room: 0., ..ROWS };
        assert_eq!((unknown.handle(0.), unknown.page()), (None, 1));
    }

    #[test]
    fn the_bar_goes_from_one_end_to_the_other() {
        for axis in [ROWS, COLUMNS, Axis { count: 40, ..ROWS }] {
            let (first, long) = axis.handle(0.).unwrap();
            let (last, _) = axis.handle(axis.end()).unwrap();
            // Far less than a pixel of the bar, and of the table.
            let same = |one: f64, other: f64| (one - other).abs() < 1e-3;
            assert!(first == 0. && same(last + long, axis.room));
            assert!(axis.pulled(first) == 0. && same(axis.pulled(last), axis.end()));
            // Beyond both ends of the bar as well.
            assert_eq!((axis.pulled(-50.), axis.pulled(9e9)), (0., axis.end()));
            assert!(long >= HANDLE);
        }
    }

    #[test]
    fn every_cell_can_be_reached_with_the_keyboard() {
        let go = |key, from, far, aside| next(key, from, (&ROWS, &COLUMNS), far, aside).unwrap();
        assert_eq!(go("down", (4, 2), false, false), (5, 2));
        assert_eq!(go("left", (4, 0), false, false), (4, 0));
        assert_eq!(go("end", (4, 2), true, false), (1_048_575, 16_383));
        assert_eq!(go("right", (4, 2), true, false), (4, 16_383));
        assert_eq!(go("home", (4, 2), false, false), (4, 0));
        assert_eq!(go("pagedown", (0, 0), false, false), (17, 0));
        assert_eq!(go("pagedown", (0, 0), false, true), (0, 7));
        assert_eq!(go("pagedown", (1_048_570, 0), false, false), (1_048_575, 0));
        assert_eq!(next("a", (0, 0), (&ROWS, &COLUMNS), false, false), None);
    }

    #[test]
    fn cells_are_asked_for_with_some_around_them() {
        let part = Part {
            rows: 0..200,
            columns: 0..26,
            size: (10_000, 40),
        };
        assert!(part.holds(&(190..200), &(0..26)));
        assert!(!part.holds(&(190..201), &(0..5)));
        assert!(!part.holds(&(0..5), &(20..30)));
        assert_eq!(around(&(190..210), 100, 10_000), (90, 220));
        assert_eq!(around(&(9_990..10_000), 100, 10_000), (9_890, 110));
        assert_eq!(around(&(0..12), 20, 40), (0, 32));
    }
}
