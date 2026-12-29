//! A table that scrolls in both directions to its real end. The letters and numbers of its columns
//! and rows are always in sight, and so are those that the file wants there. Only the cells in view
//! are drawn. Of a Google Sheet only some are here, and the others are asked for once somebody rests
//! at them. Where everything is, `aulora_client_edit::grid` knows.

use std::{
    cell::{Cell, OnceCell},
    ops::Range,
    rc::Rc,
    time::Duration,
};

use aulora_api::documents::{Content, Horizontal};
use aulora_client_edit::{
    grid::{Area, Axis, LETTERS, Layout, MOST, next},
    look::{Table, letters, name_of},
};
use aulora_ui_gpui::kit;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollEvent, Size, Stateful,
    Task, Window, canvas, div, prelude::*, px,
};

use crate::{
    canvas::{legible, shade},
    cells::{Form, Forms as _},
    paper::{Held, Place, Shows, marked},
};

/// So many empty rows and columns come after the last filled cell, for something new.
const EMPTY: (usize, usize) = (20, 5);
/// So many rows and columns around those in view are asked for as well.
const AHEAD: (usize, usize) = (100, 20);
/// The most cells that are asked for at once. The server gives no more.
const CELLS: usize = 50_000;
/// Google answers only so often, so cells are asked for once nobody has scrolled for this long.
const RESTS: Duration = Duration::from_millis(150);
/// The shortest handle of a bar, in pixels.
const HANDLE: f64 = 24.;
/// From this height on, a row shows more than one line of a text.
const TALL: f64 = 44.;

pub const WAITS: &str = "These cells aren’t here yet.";
const ENDS: &str = "This row ends before that column, so there is no cell to change.";
const LOCKED: &str = "This cell can’t be changed here.";

/// Which of the cells are here, of a sheet that is this large.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// The one that has come last, and what else is still needed.
    pub areas: Vec<Area>,
    pub size: (usize, usize),
}

impl Part {
    fn holds(&self, area: &Area) -> bool {
        area.is_empty() || self.areas.iter().any(|own| own.holds(area))
    }

    /// Of what was here before, the cells that stay in sight are still needed, and those that
    /// scroll as long as no others have come for them. Says what is kept.
    pub fn keep(&mut self, old: Self, frozen: (usize, usize)) -> Vec<Area> {
        let kind = |area: &Area| match area {
            area if area.rows.end <= frozen.0 => Kind::Top,
            area if area.columns.end <= frozen.1 => Kind::Left,
            _ => Kind::Both,
        };
        let Some(new) = self.areas.first().cloned() else {
            return vec![];
        };
        for area in old.areas {
            // The part that every table begins with has all three.
            let pieces = match (kind(&new), kind(&area)) {
                (Kind::Both, _) => vec![
                    Area::new(
                        area.rows.start..area.rows.end.min(frozen.0),
                        area.columns.clone(),
                    ),
                    Area::new(
                        area.rows.clone(),
                        area.columns.start..area.columns.end.min(frozen.1),
                    ),
                ],
                (new, area) if new == area => vec![],
                _ => vec![area],
            };
            let needed = pieces.into_iter().filter(|area| !area.is_empty());
            for area in needed {
                if !self.holds(&area) {
                    self.areas.push(area);
                }
            }
        }
        self.areas[1..].to_vec()
    }
}

/// Which lines an area is of: those that stay in sight on top or at the left, or those that
/// scroll in both directions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Top,
    Left,
    Both,
}

/// Where the first of so many is, and how many: those in view and some around them.
fn around(seen: &Range<usize>, ahead: usize, count: usize) -> Range<usize> {
    let first = seen.start.saturating_sub(ahead);
    first..(seen.end + ahead).min(count).max(first)
}

