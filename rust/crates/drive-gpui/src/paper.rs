//! What a document holds, on screen: its lines or its tables, and changing one of them. An open
//! file and an open Google document share it.

use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash as _, Hasher as _},
    ops::Range,
};

use aulora_api::documents::{Content, Edits, Image, TextFormat};
use aulora_client_edit::{
    canvas::Look as Way,
    format::{self, Marks, Toggle},
    grid::Layout,
    look::{
        Line, Look, Spot, Table, cell_change, line_change, lines, name_of, tables, with_breaks_of,
        with_plain_breaks,
    },
    region::Region,
    structure::{Offer, add_sheet, at_cell, at_line, at_sheet, at_slide, rename_sheet},
};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind, Walk},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable as _, FontStyle, FontWeight,
    HighlightStyle, Hsla, KeyDownEvent, Modifiers, Role, ScrollHandle, SharedString, Stateful,
    StrikethroughStyle, StyledText, Subscription, UnderlineStyle, UniformListScrollHandle, Window,
    div, prelude::*, px,
};

use crate::{
    album::Album,
    canvas::{Slides as _, Stage, legible, shade, swatch},
    cells::{Forms as _, Group},
    grid::{Grid, Grids as _, Part},
};

const FINISH: &str = "Finish the line that you are changing first.";

/// The content as a view draws it. It stays until the next version is here as a whole.
pub struct Held {
    /// Which version it is.
    pub version: String,
    /// The tab of a Google document that it is.
    pub tab: Option<String>,
    pub lines: Vec<Line>,
    pub tables: Vec<Table>,
    pub content: Content,
}

impl Held {
    /// Numbers are shown as people write them where the device is.
    pub fn new(version: String, content: &Content, region: Region) -> Self {
        Self {
            version,
            tab: None,
            lines: lines(content),
            tables: tables(content, region),
            content: content.clone(),
        }
    }
}

/// A line or a cell that someone changes.
pub enum Editing {
    Line(Spot, Field),
    /// Of the table that is shown.
    Cell(usize, usize, Field),
    /// The name of a new sheet, or another one for the sheet that is shown.
    Sheet(bool, Field),
}

impl Editing {
    fn field(&self) -> &Field {
        match self {
            Self::Line(_, field) | Self::Cell(_, _, field) | Self::Sheet(_, field) => field,
        }
    }
}

/// What a text has become that somebody typed into a cell, until they type into another.
struct Became {
    /// The row and the column.
    place: (usize, usize),
    /// Said to the person.
    words: String,
    /// What the field shows for it now.
    now: String,
    /// The same as a text, as somebody would type it.
    text: String,
    /// The steps that bring the text back.
    back: Edits,
}

/// Somewhere in a document, for whoever looks for something in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// Of the table with this number in [`Held::tables`]. All count from zero.
    Cell {
        table: usize,
        row: usize,
        column: usize,
    },
    /// The number of the line in [`Held::lines`].
    Line(usize),
}

/// What a view has of a document.
pub struct Paper {
    pub held: Option<Held>,
    editing: Option<Editing>,
    /// What stood in the line or the cell before, as its field shows it.
    before: String,
    /// The slide whose options are open, counted from zero.
    slide: Option<usize>,
    /// The slide that is shown, and the shape that somebody has chosen there.
    pub stage: Stage,
    /// The table that is shown.
    pub table: usize,
    /// The names of all sheets, which are one stop for Tab.
    sheets: Walk,
    /// Nothing for a table that is here as a whole.
    part: Option<Part>,
    pub grid: Grid,
    /// The part of a large sheet that was held until now. Some of it can be needed on.
    past: Option<(Held, Part)>,
    /// What somebody has looked for, and the one that they are at.
    found: HashSet<Place>,
    now: Option<Place>,
    /// What is saved reads differently than what is held.
    is_old: bool,
    /// Somebody changes how the line looks that they are at, so it stays open.
    stays: bool,
    /// The letters of the open line that are selected, counted from zero.
    letters: Option<Range<usize>>,
    /// Follows what is selected there.
    hears: Option<Subscription>,
    /// The address that somebody types for the selected letters.
    linking: Option<Field>,
    became: Option<Became>,
    /// Which of the ways are open in which a line can look.
    pub group: Option<Group>,
    scroll: ScrollHandle,
    /// Of the lines of a text.
    rows: UniformListScrollHandle,
}

impl Paper {
    pub fn new() -> Self {
        Self {
            held: None,
            editing: None,
            before: String::new(),
            slide: None,
            stage: Stage::default(),
            table: 0,
            sheets: Walk::default(),
            part: None,
            grid: Grid::default(),
            past: None,
            found: HashSet::new(),
            now: None,
            is_old: false,
            stays: false,
            letters: None,
            hears: None,
            linking: None,
            became: None,
            group: None,
            scroll: ScrollHandle::new(),
            rows: UniformListScrollHandle::new(),
        }
    }

    pub fn clear(&mut self) {
        (self.held, self.editing, self.is_old) = (None, None, false);
        (self.stays, self.past, self.linking) = (false, None, None);
        self.became = None;
        self.stage.drop_it();
        self.mark_found(vec![], None);
    }

