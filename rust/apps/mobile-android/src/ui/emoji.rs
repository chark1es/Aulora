//! All emojis, to react with one. `aulora-screens` knows which there are and what a search
//! finds. This puts as many next to each other as fit, and offers the skin tones.
//!
//! With a keyboard, Android moves the focus from cell to cell by itself.

use std::{
    cell::{Cell as Flag, RefCell},
    rc::Rc,
};

use aulora_screens::{
    aim::Meant,
    reacting::{Cell, Picker, Row, SEARCH, Section, Tone, find},
    view::{self, Action, Typed},
};
use aulora_tokens::Size;
use aulora_ui_android::{Base, Goes, Host, Screen, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jfloat, jint, jlong},
};

use super::{say_status, status_line, touches::Touches};
use crate::{android::*, app::App};

const TONES: jint = 100;
/// The cells of a row, from its beginning.
const FIRST_CELL: jint = 200;
const FIRST_SECTION: jint = 1000;
const FIRST_CHOICE: jint = 2000;

/// Large enough to tell faces apart, in `sp`.
const EMOJI: jfloat = 28.;
/// One line of text that filters a list, as in `list`.
const SEARCH_INPUT: jint = 0x1 | 0xb0;
const IME_OPTIONS: jint = 0x1000_0000 | 0x0200_0000 | 6;
/// Values of `View` and `Gravity`.
const INVISIBLE: jint = 4;
const CENTER: jint = 0x11;
/// The hand that shows the skin tones.
const HAND: &str = "✋";

// The parts of a row, of which one is shown.
const HEADING: jint = 0;
const CELLS: jint = 1;

/// What differs whenever the rows do.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    query: String,
    tone: Option<Tone>,
    columns: usize,
    cells: usize,
}

impl Key {
    fn of(picker: &Picker) -> Self {
        Self {
            query: picker.query().to_owned(),
            tone: picker.tone(),
            columns: picker.columns(),
            cells: picker.cells().len(),
        }
    }
}

/// What the line above the emojis offers, while it is open.
enum Panel {
    /// One emoji in all its skin tones.
    Choices(Vec<Cell>),
    /// The skin tone for all of them.
    Tones,
}

pub struct Emojis {
    app: Rc<App>,
    number: jint,
    base: Base,
    list: List,
    touches: Touches,
    status: Global<TextView<'static>>,
    field: Global<EditText<'static>>,
    tones: Global<Button<'static>>,
    /// The way to each group. There are as many buttons as there ever were groups.
    section_bar: Global<LinearLayout<'static>>,
    section_buttons: RefCell<Vec<Global<Button<'static>>>>,
    sections: RefCell<Vec<(Section, usize)>>,
    marked: Flag<Option<Section>>,
    panel_view: Global<LinearLayout<'static>>,
    panel_title: Global<TextView<'static>>,
    panel_bar: Global<LinearLayout<'static>>,
    panel_buttons: RefCell<Vec<Global<Button<'static>>>>,
    panel: RefCell<Option<Panel>>,
    nothing: Global<TextView<'static>>,
    /// How wide a cell has to be, in pixels.
    cell: jint,
    shown: RefCell<Option<Key>>,
    /// Rows have no names of their own, so each change gives all of them new ones.
    round: Flag<jlong>,
}

/// A line of buttons that scrolls sideways.
fn sideways<'local>(
    env: &mut Env<'local>,
    context: &Context,
    root: &LinearLayout,
) -> Result<LinearLayout<'local>> {
    let scroll = HorizontalScrollView::new(env, context)?;
    let bar = LinearLayout::new(env, context)?;
    let layout = LayoutParams::new(env, WRAP_CONTENT, WRAP_CONTENT)?;
    let group: &ViewGroup = scroll.as_ref();
    let child: &View = bar.as_ref();
    group.add_view(env, child, &layout)?;
    add(env, root, &scroll, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    Ok(bar)
}

