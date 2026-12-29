//! All emojis to choose from, over a conversation: for a reaction or for the text that someone
//! writes. `aulora-client-emoji` decides what is shown where, and this draws it. Letters go to
//! the search field, and Down leads from there into the grid.
use crate::people::People;
use aulora_client_emoji::{
    Cell, Group, Key, Move, Picker, Place, Row, Section, Support, Tone, find,
};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind, Walk},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    Modifiers, Pixels, Role, ScrollStrategy, SharedString, Stateful, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use std::{cell::OnceCell, ops::Range};

const COLUMNS: usize = 9;
/// How many rows are in view, each of [`SIDE`] steps.
const ROWS: u16 = 7;
const SIDE: u16 = 10;

thread_local! {
    /// What this computer can draw. An update of the system can change it, and a new start of
    /// the app asks again. Only the interface's thread draws.
    static SUPPORT: OnceCell<Support> = const { OnceCell::new() };
}

/// How wide the system draws this, if it has a picture for it.
fn picture(text: &str, w: &Window) -> Option<Pixels> {
    let run = w.text_style().to_run(text.len());
    let line = w
        .text_system()
        .shape_line(text.to_owned().into(), px(32.), &[run], None);
    let glyphs = || line.runs.iter().flat_map(|run| run.glyphs.iter());
    // Signs that only change the one before them can have a glyph without a picture. The first
    // glyph of a font stands for everything that it doesn't have.
    let drawn = glyphs().any(|glyph| glyph.is_emoji) && glyphs().all(|glyph| glyph.id.0 != 0);
    drawn.then(|| line.width())
}

/// Asks the system once what it can draw.
pub(super) fn support(w: &Window) -> Support {
    SUPPORT.with(|known| {
        let found = known.get_or_init(|| {
            // Without a font for emojis nothing can be compared, so nothing is left out.
            let Some(one) = picture("😀", w) else {
                return Support::default();
            };
            // What falls apart into several pictures is wider.
            Support::probe(|text| picture(text, w).is_some_and(|width| width < one * 1.5))
        });
        found.clone()
    })
}

/// The same, or nothing left out as long as nobody has asked the system.
pub(super) fn known_support() -> Support {
    SUPPORT.with(|known| known.get().cloned().unwrap_or_default())
}

/// What came of it.
pub(super) enum Done {
    Chosen(Cell),
    Closed,
}
impl EventEmitter<Done> for Palette {}

/// One emoji in every tone, in place of the grid.
struct Tones {
    cells: Vec<Cell>,
    at: usize,
}

pub(super) struct Palette {
    people: Entity<People>,
    host: Host,
    number: u64,
    /// Two conversations can be open side by side.
    prefix: SharedString,
    picker: Picker,
    search: Field,
    grid: FocusHandle,
    scroll: UniformListScrollHandle,
    tones: Option<Tones>,
    /// The buttons for the groups, and the ones for the skin tones.
    groups: Walk,
    all_tones: Walk,
    _follows: Subscription,
}

impl Palette {
    pub fn new(
        people: Entity<People>,
        host: Host,
        number: u64,
        prefix: SharedString,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let recent = people.read(cx).recent(number).cloned().unwrap_or_default();
        let id = host.control_id(&format!("{prefix}.emoji.search"));
        let search = Field::line(id, "Search emojis", cx).placeholder("Search emojis", cx);
        // It has one line, and Down leads into the grid.
        search.lend_arrows(true, cx);
        let follows = search.observe(cx, Self::searched);
        Self {
            people,
            host,
            number,
            prefix,
            picker: Picker::new(&recent, support(w), COLUMNS),
            search,
            grid: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            tones: None,
            groups: Walk::default(),
            all_tones: Walk::default(),
            _follows: follows,
        }
    }