    /// Shows where something was found, and which of all that is `now`. The marks go with the
    /// next version, since everything can be elsewhere there.
    pub fn mark_found(&mut self, all: Vec<Place>, now: Option<usize>) {
        self.now = now.and_then(|now| all.get(now).copied());
        self.found = all.into_iter().collect();
    }

    /// Whether something was found there, and then whether it is the one that they are at.
    pub fn is_found(&self, place: Place) -> Option<bool> {
        let found = self.found.contains(&place);
        found.then(|| self.now == Some(place))
    }

    /// Which cells of a large sheet are here. Nothing if all are.
    pub fn part(&self) -> Option<&Part> {
        self.part.as_ref()
    }

    /// Another of the tables, from its beginning.
    fn show_table(&mut self, table: usize) {
        (self.table, self.editing, self.became) = (table, None, None);
        self.grid.begin();
        self.lay_out();
    }

    fn lay_out(&mut self) {
        let Some(held) = &self.held else { return };
        let Some(table) = held.tables.get(self.table) else {
            return;
        };
        let new = Layout::named(&held.content, &table.name);
        let area = self.part.as_ref().and_then(|part| part.areas.first());
        self.grid.lay_out(new, area);
    }

    /// Somebody goes on from a line that they haven’t changed.
    pub fn close_line(&mut self) {
        self.editing = None;
    }

    /// What is old goes, unless somebody is still at a line of it.
    pub fn catch_up(&mut self) {
        if self.is_old && self.editing.is_none() {
            self.clear();
        }
    }

    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// The document reads differently now. What is held goes, but not under somebody who types
    /// into a line of it.
    pub fn grows_old(&mut self, cx: &App) {
        if self.is_changing(cx) {
            self.is_old = true;
        } else {
            let held = self.held.take();
            self.past = held.zip(self.part.take());
        }
    }

    /// Takes a new version. What somebody types into a line belongs to the old one, so ask
    /// [`is_changing`](Self::is_changing) first.
    pub fn take(&mut self, held: Held) {
        self.take_part(held, None);
    }

    /// The same for a large sheet of which only this part has come.
    pub fn take_part(&mut self, mut held: Held, mut part: Option<Part>) {
        let past = self.past.take();
        let same = |old: &Held| old.version == held.version && old.tab == held.tab;
        let past = past.filter(|(old, _)| same(old));
        if let (Some((old, had)), Some(part), Some(table)) =
            (past, &mut part, held.tables.first_mut())
        {
            let frozen = Layout::named(&held.content, &table.name).frozen;
            for area in part.keep(had, frozen) {
                if let Some(old) = old.tables.first() {
                    table.keep(old, &area, &part.areas[0]);
                }
            }
        }
        self.part = part;
        self.mark_found(vec![], None);
        self.table = self.table.min(held.tables.len().saturating_sub(1));
        // The same line is still open if it reads the same there.
        let table = held.tables.get(self.table);
        let same = |editing: &Editing| match editing {
            Editing::Line(spot, _) => {
                let mut lines = held.lines.iter();
                lines.any(|line| {
                    line.spot == Some(*spot) && with_plain_breaks(&line.text) == self.before
                })
            }
            Editing::Cell(row, column, _) => table
                .is_some_and(|table| with_plain_breaks(&table.typed(*row, *column)) == self.before),
            Editing::Sheet(..) => false,
        };
        let is_there = |own: &Became| {
            table.is_some_and(|table| table.typed(own.place.0, own.place.1) == own.now)
        };
        self.became = self.became.take().filter(is_there);
        let stays = std::mem::take(&mut self.stays);
        self.editing = self.editing.take().filter(|own| stays && same(own));
        if self.editing.is_none() {
            self.linking = None;
        }
        self.stage.take(&held.content);
        (self.held, self.is_old, self.slide) = (Some(held), false, None);
        self.lay_out();
    }

    /// The pictures of the slide on screen, and what is behind it. Nothing if this isn't a
    /// presentation.
    pub fn images(&self) -> Option<Vec<Image>> {
        let content = &self.held.as_ref()?.content;
        if !matches!(content, Content::Deck(_)) {
            return None;
        }
        let slide = aulora_client_edit::canvas::slide(content, self.stage.slide);
        let behind = slide.and_then(|slide| slide.background.as_ref()?.image.as_ref());
        let shapes = slide.map(|slide| &slide.shapes).into_iter().flatten();
        let own = shapes.filter_map(|shape| shape.image.as_ref());
        Some(own.chain(behind).cloned().collect())
    }

    pub fn rows(&self) -> &UniformListScrollHandle {
        &self.rows
    }

    /// Goes on by a page with Page Up and Page Down, and with the arrow keys by some lines.
    fn turn(&self, key: &str) -> bool {
        let held = self.held.as_ref();
        let in_rows = held.is_some_and(|held| matches!(held.content, Content::Text(_)));
        let scroll = if in_rows {
            self.rows.0.borrow().base_handle.clone()
        } else {
            self.scroll.clone()
        };
        let (page, end) = (scroll.bounds().size.height, scroll.max_offset().y);
        let mut offset = scroll.offset();
        offset.y = match key {
            "pageup" => offset.y + page,
            "pagedown" => offset.y - page,
            "up" => offset.y + kit::space(10),
            "down" => offset.y - kit::space(10),
            "home" => px(0.),
            "end" => -end,
            _ => return false,
        }
        .clamp(-end, px(0.));
        scroll.set_offset(offset);
        true
    }