/// What to ask for so that these cells are here. Lines that stay in sight are asked for as far as
/// it goes, since they are needed wherever somebody is.
fn wanted(seen: &Area, frozen: (usize, usize), size: (usize, usize)) -> Area {
    let whole = |lines: usize, seen: &Range<usize>, count: usize| {
        let most = (CELLS / lines.max(1)).max(1);
        let ahead = most.saturating_sub(seen.len()) / 2;
        around(seen, ahead, count)
    };
    if seen.rows.end <= frozen.0 {
        Area::new(
            0..seen.rows.end,
            whole(seen.rows.end, &seen.columns, size.1),
        )
    } else if seen.columns.end <= frozen.1 {
        let wide = seen.columns.end;
        Area::new(whole(wide, &seen.rows, size.0), 0..wide)
    } else {
        Area::new(
            around(&seen.rows, AHEAD.0, size.0),
            around(&seen.columns, AHEAD.1, size.1),
        )
    }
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
    pub chosen: (usize, usize),
    /// The opposite corner, if somebody has chosen more than one cell.
    far: Option<(usize, usize)>,
    /// The cell where the pointer went down, until it is let go.
    drags: Option<(usize, usize)>,
    pub layout: Layout,
    pub form: Form,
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
        (self.far, self.drags, self.form.joins) = (None, None, None);
        (self.pull, self.asks) = (None, None);
        self.layout = Layout::default();
    }

    /// The table is laid out like this now. `part` is what of it is said, if that isn't all.
    pub fn lay_out(&mut self, new: Layout, part: Option<&Area>) {
        // The question was about what the cells held before.
        self.form.joins = None;
        let new = match part {
            Some(part) => new.over(&self.layout, part),
            None => new,
        };
        if new == self.layout {
            return;
        }
        let old = self.axes(MOST, Size::default());
        self.layout = new;
        let now = self.axes(MOST, Size::default());
        self.at = (old.0.kept(self.at.0, &now.0), old.1.kept(self.at.1, &now.1));
    }

    /// All that is chosen.
    pub fn area(&self) -> Area {
        match self.far {
            Some(far) => self.layout.between(self.chosen, far),
            None => self.layout.around(self.chosen),
        }
    }

    pub fn focus(&self, cx: &App) -> &FocusHandle {
        self.focus.get_or_init(|| cx.focus_handle().tab_stop(true))
    }

    /// Rows and columns with the room that they have, or this one before anything was drawn.
    fn axes(&self, size: (usize, usize), first: Size<Pixels>) -> (Axis, Axis) {
        let known = self.area.get().size;
        let room = if known == Size::default() {
            first
        } else {
            known
        };
        let scale = f64::from(kit::space(100).as_f32()) / 400.;
        let Layout {
            rows,
            columns,
            frozen,
            ..
        } = &self.layout;
        let room = (
            f64::from(room.height.as_f32()),
            f64::from(room.width.as_f32()),
        );
        (
            Axis::new(rows, size.0, frozen.0, scale, room.0),
            Axis::new(columns, size.1, frozen.1, scale, room.1),
        )
    }
}

/// One of up to four parts of the table: whether its rows scroll, and its columns.
pub struct Pane {
    scrolls: (bool, bool),
    seen: Area,
}

/// What is in view, the cells that scroll in both directions first.
fn panes((down, right): (&Axis, &Axis), at: (f64, f64)) -> Vec<Pane> {
    let (rows, columns) = (down.visible(at.0), right.visible(at.1));
    let (top, left) = (0..down.frozen, 0..right.frozen);
    let pane = |scrolls, rows: &Range<usize>, columns: &Range<usize>| Pane {
        scrolls,
        seen: Area::new(rows.clone(), columns.clone()),
    };
    let all = [
        pane((true, true), &rows, &columns),
        pane((false, true), &top, &columns),
        pane((true, false), &rows, &left),
        pane((false, false), &top, &left),
    ];
    all.into_iter()
        .filter(|pane| !pane.seen.is_empty())
        .collect()
}

/// How a cell is drawn: how large, and how far it goes if others are shown with it.
pub struct Shape {
    wide: f64,
    high: f64,
    end: Option<(usize, usize)>,
    /// It is one of those that are chosen.
    chosen: bool,
}