    fn searched(&mut self, cx: &mut Context<Self>) {
        let query = self.search.value(cx);
        if query != self.picker.query() {
            self.tones = None;
            self.picker.set_query(&query);
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host
            .control_id(&format!("{}.emoji.{name}", self.prefix))
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        let cell = match &self.tones {
            Some(tones) => tones.cells.get(tones.at),
            None => self.picker.selected(),
        };
        if let Some(cell) = cell {
            cx.emit(Done::Chosen(cell.clone()));
        }
    }

    /// Offers the tones of the selected emoji, if it has any.
    fn open_tones(&mut self, cx: &mut Context<Self>) {
        let cells = self.picker.selected().map(|cell| {
            let now = cell.text.clone();
            (now, self.picker.choices(cell))
        });
        if let Some((now, cells)) = cells.filter(|(_, cells)| cells.len() > 1) {
            let at = cells.iter().position(|cell| cell.text == now);
            let at = at.unwrap_or(0);
            self.tones = Some(Tones { cells, at });
            cx.notify();
        }
    }

    fn set_tone(&mut self, tone: Option<Tone>, cx: &mut Context<Self>) {
        self.tones = None;
        self.picker.set_tone(tone);
        let number = self.number;
        self.people
            .update(cx, |people, cx| people.set_tone(number, tone, cx));
        cx.notify();
    }

    fn reveal(&self, place: Place) {
        self.scroll
            .scroll_to_item(place.row, ScrollStrategy::Nearest);
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..event.keystroke.modifiers
        };
        let key = event.keystroke.key.as_str();
        let (searches, plain) = (
            self.search.focus_handle(cx).is_focused(w),
            modifiers == Modifiers::default(),
        );
        if searches && self.search.is_composing(cx) {
            return;
        }
        let taken = match key {
            "escape" if plain => {
                if self.tones.take().is_none() {
                    cx.emit(Done::Closed);
                }
                true
            }
            "enter" if plain && (searches || self.grid.is_focused(w)) => {
                if !event.is_held {
                    self.choose(cx);
                }
                true
            }
            "down" if plain && searches => {
                w.focus(&self.grid, cx);
                true
            }
            _ => self.grid.is_focused(w) && self.grid_key(key, modifiers, w, cx),
        };
        if taken {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Whether this key is one of the grid's.
    fn grid_key(
        &mut self,
        key: &str,
        modifiers: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        if key == "menu" || key == "f10" && modifiers == shift {
            self.open_tones(cx);
            return true;
        }
        let far = modifiers.secondary(cx) && matches!(key, "home" | "end");
        if modifiers != Modifiers::default() && !far {
            return false;
        }
        if key == "space" {
            self.choose(cx);
            return true;
        }
        if let Some(tones) = &mut self.tones {
            let last = tones.cells.len().saturating_sub(1);
            tones.at = match key {
                "left" | "up" => tones.at.saturating_sub(1),
                "right" | "down" => (tones.at + 1).min(last),
                "home" => 0,
                "end" => last,
                _ => return false,
            };
            return true;
        }
        let page = usize::from(ROWS) - 1;
        let key = match key {
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "home" if far => Key::First,
            "end" if far => Key::Last,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp(page),
            "pagedown" => Key::PageDown(page),
            _ => return false,
        };
        match self.picker.press(key) {
            Some(Move::To(place)) => self.reveal(place),
            Some(Move::Leave) | None => w.focus(&self.search.focus_handle(cx), cx),
        }
        true
    }

    /// What screen readers say: the emoji that Enter takes, or what the search found.
    fn said(&self, w: &Window) -> String {
        if let Some(tones) = &self.tones {
            return tones
                .cells
                .get(tones.at)
                .map(Cell::spoken)
                .unwrap_or_default();
        }
        let selected = || self.picker.selected().map(Cell::spoken);
        if self.grid.is_focused(w) {
            return selected().unwrap_or_default();
        }
        match (self.picker.announcement(), selected()) {
            (Some(found), Some(first)) => format!("{found}. {first}"),
            (found, _) => found.unwrap_or_default(),
        }
    }

    fn rows(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        let colors = self.host.colors(cx);
        let place = self.picker.place();
        let rows = range.filter_map(|at| Some((at, self.picker.rows().get(at)?)));
        let rows = rows.map(|(at, row)| {
            let line = div()
                .flex()
                .items_center()
                .w_full()
                .h(kit::space(SIDE))
                .flex_none();
            let cells = match row {
                Row::Heading(section) => return line.child(kit::muted(colors, section.name())),
                Row::Cells(cells) => cells.clone(),
            };
            let chosen = place.filter(|place| place.row == at);
            let each = cells.enumerate().filter_map(|(column, index)| {
                let cell = self.picker.cells().get(index)?;
                let chosen = chosen.is_some_and(|place| place.column == column);
                let id = self.id(&format!("cell.{index}"));
                let choose = cx.listener(move |this, _, _, cx| {
                    this.picker.select(index);
                    this.choose(cx);
                });
                let tones = cx.listener(move |this, _, w: &mut Window, cx| {
                    this.picker.select(index);
                    this.open_tones(cx);
                    w.focus(&this.grid, cx);
                });
                Some(
                    // Mouse only: the grid has the keyboard, and says which one it is at.
                    kit::cell(colors, id, cell.text.clone(), cell.spoken(), chosen)
                        .size(kit::space(SIDE))
                        .on_click(choose)
                        .on_mouse_down(gpui::MouseButton::Right, tones),
                )
            });
            line.children(each.collect::<Vec<_>>())
        });
        rows.collect()
    }

    /// The first row in view, or the one that it goes to with the next frame. GPUI's own answer
    /// is for tests alone, and is always the first row of such a list.
    fn top(&self) -> usize {
        let scroll = self.scroll.0.borrow();
        if let Some(next) = &scroll.deferred_scroll_to_item {
            return next.item_index;
        }
        // All rows are equally high. Half a pixel, because a row can begin a little later than
        // it should.
        let above = px(0.5) - scroll.base_handle.offset().y;
        (above / kit::space(SIDE)).max(0.) as usize
    }

    /// A sign that is a button of its own, in a [`Walk`].
    fn sign(
        &self,
        name: &str,
        sign: impl Into<SharedString>,
        about: impl Into<SharedString>,
        chosen: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        kit::cell(self.host.colors(cx), self.id(name), sign, about, chosen)
            .role(Role::Button)
            .focusable()
            // Whoever presses it with a mouse goes on typing where they were.
            .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
    }

    /// Leads to each group, by its picture. The arrow keys go from one to the next.
    fn groups(&self, w: &Window, cx: &Context<Self>) -> Div {
        let now = self.picker.section_of(self.top());
        let sections = self.picker.sections();
        let chosen = sections.iter().position(|(own, _)| now == Some(*own));
        let each = sections.into_iter().map(|(section, row)| {
            let sign = match section {
                Section::Group(group) => Group::sample(group),
                Section::Recent | Section::Found => "🕘",
            };
            let id = format!("group.{row}");
            self.sign(&id, sign, section.name(), now == Some(section), cx)
                .size(kit::space(9))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.tones = None;
                    if this.picker.jump(section).is_some() {
                        this.scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
                    }
                    w.focus(&this.grid, cx);
                    cx.notify();
                }))
        });
        let each = self.groups.all(each, chosen, |_| {}, w, cx);
        div()
            .flex()
            .on_key_down(cx.listener(|this, event, w, cx| this.groups.key(event, w, cx)))
            .children(each)
    }

    /// The skin tone of all emojis that take one.
    fn all_tones(&self, w: &Window, cx: &Context<Self>) -> Div {
        let all: Vec<_> = std::iter::once(None).chain(Tone::ALL.map(Some)).collect();
        let chosen = all.iter().position(|tone| self.picker.tone() == *tone);
        let each = all.into_iter().enumerate().map(|(at, tone)| {
            let (sign, name) = match tone {
                Some(tone) => {
                    let sign = find("✋").map(|it| it.emoji.with(Some(tone)));
                    (sign, format!("{} skin tone", tone.name()))
                }
                None => (None, "No skin tone".into()),
            };
            let sign = sign.unwrap_or_else(|| "✋".into());
            let id = format!("tone.{at}");
            self.sign(&id, sign, name, self.picker.tone() == tone, cx)
                .size(kit::space(8))
                .on_click(cx.listener(move |this, _, _, cx| this.set_tone(tone, cx)))
        });
        let each = self.all_tones.all(each, chosen, |_| {}, w, cx);
        div()
            .flex()
            .on_key_down(cx.listener(|this, event, w, cx| this.all_tones.key(event, w, cx)))
            .children(each)
    }

    /// Every tone of one emoji.
    fn own_tones(&self, tones: &Tones, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let each = tones.cells.iter().enumerate().map(|(at, cell)| {
            let id = self.id(&format!("own.{at}"));
            // Mouse only: the grid has the keyboard here too.
            kit::cell(colors, id, cell.text.clone(), cell.spoken(), at == tones.at)
                .size(kit::space(SIDE))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(tones) = &mut this.tones {
                        tones.at = at;
                    }
                    this.choose(cx);
                }))
        });
        div()
            .flex()
            .flex_wrap()
            .content_start()
            .size_full()
            .children(each.collect::<Vec<_>>())
            .into_any_element()
    }
}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for Palette {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let count = self.picker.rows().len();
        let content = match &self.tones {
            Some(tones) => self.own_tones(tones, cx),
            None if count == 0 => kit::muted(colors, "No emoji found").into_any_element(),
            None => uniform_list(self.id("rows"), count, cx.processor(Self::rows))
                .track_scroll(&self.scroll)
                .size_full()
                .into_any_element(),
        };
        let grid = kit::item(colors, self.id("grid"), "Emojis", &self.grid)
            .role(Role::Grid)
            .h(kit::space(SIDE * ROWS))
            .w_full()
            .overflow_hidden()
            .child(content);
        let selected = self.picker.selected().map(Cell::spoken).unwrap_or_default();
        let close = kit::button(colors, self.id("close"), "Close", Kind::Quiet, true)
            .aria_label("Close the emojis")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Done::Closed)));
        div()
            .id(self.id("palette"))
            .role(Role::Dialog)
            .aria_label("Choose an emoji")
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(Done::Closed)))
            .occlude()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .w(kit::space(SIDE * COLUMNS as u16 + 8))
            .max_w_full()
            .rounded(kit::space(2))
            .bg(kit::color(colors.surface_1))
            .border_1()
            .border_color(kit::color(colors.border))
            .child(self.search.show_bare(colors, w, cx))
            .child(self.groups(w, cx))
            .child(grid)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.all_tones(w, cx).flex_none())
                    .child(kit::muted(colors, selected).flex_1().min_w_0().truncate())
                    .child(close),
            )
            .child(kit::spoken(self.id("said"), self.said(w)))
    }
}