    pub fn is_changing(&self, cx: &App) -> bool {
        let types = self.editing.is_some() && !(self.stays && self.typed(cx).is_none());
        types || self.stage.is_held()
    }

    fn is_table(&self) -> bool {
        let held = self.held.as_ref();
        held.is_some_and(|held| matches!(held.content, Content::Grid(_) | Content::Workbook(_)))
    }

    fn shown(&self) -> Option<&Table> {
        self.held.as_ref()?.tables.get(self.table)
    }

    /// What somebody has typed into a line or a cell and not finished. Nothing else has it.
    pub fn typed(&self, cx: &App) -> Option<String> {
        let value = self.editing.as_ref()?.field().value(cx);
        (*value != *self.before).then(|| value.to_string())
    }

    /// The letters that somebody has selected in the line that they are at. What they have typed
    /// isn't in the file yet, so nothing is said of that.
    fn selected(&self, cx: &App) -> Option<Range<usize>> {
        let Some(Editing::Line(_, field)) = &self.editing else {
            return None;
        };
        let part = field.selection(cx).filter(|part| !part.is_empty())?;
        let count = |bytes: &str| bytes.chars().count();
        let (front, chosen) = (self.before.get(..part.start)?, self.before.get(part)?);
        let from = count(front);
        self.typed(cx).is_none().then(|| from..from + count(chosen))
    }

    /// Another number for other words, and 0 if nothing would be lost.
    pub fn revision(&self, cx: &App) -> u64 {
        self.typed(cx)
            .map_or(u64::from(self.stage.is_held()), |typed| {
                let mut hasher = DefaultHasher::new();
                typed.hash(&mut hasher);
                hasher.finish().max(1)
            })
    }
}

/// A screen that can hold something which is nowhere else, such as a line that somebody types.
pub trait Works {
    /// As [`Screen::revision`](aulora_ui_gpui::features::Screen::revision): 0 if there is nothing.
    fn revision(&self, cx: &App) -> u64;
    /// As [`Screen::find`](aulora_ui_gpui::features::Screen::find): false if it has no Find.
    fn find(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> bool
    where
        Self: Sized + 'static,
    {
        false
    }
}

pub fn marked<T: Styled>(text: T, marks: Marks) -> T {
    let text = if marks.bold {
        text.font_weight(gpui::FontWeight::BOLD)
    } else {
        text
    };
    let text = if marks.italic { text.italic() } else { text };
    let text = if marks.underline {
        text.underline()
    } else {
        text
    };
    if marks.strike {
        text.line_through()
    } else {
        text
    }
}

/// How a part of a line looks that says something of itself. All letters of a line have one size
/// here.
fn highlight(format: &TextFormat, behind: Hsla) -> HighlightStyle {
    let weight = |is| match is {
        true => FontWeight::BOLD,
        false => FontWeight::NORMAL,
    };
    let slant = |is| match is {
        true => FontStyle::Italic,
        false => FontStyle::Normal,
    };
    let color = format.color.as_deref().and_then(shade);
    HighlightStyle {
        color: color.map(|color| legible(Some(color), Some(behind))),
        font_weight: format.bold.map(weight),
        font_style: format.italic.map(slant),
        underline: (format.underline == Some(true)).then(|| UnderlineStyle {
            thickness: px(1.),
            ..UnderlineStyle::default()
        }),
        strikethrough: (format.strike == Some(true)).then(|| StrikethroughStyle {
            thickness: px(1.),
            ..StrikethroughStyle::default()
        }),
        ..HighlightStyle::default()
    }
}

/// A view that shows a [`Paper`].
pub trait Shows: Sized + 'static {
    fn at(&self) -> &Host;
    /// The ID of a control.
    fn part(&self, name: &str) -> SharedString;
    fn paper(&self) -> &Paper;
    fn paper_mut(&mut self) -> &mut Paper;
    /// What the document is called.
    fn title(&self, cx: &App) -> String;
    fn may_change(&self, cx: &App) -> bool;
    /// Whether what is on screen is the newest version, with everything saved, so that rows,
    /// slides and the like can be added and moved.
    fn may_restructure(&self, cx: &App) -> bool;
    /// Hands a change to the shared state, which keeps it from then on.
    fn send(&mut self, edits: Edits, cx: &mut Context<Self>) -> Result<(), String>;
    fn complain(&mut self, why: String);
    /// Takes a newer version if there is one.
    fn caught_up(&mut self, cx: &mut Context<Self>);
    /// Asks for other cells of a large sheet that isn't here as a whole: the first row and column,
    /// and how many of both.
    fn read_cells(&mut self, _at: (u32, u32), _count: (u32, u32), _cx: &mut Context<Self>) {}
    /// The pictures of a presentation, where they can be loaded.
    fn album(&self) -> Option<&Entity<Album>> {
        None
    }
    /// What has the keyboard while nothing in the document has it.
    fn rest(&self) -> FocusHandle;

    fn press(
        &self,
        name: &str,
        words: impl Into<SharedString>,
        enabled: bool,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let colors = self.at().colors(cx);
        kit::button(colors, self.part(name), words, Kind::Other, enabled).when(enabled, |x| {
            x.on_click(cx.listener(move |this, _, w, cx| act(this, w, cx)))
        })
    }