/// A view that shows a table.
pub trait Grids: Shows {
    /// How many rows and columns can be scrolled to.
    fn extent(&self, held: &Held, cx: &App) -> (usize, usize) {
        let paper = self.paper();
        if let Some(part) = paper.part() {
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
        Some(paper.grid.axes(self.extent(held, cx), Size::default()))
    }

    /// Where the last row and the last column meet that hold something. Nothing for a table of which
    /// only a part is here, since nobody knows it then.
    fn last_filled(&self) -> Option<(usize, usize)> {
        let paper = self.paper();
        let held = paper.held.as_ref().filter(|_| paper.part().is_none())?;
        let table = held.tables.get(paper.table)?;
        Some((table.rows.checked_sub(1)?, table.columns.checked_sub(1)?))
    }

    /// Why this cell can't be changed.
    fn no_change(&self, held: &Held, (row, column): (usize, usize)) -> Option<&'static str> {
        let paper = self.paper();
        let here = paper.part();
        // What it holds isn't known, and somebody would type over it.
        if here.is_some_and(|part| !part.holds(&Area::cell((row, column)))) {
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
        // Of cells that are shown as one, the first holds what they show.
        let to = grid.layout.around(to).first();
        (grid.chosen, grid.far, grid.form.joins) = (to, None, None);
        grid.at = (
            down.showing(grid.at.0, to.0),
            right.showing(grid.at.1, to.1),
        );
        self.rest_at(cx);
        cx.notify();
    }

    /// Chooses everything from the chosen cell to this one, and brings this one into view.
    fn reach(&mut self, to: (usize, usize), cx: &mut Context<Self>) {
        let Some((down, right)) = self.axes(cx) else {
            return;
        };
        let grid = &mut self.paper_mut().grid;
        (grid.far, grid.form.joins) = (Some(to), None);
        grid.at = (
            down.showing(grid.at.0, to.0),
            right.showing(grid.at.1, to.1),
        );
        self.rest_at(cx);
        cx.notify();
    }

    /// The cell there, or the nearest one.
    fn under(&self, at: Point<Pixels>, cx: &App) -> Option<(usize, usize)> {
        let (down, right) = self.axes(cx)?;
        let grid = &self.paper().grid;
        let from = at - grid.area.get().origin;
        Some((
            down.under(f64::from(from.y.as_f32()), down.within(grid.at.0)),
            right.under(f64::from(from.x.as_f32()), right.within(grid.at.1)),
        ))
    }

    /// The pointer has gone on with its button down.
    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(from), Some(to)) = (self.paper().grid.drags, self.under(at, cx)) else {
            return;
        };
        let far = self.paper().grid.far;
        // A hand that shakes a little inside of one cell means that cell.
        if far == Some(to) || far.is_none() && from == to {
            return;
        }
        let grid = &mut self.paper_mut().grid;
        grid.chosen = grid.layout.around(from).first();
        self.reach(to, cx);
    }

    /// Whether all of these cells are here.
    fn is_here(&self, area: &Area) -> bool {
        self.paper().part().is_none_or(|part| part.holds(area))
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

    /// Cells in view that aren't here, and what to ask for so that they come.
    fn missing(&self, cx: &App) -> Option<Area> {
        let (paper, (down, right)) = (self.paper(), self.axes(cx)?);
        let at = (down.within(paper.grid.at.0), right.within(paper.grid.at.1));
        let part = paper.part()?;
        // Those that scroll come last. The shared state reads the last ones again by itself as
        // soon as somebody else changes the sheet.
        let mut all = panes((&down, &right), at).into_iter().rev();
        let missing = all.find(|pane| !part.holds(&pane.seen))?;
        let frozen = (down.frozen, right.frozen);
        Some(wanted(&missing.seen, frozen, part.size))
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
        let Some(area) = self.missing(cx) else {
            return;
        };
        let at = (area.rows.start as u32, area.columns.start as u32);
        let count = (area.rows.len() as u32, area.columns.len() as u32);
        self.read_cells(at, count, cx);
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
        self.paper_mut().grid.far = None;
        self.enter_cell(row, column, w, cx);
    }

    fn grid_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        if mods.function {
            return;
        }
        let far = mods.control || mods.platform;
        let key = stroke.key.as_str();
        if key == "escape" && self.paper().grid.far.is_some() {
            let chosen = self.paper().grid.chosen;
            self.choose_cell(chosen, cx);
            return cx.stop_propagation();
        }
        if matches!(key, "enter" | "f2") && !far && !mods.alt && !mods.shift {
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
        let grid = &self.paper().grid;
        // With Shift the first cell stays, and the other corner moves.
        let from = grid.far.filter(|_| mods.shift).unwrap_or(grid.chosen);
        let here = grid.layout.around(from);
        // Behind the last cell that holds something there are only empty ones for something new.
        let last = self.last_filled().filter(|_| far && key == "end");
        let last = last.map(|(row, column)| (down.up_to(row), right.up_to(column)));
        let to = last.or_else(|| next(key, &here, (&down, &right), far, mods.alt));
        if let Some(to) = to {
            if mods.shift {
                self.reach(to, cx);
            } else {
                self.choose_cell(to, cx);
            }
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
            "pageup" => at.0 - down.free(),
            "pagedown" => at.0 + down.free(),
            "up" => at.0 - f64::from(kit::space(8).as_f32()),
            "down" => at.0 + f64::from(kit::space(8).as_f32()),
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

    /// Where the pointer is on a bar, from its beginning beside the lines that stay in sight.
    fn on_bar(&self, at: Point<Pixels>, down: bool, axis: &Axis) -> f64 {
        let from = at - self.paper().grid.area.get().origin;
        f64::from(if down { from.y } else { from.x }.as_f32()) - axis.fixed()
    }

    fn press_bar(&mut self, event: &MouseDownEvent, down: bool, cx: &mut Context<Self>) {
        let Some((rows, columns)) = self.axes(cx) else {
            return;
        };
        let (axis, at) = match (down, self.paper().grid.at) {
            (true, at) => (rows, at.0),
            (false, at) => (columns, at.1),
        };
        let here = self.on_bar(event.position, down, &axis);
        let Some((from, long)) = axis.handle(axis.within(at), HANDLE) else {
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
        let axis = if pull.down { down } else { right };
        let place = axis.pulled(self.on_bar(to, pull.down, &axis) - pull.off, HANDLE);
        let to = match pull.down {
            true => (place, at.1),
            false => (at.0, place),
        };
        self.scroll_to(to, cx);
    }

    // What is drawn.

    /// The cell that the keyboard is at, and a way to change it for whoever uses a pointer.
    fn drawn_chosen(&self, held: &Held, table: &Table, cx: &Context<Self>) -> Div {
        let place = self.paper().grid.chosen;
        let grid = &self.paper().grid;
        let (one, all) = (grid.layout.around(place), grid.area());
        let holds = table.typed(place.0, place.1);
        let why = self.no_change(held, place);
        let name = named(place, Some(one.last()));
        let words = match why {
            _ if all != one => {
                let name = named(all.first(), Some(all.last()));
                format!("{name}: {} cells are chosen.", all.count())
            }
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
        .children(self.form_button(held, cx))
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
        let (down, right) = grid.axes(size, w.viewport_size());
        let at = (down.within(grid.at.0), right.within(grid.at.1));
        let all = panes((&down, &right), at);

        let digits = size.0.to_string().len() as u16;
        let (side, top, bar) = (kit::space(4 + 2 * digits), kit::space(7), kit::space(3));
        let long = |own: f64| px(own as f32);
        let strong = |x: Div| x.font_weight(gpui::FontWeight::BOLD);
        let area = grid.area();
        let head = || {
            div()
                .absolute()
                .overflow_hidden()
                .text_size(kit::small())
                .bg(kit::color(colors.surface_1))
        };
        // The letters over columns that scroll, and over those that stay.
        let above = [true, false].map(|scrolls| {
            let seen = match scrolls {
                true => right.visible(at.1),
                false => 0..right.frozen,
            };
            let (from, off) = if scrolls {
                (right.fixed(), at.1)
            } else {
                (0., 0.)
            };
            let own = seen
                .filter(|column| right.size(*column) > 0.)
                .map(|column| {
                    div()
                        .absolute()
                        .left(long(right.offset(column) - off - from))
                        .w(long(right.size(column)))
                        .px_2()
                        .truncate()
                        .when(area.columns.contains(&column), strong)
                        .child(letters(column))
                });
            let row = head().top_0().h(top).left(side + long(from));
            let row = match scrolls {
                true => row.right(bar),
                false => row.w(long(right.fixed())),
            };
            row.children(own)
        });
        let beside = [true, false].map(|scrolls| {
            let seen = match scrolls {
                true => down.visible(at.0),
                false => 0..down.frozen,
            };
            let (from, off) = if scrolls {
                (down.fixed(), at.0)
            } else {
                (0., 0.)
            };
            let own = seen.filter(|row| down.size(*row) > 0.).map(|row| {
                div()
                    .absolute()
                    .top(long(down.offset(row) - off - from))
                    .h(long(down.size(row)))
                    .w_full()
                    .px_1()
                    .flex()
                    .items_center()
                    .justify_end()
                    .when(area.rows.contains(&row), strong)
                    .child((row + 1).to_string())
            });
            let column = head().left_0().w(side).top(top + long(from));
            let column = match scrolls {
                true => column.bottom(bar),
                false => column.h(long(down.fixed())),
            };
            column.children(own)
        });
        let cells = all.iter().map(|pane| {
            let own = self.drawn_pane(table, pane, (&down, &right), at, &area, cx);
            let from = |scrolls: bool, axis: &Axis| if scrolls { axis.fixed() } else { 0. };
            let own = own
                .top(long(from(pane.scrolls.0, &down)))
                .left(long(from(pane.scrolls.1, &right)));
            let own = match pane.scrolls.0 {
                true => own.bottom_0(),
                false => own.h(long(down.fixed())).border_b_1(),
            };
            let own = match pane.scrolls.1 {
                true => own.right_0(),
                false => own.w(long(right.fixed())).border_r_1(),
            };
            own.border_color(kit::color(colors.control))
        });
        let id = self.part("grid");
        let name = match table.name.as_str() {
            "" => "Table".to_owned(),
            name => format!("Table {name}"),
        };
        let edges = (side + long(right.fixed()), top + long(down.fixed()), bar);
        div()
            .id(id.clone())
            .accessibility_id(id)
            .debug_selector(|| "grid".into())
            .role(Role::Grid)
            .aria_label(name)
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
            .on_scroll(cx.listener(|this, event, w, cx| this.wheel(event, w, cx)))
            .child(
                div()
                    .absolute()
                    .top(top)
                    .left(side)
                    .right(bar)
                    .bottom(bar)
                    .overflow_hidden()
                    // Mouse only: Shift and the arrow keys choose several cells too.
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::press_cells))
                    .child(self.measured(cx))
                    .children(cells),
            )
            .children(above)
            .children(beside)
            .children(self.drawn_bar(true, down.handle(at.0, HANDLE), edges, cx))
            .children(self.drawn_bar(false, right.handle(at.1, HANDLE), edges, cx))
    }

    /// Cells that scroll together. Its place in the table is for the caller to say.
    fn drawn_pane(
        &self,
        table: &Table,
        pane: &Pane,
        (down, right): (&Axis, &Axis),
        at: (f64, f64),
        area: &Area,
        cx: &Context<Self>,
    ) -> Div {
        // From the upper left corner of the pane.
        let off = |axis: &Axis, scrolls: bool, index: usize, at: f64| {
            let own = axis.offset(index);
            if scrolls {
                own - at - axis.fixed()
            } else {
                own
            }
        };
        let top = |row: usize| off(down, pane.scrolls.0, row, at.0);
        let left = |column: usize| off(right, pane.scrolls.1, column, at.1);
        let long = |own: f64| px(own as f32);
        let layout = &self.paper().grid.layout;
        let merged = layout.merged.iter().filter(|area| area.meets(&pane.seen));
        let merged: Vec<&Area> = merged.collect();
        let columns = pane.seen.columns.clone();
        let columns: Vec<usize> = columns.filter(|column| right.size(*column) > 0.).collect();
        let rows = pane.seen.rows.clone();
        let lines = rows.filter(|row| down.size(*row) > 0.).map(|row| {
            let cells = columns.iter().map(|&column| {
                let (wide, high) = (right.size(column), down.size(row));
                if merged.iter().any(|area| area.has((row, column))) {
                    let room = div().flex_none().w(long(wide));
                    return room.into_any_element();
                }
                let shape = Shape {
                    wide,
                    high,
                    end: None,
                    chosen: area.has((row, column)),
                };
                let cell = self.drawn_cell(table, (row, column), &shape, cx);
                cell.into_any_element()
            });
            div()
                .absolute()
                .top(long(top(row)))
                .left(long(left(pane.seen.columns.start)))
                .h(long(down.size(row)))
                .flex()
                .children(cells)
        });
        let ones = merged.iter().map(|one| {
            let (first, end) = (one.first(), (one.rows.end, one.columns.end));
            let shape = Shape {
                wide: left(end.1) - left(first.1),
                high: top(end.0) - top(first.0),
                end: Some(one.last()),
                chosen: area.has(first),
            };
            // It can reach over into another pane. Only one of them says what it is.
            let owns = pane.scrolls == (first.0 >= down.frozen, first.1 >= right.frozen);
            let place = div()
                .absolute()
                .top(long(top(first.0)))
                .left(long(left(first.1)))
                .h(long(shape.high))
                .flex();
            match owns {
                true => place.child(self.drawn_cell(table, first, &shape, cx)),
                false => {
                    let border = kit::color(self.at().colors(cx).border);
                    place.w(long(shape.wide)).border_1().border_color(border)
                }
            }
        });
        // Around all that are chosen, as far as it is in view.
        let around = (*area != layout.around(area.first())).then(|| {
            let seen = &pane.seen;
            let rows = area.rows.start.max(seen.rows.start.saturating_sub(1))
                ..area.rows.end.min(seen.rows.end + 1);
            let columns = area.columns.start.max(seen.columns.start.saturating_sub(1))
                ..area.columns.end.min(seen.columns.end + 1);
            let focus = kit::color(self.at().colors(cx).focus);
            div()
                .absolute()
                .top(long(top(rows.start)))
                .left(long(left(columns.start)))
                .h(long((top(rows.end) - top(rows.start)).max(0.)))
                .w(long((left(columns.end) - left(columns.start)).max(0.)))
                .border_1()
                .border_color(focus)
                .bg(focus.alpha(0.12))
        });
        div()
            .absolute()
            .overflow_hidden()
            .children(lines)
            .children(ones)
            .children(around)
    }

    /// Somebody may want to go on from here to choose more.
    fn press_cells(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // A line that somebody types would be about another cell.
        if event.modifiers.shift || self.paper().typed(cx).is_some() {
            return;
        }
        let at = self.under(event.position, cx);
        self.paper_mut().grid.drags = at;
        cx.notify();
    }

    /// Says where the cells are, and follows a pointer that holds a bar or chooses cells wherever
    /// it goes.
    fn measured(&self, cx: &Context<Self>) -> AnyElement {
        let grid = &self.paper().grid;
        let (area, pulls) = (
            grid.area.clone(),
            grid.pull.is_some() || grid.drags.is_some(),
        );
        let (first, second) = (cx.weak_entity(), cx.weak_entity());
        canvas(
            move |bounds, _, cx| {
                #[cfg(feature = "fixtures")]
                crate::fixtures::drawn(bounds);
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
                                this.drag_to(event.position, cx);
                            } else {
                                this.let_go_of_it(cx);
                            }
                        });
                    }
                });
                w.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.bubble() {
                        let _ = second.update(cx, |this, cx| this.let_go_of_it(cx));
                    }
                });
            },
        )
        .size_full()
        .into_any_element()
    }

    fn let_go_of_it(&mut self, cx: &mut Context<Self>) {
        let grid = &mut self.paper_mut().grid;
        (grid.pull, grid.drags) = (None, None);
        cx.notify();
    }

    /// Nothing if everything fits. The keyboard goes through the cells instead.
    fn drawn_bar(
        &self,
        down: bool,
        handle: Option<(f64, f64)>,
        // Where the cells begin that scroll, and how thick a bar is.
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
            // Mouse only: the arrow keys go through the cells, and what is seen follows.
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
        shape: &Shape,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.at().colors(cx);
        let paper = self.paper();
        let part = paper.part();
        let here = part.is_none_or(|part| part.holds(&Area::cell((row, column))));
        let cell = table.get(row, column).filter(|_| here);
        let cell = cell.as_deref();
        let shown = match cell {
            _ if !here => "…",
            Some(cell) => cell.shown.as_str(),
            None => "",
        };
        let note = cell.and_then(|cell| cell.note.as_deref());
        let name = name_of(row, column);
        let whole = named((row, column), shape.end);
        let spoken = match note {
            _ if !here => format!("{whole}: {WAITS}"),
            Some(note) => format!("{whole}: {shown}. {note}"),
            None => format!("{whole}: {shown}"),
        };
        let chosen = paper.grid.chosen == (row, column);
        let id = self.part(&format!("cell.{name}"));
        let marks = cell.map(|cell| cell.marks).unwrap_or_default();
        let format = cell.and_then(|cell| cell.format.as_deref());
        let fill = format.and_then(|format| shade(format.fill.as_deref()?));
        let ink = format.and_then(|format| shade(format.color.as_deref()?));
        // Letters can be read on whatever is behind them, also in the dark.
        let ink = (fill.is_some() || ink.is_some()).then(|| {
            let page = kit::color(colors.chat).into();
            legible(ink, Some(fill.unwrap_or(page)))
        });
        let size = format.and_then(|format| format.size).unwrap_or(LETTERS);
        let size = (size / LETTERS).clamp(0.5, 8.);
        let edge = if chosen { colors.focus } else { colors.border };
        let place = Place::Cell {
            table: paper.table,
            row,
            column,
        };
        let found = paper.is_found(place);
        let scale = f64::from(kit::space(100).as_f32()) / 400.;
        let tall = shape.high >= TALL * scale * size.max(1.);
        div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::GridCell)
            .aria_label(spoken)
            .aria_row_index(row + 1)
            .aria_column_index(column + 1)
            .aria_selected(shape.chosen)
            .when(chosen, |x| x.aria_active_descendant().border_2())
            .when(!chosen, |x| x.border_1())
            .border_color(kit::color(edge))
            .flex()
            .flex_none()
            .items_center()
            .w(px(shape.wide as f32))
            .h_full()
            .px_2()
            .overflow_hidden()
            .when_some(fill, |x, fill| x.bg(fill))
            .when_some(ink, |x, ink| x.text_color(ink))
            .when(size != 1., |x| x.text_size(kit::usual() * size as f32))
            .when_some(found, |x, now| {
                let behind = if now {
                    colors.selection
                } else {
                    colors.highlight
                };
                x.bg(kit::color(behind)).text_color(kit::color(colors.ink))
            })
            .when(!here, |x| x.text_color(kit::color(colors.text_muted)))
            .child(
                marked(div().flex_1().min_w_0(), marks)
                    .when(!tall, |x| x.truncate())
                    .map(|x| match cell.and_then(|cell| cell.side) {
                        Some(Horizontal::Right) => x.text_right(),
                        Some(Horizontal::Center) => x.text_center(),
                        _ => x,
                    })
                    .child(shown.to_owned()),
            )
            .when(note.is_some(), |x| x.child("*"))
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                if this.is_busy(cx) {
                    return;
                }
                if event.modifiers().shift {
                    return this.reach((row, column), cx);
                }
                this.choose_cell((row, column), cx);
                if event.click_count() == 2 {
                    this.change_chosen(w, cx);
                }
            }))
    }
}