impl Emojis {
    pub fn new(
        env: &mut Env,
        host: &Host,
        app: Rc<App>,
        view: &view::View,
        number: jint,
    ) -> Result<Self> {
        let style = &host.style;
        let palette = style.palette;
        let context: &Context = host.activity.as_ref();
        let heading = Heading {
            title: &view.shape.title,
            note: None,
            goes_back: true,
        };
        let frame = Frame::new(env, host, number, &heading, palette.bg)?;
        let tones = style.button(env, context, TONES, HAND, None, &frame.click)?;
        add(env, &frame.header, &tones, WRAP_CONTENT, WRAP_CONTENT, 0.)?;

        let bar = LinearLayout::new(env, context)?;
        style.pad(env, bar.as_ref(), 2, 1)?;
        let words = app.picker(|picker| picker.query().to_owned());
        let words = words.unwrap_or_default();
        let field = style.field(env, context, SEARCH, &words, SEARCH_INPUT, IME_OPTIONS)?;
        add(env, &bar, &field, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        add(env, &frame.root, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let status = status_line(env, host)?;
        style.pad(env, status.as_ref(), 4, 2)?;
        add(env, &frame.root, &status, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let section_bar = sideways(env, context, &frame.root)?;

        let panel_view = LinearLayout::new(env, context)?;
        panel_view.set_orientation(env, VERTICAL)?;
        let under: &View = panel_view.as_ref();
        under.set_background_color(env, argb(palette.surface_1))?;
        let panel_title = style.text(env, context, Size::Ui, palette.text_muted, &style.strong)?;
        style.pad(env, panel_title.as_ref(), 4, 1)?;
        add(
            env,
            &panel_view,
            &panel_title,
            MATCH_PARENT,
            WRAP_CONTENT,
            0.,
        )?;
        let panel_bar = sideways(env, context, &panel_view)?;
        show_if(env, panel_view.as_ref(), false)?;
        add(
            env,
            &frame.root,
            &panel_view,
            MATCH_PARENT,
            WRAP_CONTENT,
            0.,
        )?;

        // A screen reader hears the same from `Hint::Say`, once someone has stopped typing.
        let nothing = style.text(env, context, Size::Copy, palette.text_muted, &style.body)?;
        style.pad(env, nothing.as_ref(), 4, 2)?;
        show_if(env, nothing.as_ref(), false)?;
        add(env, &frame.root, &nothing, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let list = List::new(env, host, number, &frame.root, "Emojis", false)?;
        let touches = Touches::on(env, host, number, &list)?;

        // As wide as an emoji in the phone's own text size, and never too small for a finger.
        let sample = style.text(env, context, Size::Title, palette.text, &style.body)?;
        sample.set_text_size(env, EMOJI)?;
        let emoji = env.new_string("😀")?;
        let width = sample.get_paint(env)?.measure_text(env, &emoji)?;
        let cell = (width.ceil() as jint + style.px(12.)).max(style.px(TARGET));
        Ok(Self {
            app,
            number,
            list,
            touches,
            status: env.new_global_ref(&status)?,
            field: env.new_global_ref(&field)?,
            tones: env.new_global_ref(&tones)?,
            section_bar: env.new_global_ref(&section_bar)?,
            section_buttons: RefCell::default(),
            sections: RefCell::default(),
            marked: Flag::new(None),
            panel_view: env.new_global_ref(&panel_view)?,
            panel_title: env.new_global_ref(&panel_title)?,
            panel_bar: env.new_global_ref(&panel_bar)?,
            panel_buttons: RefCell::default(),
            panel: RefCell::new(None),
            nothing: env.new_global_ref(&nothing)?,
            cell,
            shown: RefCell::new(None),
            round: Flag::new(0),
            base: Base::new(env, frame)?,
        })
    }

    /// The place of the row with this ID, if it is still the same list.
    fn place(&self, id: jlong) -> Option<usize> {
        let place = usize::try_from(id & jlong::from(u32::MAX)).ok()?;
        (id >> 32 == self.round.get() && place < self.rows()).then_some(place)
    }

    /// The emoji in a cell. Asked at once, because the list reuses its rows for others.
    fn emoji(&self, env: &mut Env, view: &View, id: jint) -> Result<Option<Cell>> {
        let column = usize::try_from(id - FIRST_CELL).unwrap_or(usize::MAX);
        let row = match self.touches.meant() {
            Meant::Now => self.list.position(env, view)?,
            Meant::Row(id) => self.place(id),
        };
        let Some(row) = row else {
            return Ok(None);
        };
        let found = self.app.picker(|picker| {
            let Row::Cells(cells) = picker.rows().get(row)? else {
                return None;
            };
            let at = cells.start.checked_add(column)?;
            picker.cells().get(at).filter(|_| at < cells.end).cloned()
        });
        Ok(found.flatten())
    }

    /// Makes sure that there are so many buttons, and shows these texts with their names.
    fn show_buttons(
        &self,
        env: &mut Env,
        host: &Host,
        (bar, buttons): (&LinearLayout, &RefCell<Vec<Global<Button<'static>>>>),
        first: jint,
        texts: &[(String, String)],
    ) -> Result<()> {
        let context: &Context = host.activity.as_ref();
        while buttons.borrow().len() < texts.len() {
            let id = first + buttons.borrow().len() as jint;
            let click = ButtonListener::new(env, host.id, self.number)?;
            let button = host.style.button(env, context, id, "", None, &click)?;
            let text: &TextView = button.as_ref();
            text.set_text_size(env, EMOJI)?;
            add(env, bar, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
            let button = env.new_global_ref(&button)?;
            buttons.borrow_mut().push(button);
        }
        for (at, button) in buttons.borrow().iter().enumerate() {
            let shown = texts.get(at);
            show_if(env, button.as_ref(), shown.is_some())?;
            if let Some((text, spoken)) = shown {
                set_text(env, button.as_ref(), text)?;
                name(env, button.as_ref(), spoken)?;
            }
        }
        Ok(())
    }

    fn open_panel(&self, env: &mut Env, host: &Host, panel: Panel) -> Result<()> {
        let (title, texts) = match &panel {
            Panel::Choices(cells) => {
                let texts = cells.iter().map(|cell| (cell.text.clone(), cell.spoken()));
                ("Choose a skin tone", texts.collect())
            }
            Panel::Tones => ("Skin tone for all emojis", all_tones()),
        };
        let own = (&*self.panel_bar, &self.panel_buttons);
        self.show_buttons(env, host, own, FIRST_CHOICE, &texts)?;
        set_text(env, &self.panel_title, title)?;
        self.panel.replace(Some(panel));
        show_if(env, self.panel_view.as_ref(), true)?;
        // It stands above, where someone who can't see it wouldn't look.
        say(env, self.panel_view.as_ref(), title)?;
        if let Some(first) = self.panel_buttons.borrow().first() {
            let first: &View = first.as_ref();
            first.request_focus(env)?;
        }
        Ok(())
    }

    /// Whether it was open.
    fn close_panel(&self, env: &mut Env) -> Result<bool> {
        let was_open = self.panel.take().is_some();
        show_if(env, self.panel_view.as_ref(), false)?;
        Ok(was_open)
    }

    fn choose(&self, env: &mut Env, at: usize) -> Result<()> {
        let panel = self.panel.take();
        show_if(env, self.panel_view.as_ref(), false)?;
        match panel {
            Some(Panel::Choices(cells)) => match cells.get(at) {
                Some(cell) => self.app.pick_emoji(env, &cell.text),
                None => Ok(()),
            },
            Some(Panel::Tones) => {
                // The first is none.
                let tone = at.checked_sub(1).and_then(|at| Tone::ALL.get(at)).copied();
                self.app.emoji_tone(env, tone)
            }
            None => Ok(()),
        }
    }

    /// As many columns as fit. The rows can't change while the list is laid out, so this
    /// comes later.
    fn fit(&self, env: &mut Env) -> Result<()> {
        let width = self.list.view().get_width(env)?;
        let columns = usize::try_from(width / self.cell).unwrap_or_default();
        let now = self.app.picker(Picker::columns);
        if width > 0 && now.is_some_and(|now| now != columns.max(1)) {
            self.app.emoji_columns(env, columns.max(1))?;
        }
        Ok(())
    }

    /// Marks the button of the group that someone sees.
    fn mark(&self, env: &mut Env) -> Result<()> {
        const FAINT: jfloat = 0.5;
        let place = self.list.place(env)?;
        let section = place.and_then(|place| {
            let found = self.app.picker(|picker| picker.section_of(place.row));
            found.flatten()
        });
        if self.marked.replace(section) == section {
            return Ok(());
        }
        let sections = self.sections.borrow();
        let buttons = self.section_buttons.borrow();
        for ((own, _), button) in sections.iter().zip(buttons.iter()) {
            let is_here = Some(*own) == section;
            let button: &View = button.as_ref();
            button.set_selected(env, is_here)?;
            button.set_alpha(env, if is_here { 1. } else { FAINT })?;
        }
        Ok(())
    }

    fn show_sections(&self, env: &mut Env, host: &Host) -> Result<()> {
        let sections = self.app.picker(Picker::sections).unwrap_or_default();
        let texts = sections.iter().map(|(section, _)| {
            let sample = match section {
                Section::Group(group) => group.sample(),
                Section::Recent | Section::Found => "🕘",
            };
            (sample.to_owned(), section.name().to_owned())
        });
        let texts: Vec<_> = texts.collect();
        self.sections.replace(sections);
        self.marked.set(None);
        let own = (&*self.section_bar, &self.section_buttons);
        self.show_buttons(env, host, own, FIRST_SECTION, &texts)
    }

    fn new_cell<'local>(
        &self,
        env: &mut Env<'local>,
        host: &Host,
        column: jint,
    ) -> Result<TextView<'local>> {
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let text = style.text(env, context, Size::Title, style.palette.text, &style.body)?;
        text.set_text_size(env, EMOJI)?;
        text.set_gravity(env, CENTER)?;
        let view: &View = text.as_ref();
        view.set_id(env, FIRST_CELL + column)?;
        view.set_minimum_height(env, self.cell)?;
        let click = ButtonListener::new(env, host.id, self.number)?;
        view.set_on_click_listener(env, &click)?;
        let hold = CopyListener::new(env, host.id, self.number)?;
        view.set_on_long_click_listener(env, &hold)?;
        let touch = style.row_feedback(env)?;
        view.set_foreground(env, &touch)?;
        Ok(text)
    }
}

fn all_tones() -> Vec<(String, String)> {
    let hand = |tone: Option<Tone>| {
        let hand = find(HAND).map(|found| found.emoji.with(tone));
        hand.unwrap_or_else(|| HAND.to_owned())
    };
    let none = (hand(None), "No skin tone".to_owned());
    let tones = Tone::ALL.map(|tone| (hand(Some(tone)), tone_name(tone)));
    std::iter::once(none).chain(tones).collect()
}

fn tone_name(tone: Tone) -> String {
    let mut name = format!("{} skin tone", tone.name());
    // All of them begin with a letter that has one byte.
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    name
}

impl Screen for Emojis {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    fn base(&self) -> Option<&Base> {
        Some(&self.base)
    }

    fn line_pressed(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.open_call(env)
    }

    fn fill(&self, env: &mut Env, host: &Host) -> Result<()> {
        // The keyboard stays closed: most people look first, and it would cover half of them.
        let listener = SearchListener::new(env, host.id, self.number)?;
        let text: &TextView = self.field.as_ref();
        text.add_text_changed_listener(env, &listener)?;
        self.list.fill(env)?;
        self.refresh(env, host)
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.base.close(env, host)?;
        self.list.close(env)
    }

    /// Closes the skin tones first.
    fn back(&self, env: &mut Env, _: &Host) -> Result<()> {
        if self.close_panel(env)? {
            return Ok(());
        }
        self.app.act(env, &Action::Back, &Typed::default())
    }

    fn click(&self, env: &mut Env, host: &Host, id: jint, view: &View) -> Result<()> {
        match id {
            TONES => {
                let is_open = matches!(*self.panel.borrow(), Some(Panel::Tones));
                if is_open {
                    self.close_panel(env).map(drop)
                } else {
                    self.open_panel(env, host, Panel::Tones)
                }
            }
            FIRST_CHOICE.. => self.choose(env, (id - FIRST_CHOICE) as usize),
            FIRST_SECTION..FIRST_CHOICE => {
                let at = (id - FIRST_SECTION) as usize;
                let row = self.sections.borrow().get(at).map(|(_, row)| *row);
                match row {
                    Some(row) => {
                        let id = self.row_id(row);
                        self.list.hold_at(env, &host.style, id, Some(row))
                    }
                    None => Ok(()),
                }
            }
            FIRST_CELL..FIRST_SECTION => {
                let cell = self.emoji(env, view, id)?;
                self.touches.take();
                match cell {
                    Some(cell) => self.app.pick_emoji(env, &cell.text),
                    None => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }

    /// A long press on an emoji, or TalkBack's “Choose a skin tone”.
    fn hold(&self, env: &mut Env, host: &Host, view: &View) -> Result<bool> {
        let id = view.get_id(env)?;
        let Some(cell) = self.emoji(env, view, id)? else {
            return Ok(false);
        };
        let choices = self.app.picker(|picker| picker.choices(&cell));
        let choices = choices.unwrap_or_default();
        if choices.len() < 2 {
            return Ok(false);
        }
        self.touches.take();
        self.open_panel(env, host, Panel::Choices(choices))?;
        Ok(true)
    }

    /// Every touch on the list, before its rows get it. They get all of it.
    fn touched(
        &self,
        env: &mut Env,
        _: &Host,
        action: jint,
        (_, y): (jfloat, jfloat),
    ) -> Result<Goes> {
        self.touches.touched(env, &self.list, action, y)
    }

    fn text_changed(&self, env: &mut Env, _: &Host, text: String) -> Result<()> {
        self.app.find_emoji(env, &text)
    }

    fn rows(&self) -> usize {
        self.app
            .picker(|picker| picker.rows().len())
            .unwrap_or_default()
    }

    fn row_id(&self, position: usize) -> jlong {
        (self.round.get() << 32) | position as jlong
    }

    fn new_row<'local>(
        &self,
        env: &mut Env<'local>,
        host: &Host,
        _: &ViewGroup,
    ) -> Result<View<'local>> {
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let row = LinearLayout::new(env, context)?;
        row.set_orientation(env, VERTICAL)?;
        full_width(env, row.as_ref())?;
        let palette = style.palette;
        let heading = style.text(env, context, Size::Ui, palette.text_muted, &style.strong)?;
        style.pad(env, heading.as_ref(), 4, 2)?;
        let view: &View = heading.as_ref();
        view.set_accessibility_heading(env, true)?;
        add(env, &row, &heading, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        // The cells come when it is filled, because their number can change.
        let cells = LinearLayout::new(env, context)?;
        // Android would line up their letters. ☺️ has other ones than the rest, so all others would
        // stand a pixel lower, and be cut off there.
        cells.set_baseline_aligned(env, false)?;
        add(env, &row, &cells, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(row.into())
    }

    /// Sets everything each time, because a recycled row may have been of another kind.
    fn fill_row(&self, env: &mut Env, host: &Host, row: &View, at: usize) -> Result<()> {
        let found = self.app.picker(|picker| {
            let found = match picker.rows().get(at)? {
                Row::Heading(section) => (Some(section.name()), vec![]),
                Row::Cells(cells) => (None, picker.cells().get(cells.clone())?.to_vec()),
            };
            Some((found, picker.columns()))
        });
        let Some(((heading, cells), columns)) = found.flatten() else {
            return Ok(());
        };
        let parts = env.new_cast_local_ref::<ViewGroup>(row)?;
        put(env, &parts, HEADING, heading.unwrap_or_default())?;
        let view = parts.get_child_at(env, HEADING)?;
        show_if(env, &view, heading.is_some())?;
        let line = parts.get_child_at(env, CELLS)?;
        show_if(env, &line, heading.is_none())?;
        if heading.is_some() {
            return Ok(());
        }
        let line = env.cast_local::<LinearLayout>(line)?;
        let group: &ViewGroup = line.as_ref();
        let columns = columns as jint;
        for column in group.get_child_count(env)?..columns {
            let cell = self.new_cell(env, host, column)?;
            add(env, &line, &cell, 0, WRAP_CONTENT, 1.)?;
        }
        for column in 0..group.get_child_count(env)? {
            let view = group.get_child_at(env, column)?;
            let Some(cell) = cells.get(column as usize) else {
                // The last row can be short, and its cells are as wide as the others.
                if column < columns {
                    view.set_visibility(env, INVISIBLE)?;
                } else {
                    show_if(env, &view, false)?;
                }
                continue;
            };
            show_if(env, &view, true)?;
            put(env, group, column, &cell.text)?;
            name(env, &view, &cell.spoken())?;
            let tones = cell.emoji.has_tones().then_some("Choose a skin tone");
            describe(env, &view, "React", tones)?;
        }
        Ok(())
    }

    fn row_leaves(&self, env: &mut Env, id: jlong, row: &View) -> Result<()> {
        self.list.row_leaves(env, id, row)
    }

    fn scroll_state(&self, env: &mut Env, state: jint) -> Result<()> {
        let id = |at| self.row_id(at);
        self.touches.scroll_state(env, &self.list, state, id)?;
        self.list.scroll_state(env, state)
    }

    fn scrolled(&self, env: &mut Env) -> Result<()> {
        self.touches.scrolled();
        self.list.scrolled(env, false)?;
        self.list.soon(env)
    }

    fn laid_out(&self, env: &mut Env, host: &Host) -> Result<()> {
        let rows = self.rows();
        self.list
            .laid_out(env, &host.style, rows, |id| self.place(id))?;
        self.touches
            .laid_out(env, &self.list, |at| self.row_id(at))?;
        self.list.soon(env)
    }

    fn later(&self, env: &mut Env) -> Result<()> {
        self.list.ready();
        self.touches.later(env, &self.list, |at| self.row_id(at))?;
        self.fit(env)?;
        self.mark(env)
    }

    fn refresh(&self, env: &mut Env, host: &Host) -> Result<()> {
        if let Some(view) = self.app.view() {
            say_status(env, &self.status, view.status.as_deref())?;
        }
        // It closes by itself, such as when the message is deleted.
        let Some(new) = self.app.picker(Key::of) else {
            return Ok(());
        };
        let old = self.shown.replace(Some(new.clone()));
        if old.as_ref() == Some(&new) {
            return Ok(());
        }
        self.round.set(self.round.get() + 1);
        // Only whoever looks at them brings others, with a search, a skin tone or a turned phone.
        self.touches.begin_anew();
        self.list.changed(env)?;
        self.show_sections(env, host)?;
        let tone = new.tone.map_or("none".into(), tone_name);
        name(env, self.tones.as_ref(), &format!("Skin tone, {tone}"))?;
        let nothing = (new.cells == 0).then(|| self.app.picker(Picker::announcement));
        let nothing = nothing.flatten().flatten();
        set_text(env, &self.nothing, nothing.as_deref().unwrap_or_default())?;
        show_if(env, self.nothing.as_ref(), nothing.is_some())?;
        // What was found best comes first.
        if old.is_some_and(|old| old.query != new.query) {
            let first = self.row_id(0);
            self.list.hold_at(env, &host.style, first, Some(0))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_skin_tone_is_offered_with_its_name() {
        let tones = all_tones();
        let names: Vec<_> = tones.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(names[..2], ["No skin tone", "Light skin tone"]);
        assert_eq!(names[5], "Dark skin tone");
        assert_eq!(tones.len(), Tone::ALL.len() + 1);
        // Each is drawn differently.
        assert_eq!(tones[0].0, "✋");
        assert_eq!(tones[5].0, "✋🏿");
    }
}