    fn enter_line(&mut self, spot: Spot, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let field = Field::text(self.part("line"), "Text of this line", 6, cx);
        self.enter(Editing::Line(spot, field), text.to_owned(), w, cx);
    }

    fn enter_cell(&mut self, row: usize, column: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.paper().shown() else {
            return;
        };
        let typed = table.typed(row, column);
        let label = format!("Content of {}", name_of(row, column));
        // A cell can have several lines, in a workbook and in a CSV file.
        let field = Field::text(self.part("cell"), label, 6, cx);
        self.enter(Editing::Cell(row, column, field), typed, w, cx);
    }

    fn enter(&mut self, editing: Editing, text: String, w: &mut Window, cx: &mut Context<Self>) {
        let field = editing.field();
        let text = with_plain_breaks(&text);
        field.set_value(text.clone(), cx);
        w.focus(&field.focus_handle(cx), cx);
        // A field tells of every letter, and only a selection changes what is around it.
        let hears = field.observe(cx, |this, cx| {
            let now = this.paper().selected(cx);
            if this.paper().letters != now {
                this.paper_mut().letters = now;
                cx.notify();
            }
        });
        let paper = self.paper_mut();
        (paper.editing, paper.before) = (Some(editing), text);
        (paper.letters, paper.hears, paper.linking) = (None, Some(hears), None);
        paper.became = None;
        cx.notify();
    }

    /// Takes over what is in the field, and shows it at once. The server's own view of it comes
    /// with the next version.
    fn finish(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let paper = self.paper_mut();
        let (Some(editing), Some(held)) = (paper.editing.take(), &paper.held) else {
            return;
        };
        let value = editing.field().value(cx).to_string();
        if let Editing::Sheet(new, _) = &editing {
            let shown = held.tables.get(paper.table);
            let name = shown.map(|table| table.name.as_str()).unwrap_or_default();
            let edits = if *new {
                add_sheet(&held.content, name, &value).map(Some)
            } else {
                rename_sheet(&held.content, name, &value)
            };
            let sent = match edits {
                Ok(Some(edits)) => self.send(edits, cx),
                Ok(None) => Ok(()),
                Err(why) => Err(why.to_owned()),
            };
            if let Err(why) = sent {
                self.paper_mut().editing = Some(editing);
                self.complain(why);
                cx.notify();
                return;
            }
            self.put_down(w, cx);
            return;
        }
        let old = match &editing {
            Editing::Sheet(..) => None,
            Editing::Line(spot, _) => {
                let line = held.lines.iter().find(|line| line.spot == Some(*spot));
                line.map(|line| line.text.clone())
            }
            Editing::Cell(row, column, _) => {
                let table = held.tables.get(paper.table);
                table.map(|table| table.typed(*row, *column))
            }
        };
        let value = match old {
            Some(old) => with_breaks_of(&old, &value),
            None => value,
        };
        let edits = match &editing {
            Editing::Sheet(..) => None,
            Editing::Line(spot, _) => {
                let line = held.lines.iter().find(|line| line.spot == Some(*spot));
                line.and_then(|line| line_change(*spot, &line.text, &value))
            }
            Editing::Cell(row, column, _) => {
                let table = held.tables.get(paper.table);
                table.and_then(|it| cell_change(&held.content, it, (*row, *column), &value))
            }
        };
        if let Some(edits) = edits {
            if let Err(why) = self.send(edits, cx) {
                // What was typed stays in the field.
                self.paper_mut().editing = Some(editing);
                self.complain(why);
                cx.notify();
                return;
            }
            self.paper_mut().put(&editing, value);
        }
        self.put_down(w, cx);
    }