impl<T: Shows> Grids for T {}

/// `B2`, or `B2 to C5` for cells that are shown as one.
fn named(first: (usize, usize), last: Option<(usize, usize)>) -> String {
    let name = name_of(first.0, first.1);
    match last.filter(|last| *last != first) {
        Some(last) => format!("{name} to {}", name_of(last.0, last.1)),
        None => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_asked_for_with_some_around_them() {
        let size = (100_000, 40);
        let seen = Area::new(190..210, 0..12);
        assert_eq!(wanted(&seen, (0, 0), size), Area::new(90..310, 0..32));
        let last = Area::new(99_990..100_000, 30..40);
        assert_eq!(
            wanted(&last, (1, 1), size),
            Area::new(99_890..100_000, 10..40)
        );
        // Lines that stay in sight come as far as one answer goes.
        let top = Area::new(0..2, 8..20);
        assert_eq!(wanted(&top, (2, 1), size), Area::new(0..2, 0..40));
        let left = wanted(&Area::new(60_000..60_020, 0..1), (2, 1), size);
        assert_eq!(left, Area::new(35_010..85_010, 0..1));
    }

    #[test]
    fn what_stays_in_sight_is_kept_while_the_rest_goes() {
        let part = |areas: Vec<Area>| Part {
            areas,
            size: (10_000, 100),
        };
        let first = Area::new(0..200, 0..26);
        let mut new = part(vec![Area::new(5_000..5_200, 0..32)]);
        let kept = new.keep(part(vec![first.clone()]), (1, 2));
        assert_eq!(kept, [Area::new(0..1, 0..26), Area::new(0..200, 0..2)]);
        assert!(new.holds(&Area::cell((0, 25))) && new.holds(&Area::cell((5_100, 9))));
        // The columns of these rows are here, but not those of the rest.
        assert!(!new.holds(&Area::cell((0, 26))) && !new.holds(&Area::cell((300, 0))));
        assert!(!new.holds(&Area::cell((100, 9))));
        // Lines that stay come beside those that scroll, and not in their place.
        let mut top = part(vec![Area::new(0..1, 0..100)]);
        let kept = top.keep(new, (1, 2));
        assert_eq!(
            kept,
            [Area::new(5_000..5_200, 0..32), Area::new(0..200, 0..2)]
        );
        // Without such lines nothing of the old part is needed.
        let mut new = part(vec![Area::new(5_000..5_200, 0..32)]);
        assert!(new.keep(part(vec![first]), (0, 0)).is_empty());
    }
}