    /// Takes back that a text was read as a number or a day.
    fn keep_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(own) = self.paper_mut().became.take() else {
            return;
        };
        if let Err(why) = self.send(own.back.clone(), cx) {
            self.paper_mut().became = Some(own);
            self.complain(why);
        } else {
            let paper = self.paper_mut();
            let at = paper.table;
            let table = paper.held.as_mut().and_then(|held| held.tables.get_mut(at));
            if let Some(table) = table {
                table.type_in(own.place, &own.text, true);
            }
        }
        cx.notify();
    }

    fn drawn_became(&self, cx: &Context<Self>) -> Option<Div> {
        let own = self.paper().became.as_ref()?;
        let colors = self.at().colors(cx);
        let words = kit::status(colors, self.part("became"), own.words.clone(), false);
        let button = self.press("became.text", "Keep it as text", true, cx, Self::keep_text);
        let row = div().flex().flex_none().items_center().gap_2();
        Some(
            row.child(div().flex_1().min_w_0().child(words))
                .child(button),
        )
    }

    /// Nobody types into a line any more, so a newer version can be shown.
    fn put_down(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // Whoever has changed a cell goes on to the next one from there.
        let paper = self.paper();
        let rest = match paper.is_table() {
            true => paper.grid.focus(cx).clone(),
            false => self.rest(),
        };
        w.focus(&rest, cx);
        let paper = self.paper_mut();
        if paper.is_old {
            paper.clear();
        }
        self.caught_up(cx);
        self.rest_at(cx);
        cx.notify();
    }

    /// Whether somebody types into a line, and is told to finish it before the rest changes.
    fn is_busy(&mut self, cx: &mut Context<Self>) -> bool {
        let typed = self.paper().typed(cx).is_some();
        if typed {
            self.complain(FINISH.into());
            cx.notify();
        }
        typed
    }

    /// Nothing of what is in the field is taken over.
    fn leave(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.paper_mut().editing = None;
        self.put_down(w, cx);
    }

    /// Adds, moves or deletes something. It shows once it is saved.
    fn restructure(&mut self, edits: Edits, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        match self.send(edits, cx) {
            Ok(()) => {
                let paper = self.paper_mut();
                (paper.editing, paper.slide) = (None, None);
                self.put_down(w, cx);
            }
            Err(why) => {
                self.complain(why);
                cx.notify();
            }
        }
    }

    /// Changes how the line or the cell looks that somebody is at. They stay there.
    fn restyle(&mut self, edits: Edits, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        match self.send(edits, cx) {
            Ok(()) => self.paper_mut().stays = true,
            Err(why) => self.complain(why),
        }
        cx.notify();
    }

    fn enter_sheet(&mut self, new: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        let shown = self.paper().shown().map(|table| table.name.clone());
        let text = shown.filter(|_| !new).unwrap_or_default();
        let label = if new {
            "Name of the new sheet"
        } else {
            "New name of the sheet"
        };
        let field = Field::line(self.part("sheet-name"), label, cx);
        self.enter(Editing::Sheet(new, field), text, w, cx);
    }

    /// Brings something into view, on its own sheet or slide. The keyboard stays where it is.
    fn go_to(&mut self, place: Place, cx: &mut Context<Self>) {
        match place {
            Place::Cell { table, row, column } => {
                if self.paper().table != table {
                    if self.is_busy(cx) {
                        return;
                    }
                    self.paper_mut().show_table(table);
                }
                self.choose_cell((row, column), cx);
            }
            Place::Line(line) => {
                let held = self.paper().held.as_ref();
                let is_deck = held.is_some_and(|held| matches!(held.content, Content::Deck(_)));
                if is_deck {
                    self.go_to_line(line, cx);
                } else {
                    self.paper().scroll.scroll_to_item(line);
                    cx.notify();
                }
            }
        }
    }

    /// Whether a key was for the line or the cell that somebody changes.
    fn paper_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let stroke = &event.keystroke;
        if stroke.modifiers == Modifiers::secondary_key(cx) {
            return !event.is_held && self.mark_key(&stroke.key, w, cx);
        }
        if stroke.modifiers != Modifiers::default() {
            return false;
        }
        let editing = self.paper().editing.as_ref();
        let Some(field) = editing.map(|it| it.field().clone()) else {
            // Page keys work from everywhere on the page, and the others only from itself.
            let key = stroke.key.as_str();
            let turns = key.starts_with("page") || self.rest().is_focused(w);
            let turned = turns
                && match self.paper().is_table() {
                    true => self.turn_grid(key, cx),
                    false => self.paper().turn(key),
                };
            if turned {
                cx.notify();
            }
            return turned;
        };
        let linking = self.paper().linking.clone();
        if let Some(address) = linking.filter(|it| it.focus_handle(cx).is_focused(w)) {
            match stroke.key.as_str() {
                _ if address.is_composing(cx) => return false,
                "enter" if !event.is_held => self.set_link(false, w, cx),
                "escape" => self.close_link(w, cx),
                _ => return false,
            }
            return true;
        }
        if !field.focus_handle(cx).is_focused(w) || field.is_composing(cx) {
            return false;
        }
        match stroke.key.as_str() {
            "enter" if !event.is_held => self.finish(w, cx),
            "escape" => self.leave(w, cx),
            _ => return false,
        }
        true
    }

    /// Asks for the address that the selected letters are to lead to, or the whole line.
    fn open_link(&mut self, known: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        let field = Field::line(self.part("address"), "Where it leads to", cx);
        let field = field.placeholder("https://example.org", cx);
        field.set_value(known, cx);
        w.focus(&field.focus_handle(cx), cx);
        self.paper_mut().linking = Some(field);
        cx.notify();
    }

    fn close_link(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.paper_mut().linking = None;
        if let Some(editing) = &self.paper().editing {
            w.focus(&editing.field().focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Takes over the address, or takes the link away.
    fn set_link(&mut self, away: bool, w: &mut Window, cx: &mut Context<Self>) {
        let paper = self.paper();
        let (Some(Editing::Line(spot, _)), Some(held)) = (&paper.editing, &paper.held) else {
            return;
        };
        let typed = paper.linking.as_ref().map(|field| field.value(cx));
        let typed = typed.filter(|_| !away).unwrap_or_default();
        if typed.trim().is_empty() && !away {
            return self.close_link(w, cx);
        }
        let part = paper.letters.as_ref();
        match format::lead(&held.content, *spot, part, &typed) {
            Ok(edits) => {
                if let Some(edits) = edits {
                    self.restyle(edits, cx);
                }
                self.close_link(w, cx);
            }
            Err(why) => {
                self.complain(why.into());
                cx.notify();
            }
        }
    }

    /// Makes the selected letters bold and the like, or the whole line, with the usual keys.
    fn mark_key(&mut self, key: &str, w: &Window, cx: &mut Context<Self>) -> bool {
        let wanted = match key {
            "b" => "bold",
            "i" => "italic",
            "u" => "underline",
            _ => return false,
        };
        let paper = self.paper();
        let (Some(Editing::Line(spot, field)), Some(held)) = (&paper.editing, &paper.held) else {
            return false;
        };
        if !field.focus_handle(cx).is_focused(w) || !self.may_restructure(cx) {
            return false;
        }
        let all = format::at_line(&held.content, *spot, paper.letters.as_ref());
        let Some(own) = all.into_iter().find(|own| own.offer.key == wanted) else {
            return false;
        };
        self.restyle(own.offer.edits, cx);
        true
    }

    // What is drawn.

    fn field_row(&self, field: &Field, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.at().colors(cx);
        div()
            .flex()
            .items_end()
            .gap_2()
            .w_full()
            .child(div().flex_1().child(field.show(colors, w, cx)))
            .child(self.press("take", "Change", true, cx, Self::finish))
            .child(self.press("leave", "Cancel", true, cx, Self::leave))
    }

    /// What can be done with the place that somebody is at.
    fn offers(&self, all: Vec<Offer>, cx: &Context<Self>) -> Div {
        let may = self.may_restructure(cx);
        let all = all.into_iter().map(|Offer { key, words, edits }| {
            self.press(&format!("do.{key}"), words, may, cx, move |this, w, cx| {
                this.restructure(edits.clone(), w, cx);
            })
        });
        div().flex().flex_wrap().gap_2().py_2().children(all)
    }

    /// How the place looks that somebody is at. What is on stands out.
    fn styles(&self, all: Vec<Toggle>, cx: &Context<Self>) -> Div {
        let colors = self.at().colors(cx);
        let may = self.may_restructure(cx);
        let all = all.into_iter().map(|Toggle { offer, on }| {
            let kind = if on { Kind::Main } else { Kind::Other };
            let id = self.part(&format!("look.{}", offer.key));
            kit::button(colors, id, offer.words, kind, may)
                .aria_selected(on)
                .when(may, |x| {
                    x.on_click(cx.listener(move |this, _, _, cx| {
                        this.restyle(offer.edits.clone(), cx);
                    }))
                })
        });
        div().flex().flex_wrap().gap_2().py_2().children(all)
    }

    /// One way in which something can look: a colour, or a button with words.
    fn drawn_choice(
        &self,
        look: Way,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, Edits, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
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
            x.on_click(cx.listener(move |this, _, _, cx| act(this, edits.clone(), cx)))
        })
    }

    /// How the open line looks, or the letters that are selected in it.
    fn drawn_letters(&self, held: &Held, spot: Spot, w: &Window, cx: &Context<Self>) -> Div {
        let paper = self.paper();
        let part = paper.letters.as_ref();
        let colors = self.at().colors(cx);
        let is_empty = paper.before.is_empty();
        let groups = [
            (Group::Colors, "line.colors", "Colours"),
            (Group::Sizes, "line.sizes", "Sizes"),
        ];
        let groups = groups.map(|(group, key, words)| {
            let open = paper.group == Some(group);
            self.press(key, words, true, cx, move |this, _, cx| {
                this.paper_mut().group = (!open).then_some(group);
                cx.notify();
            })
            .aria_expanded(open)
        });
        let looks = match paper.group {
            Some(Group::Colors) => format::inks(&held.content, spot, part),
            Some(Group::Sizes) => format::sizes(&held.content, spot, part),
            _ => vec![],
        };
        let looks: Vec<_> = looks
            .into_iter()
            .map(|look| self.drawn_choice(look, cx, Self::restyle))
            .collect();
        let leads = format::leads(&held.content, spot, part);
        let known = leads.as_ref().and_then(|all| all.first().cloned());
        let link = leads.is_some().then(|| {
            let known = known.clone().unwrap_or_default();
            self.press("line.link", "Link", true, cx, move |this, w, cx| {
                this.open_link(known.clone(), w, cx);
            })
        });
        let away = known.is_some().then(|| {
            let may = self.may_restructure(cx);
            self.press("link.away", "Take the link away", may, cx, |this, w, cx| {
                this.set_link(true, w, cx);
            })
        });
        let there = known.map(|target| {
            let words = match target.strip_prefix('#') {
                Some(_) => "It leads to another place in this document.".to_owned(),
                None if target.is_empty() => {
                    "It leads somewhere that can’t be shown here.".to_owned()
                }
                None => format!("It leads to {target}"),
            };
            kit::note(colors, self.part("link.there"), words)
        });
        let address = paper.linking.as_ref().map(|field| {
            let may = self.may_restructure(cx);
            div()
                .flex()
                .items_end()
                .gap_2()
                .w_full()
                .child(div().flex_1().child(field.show(colors, w, cx)))
                .child(
                    self.press("link.set", "Set the link", may, cx, |this, w, cx| {
                        this.set_link(false, w, cx);
                    }),
                )
                .child(self.press("link.leave", "Leave it", true, cx, Self::close_link))
        });
        let whose = match part {
            Some(_) => {
                "These are for the selected letters. Lists and sides are for the whole line."
            }
            None => "These are for the whole line. Select some letters to change only those.",
        };
        let line = || div().flex().flex_wrap().gap_2();
        div()
            .w_full()
            .child(self.styles(format::at_line(&held.content, spot, part), cx))
            // Nothing in an empty line could have a colour.
            .when(!is_empty, |x| {
                x.child(line().children(groups).children(link).children(away))
                    .children(address)
                    .children(there)
                    .child(line().py_2().children(looks))
                    .child(kit::note(colors, self.part("line.whose"), whose))
            })
    }

    fn drawn_lines(&self, held: &Held, w: &Window, cx: &Context<Self>) -> AnyElement {
        if matches!(held.content, Content::Deck(_)) {
            return self.drawn_deck(held, w, cx);
        }
        let may = self.may_change(cx);
        let row = |(at, line): (usize, &Line)| self.drawn_line(at, line, may, w, cx);
        let id = self.part("document");
        div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::Document)
            .aria_label(self.title(cx))
            .debug_selector(|| "document".into())
            .track_scroll(&self.paper().scroll)
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .children(held.lines.iter().enumerate().map(row))
            .into_any_element()
    }

    fn drawn_line(
        &self,
        at: usize,
        line: &Line,
        may: bool,
        w: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.at().colors(cx);
        if let (Some(Editing::Line(spot, field)), Some(own)) = (&self.paper().editing, line.spot)
            && *spot == own
        {
            let held = self.paper().held.as_ref();
            let all = held.map(|held| at_line(&held.content, own));
            return div()
                .w_full()
                .child(self.field_row(field, w, cx))
                .children(held.map(|held| self.drawn_letters(held, own, w, cx)))
                .child(self.offers(all.unwrap_or_default(), cx))
                .into_any_element();
        }
        if let (Look::Slide(number), true) = (line.look, may) {
            return self.drawn_slide(number - 1, &line.text, cx);
        }
        let id = self.part(&format!("line.{at}"));
        let words = if line.text.is_empty() {
            "Empty line"
        } else {
            line.text.as_str()
        };
        let look = |x: Stateful<Div>| match line.look {
            Look::Heading(level) => x
                .font_weight(gpui::FontWeight::BOLD)
                .when(level == 1, |x| x.text_xl()),
            Look::Slide(_) => x
                .mt_4()
                .text_size(kit::small())
                .text_color(kit::color(colors.text_muted)),
            Look::Item(level) => x.pl(kit::space(4 * (u16::from(level) + 1))),
            Look::Cell => x
                .pl_2()
                .border_l_1()
                .border_color(kit::color(colors.border)),
            Look::Missing => x.text_color(kit::color(colors.text_muted)),
            Look::Plain => x,
        };
        let shown = match line.look {
            Look::Item(_) => format!("• {}", line.text),
            Look::Missing => format!("[{}]", line.text),
            _ => line.text.clone(),
        };
        let front = shown.len() - line.text.len();
        let page = kit::color(colors.chat).into();
        let parts = line.parts.iter().map(|part| {
            let range = part.range.start + front..part.range.end + front;
            (range, highlight(&part.format, page))
        });
        let shown = StyledText::new(shown).with_highlights(parts.collect::<Vec<_>>());
        let changes = may && line.locked.is_none();
        let row: Stateful<Div> = match line.spot.filter(|_| changes) {
            Some(spot) => {
                let text = line.text.clone();
                kit::entry(colors, id, format!("Change: {words}")).on_click(cx.listener(
                    move |this, _, w, cx| {
                        this.enter_line(spot, &text, w, cx);
                    },
                ))
            }
            // Whoever can't change it still has to find it.
            None => {
                let line_of = div().id(id.clone()).accessibility_id(id).px_2();
                match line.look {
                    Look::Heading(level) => line_of
                        .role(Role::Heading)
                        .aria_level(usize::from(level.max(1))),
                    Look::Slide(_) => line_of.role(Role::Heading).aria_level(2),
                    _ => line_of.role(Role::Paragraph),
                }
                .aria_label(words.to_owned())
            }
        };
        let locked = line.locked.clone().filter(|_| may);
        div()
            .w_full()
            .child(
                marked(look(row), line.marks)
                    .when_some(self.paper().is_found(Place::Line(at)), |x, now| {
                        let behind = if now {
                            colors.selection
                        } else {
                            colors.highlight
                        };
                        x.bg(kit::color(behind))
                            .text_color(kit::color(colors.ink))
                            .when(now, |x| x.debug_selector(|| "found-now".into()))
                    })
                    .child(shown),
            )
            .children(locked.map(|why| {
                let id = self.part(&format!("line.{at}.why"));
                kit::note(colors, id, format!("Can’t be changed here: {why}")).px_2()
            }))
            .into_any_element()
    }

    /// The heading of a slide, with what can be done with it if somebody has opened that.
    fn drawn_slide(&self, slide: usize, words: &str, cx: &Context<Self>) -> AnyElement {
        let colors = self.at().colors(cx);
        let open = self.paper().slide == Some(slide);
        let button = kit::button(
            colors,
            self.part(&format!("slide.{slide}")),
            words.to_owned(),
            Kind::Quiet,
            true,
        )
        .aria_label(format!("Options for {words}"))
        .aria_expanded(open)
        .on_click(cx.listener(move |this, _, _, cx| {
            let paper = this.paper_mut();
            paper.slide = (paper.slide != Some(slide)).then_some(slide);
            cx.notify();
        }));
        let held = self.paper().held.as_ref().filter(|_| open);
        let all = held.map(|held| at_slide(&held.content, slide));
        div()
            .w_full()
            .mt_4()
            .child(div().flex().child(button))
            .children(all.map(|all| self.offers(all, cx)))
            .into_any_element()
    }

    /// What can be done with the sheet that is shown.
    fn drawn_sheet(&self, held: &Held, table: &Table, cx: &Context<Self>) -> Option<Div> {
        let is_book = matches!(held.content, Content::Workbook(_));
        if !is_book || !self.may_change(cx) {
            return None;
        }
        let may = self.may_restructure(cx);
        let name = |key: &str, words: &'static str, new: bool| {
            self.press(key, words, may, cx, move |this, w, cx| {
                this.enter_sheet(new, w, cx);
            })
        };
        Some(
            self.offers(at_sheet(&held.content, &table.name), cx)
                .child(name("sheet.add", "Add a sheet", true))
                .child(name("sheet.name", "Rename this sheet", false)),
        )
    }

    fn drawn_table(&self, held: &Held, w: &Window, cx: &Context<Self>) -> AnyElement {
        let colors = self.at().colors(cx);
        let paper = self.paper();
        let Some(table) = held.tables.get(paper.table) else {
            let words = kit::status(colors, self.part("body"), "There is nothing in it.", false);
            return div().p_6().child(words).into_any_element();
        };
        let sheets: Vec<_> = held
            .tables
            .iter()
            .enumerate()
            .filter(|(_, table)| !table.name.is_empty())
            .map(|(at, table)| {
                self.press(
                    &format!("sheet.{at}"),
                    table.name.clone(),
                    true,
                    cx,
                    move |this, _, cx| {
                        if this.is_busy(cx) {
                            return;
                        }
                        this.paper_mut().show_table(at);
                        cx.notify();
                    },
                )
                .aria_selected(at == paper.table)
            })
            .collect();
        let field = match &paper.editing {
            Some(Editing::Cell(row, column, field)) => {
                let place = (*row, *column);
                let all = at_cell(&held.content, table, place);
                let row = self.field_row(field, w, cx);
                let warning = table.warning(place.0, place.1);
                let warning = warning
                    .map(|words| kit::status(colors, self.part("cell.warning"), words, false));
                Some(
                    div()
                        .w_full()
                        .child(row)
                        .children(warning)
                        .child(self.drawn_form(held, table, cx))
                        .child(self.offers(all, cx)),
                )
            }
            Some(Editing::Sheet(_, field)) => Some(self.field_row(field, w, cx)),
            _ => None,
        };
        let extent = self.extent(held, cx);
        // Once for a cell that somebody changes, and here for all others.
        let is_cell = matches!(paper.editing, Some(Editing::Cell(..)));
        let form = (self.has_form() && !is_cell).then(|| self.drawn_form(held, table, cx));
        let body = if extent.0 == 0 || extent.1 == 0 {
            let words = "There is nothing in it.";
            vec![kit::status(colors, self.part("body"), words, false).into_any_element()]
        } else {
            let chosen = self.drawn_chosen(held, table, cx).into_any_element();
            let form = form.map(IntoElement::into_any_element);
            let grid = self.drawn_grid(held, table, w, cx).into_any_element();
            [Some(chosen), form, Some(grid)]
                .into_iter()
                .flatten()
                .collect()
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .p_4()
            .gap_2()
            .when(sheets.len() > 1, |x| {
                let sheets = paper.sheets.all(sheets, Some(paper.table), |_| {}, w, cx);
                let line = div().flex().flex_wrap().gap_1().children(sheets);
                x.child(line.on_key_down(cx.listener(|this, event, w, cx| {
                    this.paper().sheets.key(event, w, cx);
                })))
            })
            .children(self.drawn_sheet(held, table, cx))
            .children(field)
            .children(self.drawn_became(cx))
            .children(body)
            .into_any_element()
    }
}

impl Paper {
    /// Shows what somebody has changed before the server has said what it comes to.
    fn put(&mut self, editing: &Editing, value: String) {
        let Some(held) = &mut self.held else { return };
        match editing {
            Editing::Line(spot, _) => {
                let line = held.lines.iter_mut().find(|line| line.spot == Some(*spot));
                if let Some(line) = line {
                    line.text = value;
                }
            }
            // It shows once the server has it.
            Editing::Sheet(..) => {}
            Editing::Cell(row, column, _) => {
                let Some(table) = held.tables.get_mut(self.table) else {
                    return;
                };
                let place = (*row, *column);
                let is_book = matches!(held.content, Content::Workbook(_));
                let became = table.type_in(place, &value, is_book);
                let now = table.typed(place.0, place.1);
                self.became = became.map(|(own, back)| Became {
                    place,
                    words: format!(
                        "{}: “{value}” was read as {own}.",
                        name_of(place.0, place.1)
                    ),
                    now,
                    text: format!("'{value}"),
                    back,
                });
            }
        }
    }
}
