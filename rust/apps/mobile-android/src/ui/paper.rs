//! A screen on which someone writes a text that stays, while others may change the same one:
//! its fields, its buttons, and the rows below them. `aulora-screens` puts both texts together.
//! This says what each field has, and puts something else there only when it is told to.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use aulora_screens::{
    input::{Change, Fill},
    paper::{self, FORMATS, Paper, Typing},
    view::{self, Action, Row, Typed},
};
use aulora_tokens::{Size, space};
use aulora_ui_android::{Base, Goes, Host, Screen, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jfloat, jint},
};

use super::{
    FIRST_BUTTON,
    page::PageTouches,
    parts::{Buttons, Line, NAMES, Names},
    row::{self, Faces, Ids},
    say_status, status_line,
};
use crate::{android::*, app::App};

/// In front of the buttons for Markdown, because an Android keyboard has no key for them.
const UNDO: jint = 148;
const REDO: jint = 149;
/// The first of the buttons for Markdown.
const FIRST_FORMAT: jint = 150;
/// The names that are offered for the first field. Those for the next ones follow.
const FIRST_NAME: jint = 200;
/// The rows, and the buttons at their ends.
const FIRST_ROW: jint = 1_000;
const FIRST_MORE: jint = 1_000_000;

// What Android's own menu for a field calls the same: values of `android.R.id`.
const MENU_UNDO: jint = 0x0102_0032;
const MENU_REDO: jint = 0x0102_0033;

// Values of `InputType`.
const LINE: jint = 0x1 | 0x4000;
const LINES: jint = LINE | 0x2_0000;
const NUMBER: jint = 0x2;
/// The keyboard's action key closes it, and in landscape no editor covers the rest.
const ONE_LINE: jint = 0x1000_0000 | 0x0200_0000 | 6;
const SEVERAL_LINES: jint = 0x1000_0000 | 0x0200_0000;

/// Whose text it is, and which. It is only there because a screen may have none.
pub type At = Option<(u64, Paper)>;

struct Field {
    edit: Global<EditText<'static>>,
    /// In place of it when nobody may write any more. The text can still be copied.
    locked: Global<TextView<'static>>,
    is_locked: Cell<bool>,
    state: Line,
    theirs: Line,
    names: Names,
    /// What it had when that was said last. Nothing before it was filled.
    said: RefCell<Option<Typing>>,
}

impl Field {
    fn new(
        env: &mut Env,
        host: &Host,
        column: &LinearLayout,
        (at, field): (jint, &paper::Field),
        click: &ButtonListener,
    ) -> Result<Self> {
        let style = &host.style;
        let palette = style.palette;
        let context: &Context = host.activity.as_ref();
        // Above it, because the hint goes with the first letter. A screen reader has the hint.
        let label = style.text(env, context, Size::Ui, palette.text_muted, &style.strong)?;
        set_text(env, &label, field.label)?;
        hide(env, &label)?;
        add(env, column, &label, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let (input, options) = match (field.is_long, field.is_number) {
            (true, _) => (LINES, SEVERAL_LINES),
            (_, true) => (NUMBER, ONE_LINE),
            _ => (LINE, ONE_LINE),
        };
        let edit = style.field(env, context, field.label, "", input, options)?;
        add(env, column, &edit, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let locked = style.text(env, context, Size::Copy, palette.text, &style.body)?;
        locked.set_text_is_selectable(env, true)?;
        show_if(env, locked.as_ref(), false)?;
        add(env, column, &locked, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let names = Names::new(env, host, column, FIRST_NAME + at * NAMES, click)?;
        let state = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
        announce_changes(env, state.as_ref())?;
        add(env, column, &state, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let theirs = style.text(env, context, Size::Copy, palette.text, &style.body)?;
        theirs.set_text_is_selectable(env, true)?;
        let view: &View = theirs.as_ref();
        view.set_background_color(env, argb(palette.surface_1))?;
        style.pad(env, view, 3, 2)?;
        add(env, column, &theirs, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        style.gap_below(env, context, column)?;
        Ok(Self {
            edit: env.new_global_ref(&edit)?,
            locked: env.new_global_ref(&locked)?,
            is_locked: Cell::new(false),
            state: Line::new(env, &state)?,
            theirs: Line::new(env, &theirs)?,
            names,
            said: RefCell::new(None),
        })
    }

    fn typing(&self, env: &mut Env) -> Result<Typing> {
        let view: &TextView = self.edit.as_ref();
        let content = view.get_text(env)?;
        let text = to_string(env, &content)?;
        let content = env.cast_local::<Spannable>(content)?;
        // Android says -1 if there is no such word.
        let is_composing = BaseInputConnection::get_composing_span_start(env, &content)? >= 0;
        let (start, end) = (view.get_selection_start(env)?, view.get_selection_end(env)?);
        Ok(Typing {
            text,
            chosen: chosen(start, end),
            is_composing,
        })
    }

    /// With another text Android forgets what can be undone, so nobody can take away the words of
    /// somebody else with that.
    fn put(&self, env: &mut Env, fill: &Fill) -> Result<Typing> {
        set_text(env, self.edit.as_ref(), &fill.text)?;
        set_text(env, &self.locked, &fill.text)?;
        let end = units(&fill.text);
        // Whoever comes here first goes on at the end.
        let (from, to) = fill.chosen.as_ref().map_or((end, end), |chosen| {
            let place = |at: usize| jint::try_from(at).map_or(end, |at| at.min(end));
            (place(chosen.start), place(chosen.end))
        });
        self.edit.select(env, from, to)?;
        self.typing(env)
    }

    /// Takes back the last step, or makes it again. False if there was nothing to do.
    fn undo(&self, env: &mut Env, item: jint) -> Result<bool> {
        let view: &TextView = self.edit.as_ref();
        let before = text_of(env, view)?;
        // Android says yes to it either way.
        view.on_text_context_menu_item(env, item)?;
        Ok(text_of(env, view)? != before)
    }

    /// Changes a part of the text as if someone had typed it, so that Android can undo it.
    fn change(&self, env: &mut Env, change: &Change) -> Result<()> {
        let view: &TextView = self.edit.as_ref();
        let content = view.get_text(env)?;
        let content = env.cast_local::<Editable>(content)?;
        let with = env.new_string(&change.with)?;
        let place = |at: usize| jint::try_from(at).unwrap_or(jint::MAX);
        let (start, end) = (place(change.place.start), place(change.place.end));
        content.replace(env, start, end, &with)?;
        let end = units(&text_of(env, view)?);
        let from = place(change.chosen.start).min(end);
        self.edit
            .select(env, from, place(change.chosen.end).min(end))
    }

    /// Everything but the text itself. Its state is said in `elsewhere`, if there is such a line.
    fn show(
        &self,
        env: &mut Env,
        host: &Host,
        new: paper::Field,
        elsewhere: Option<&Line>,
    ) -> Result<()> {
        let palette = host.style.palette;
        if self.is_locked.replace(new.is_locked) != new.is_locked {
            if new.is_locked {
                // What somebody has typed is only in the other one so far.
                let text = text_of(env, self.edit.as_ref())?;
                set_text(env, &self.locked, &text)?;
            }
            show_if(env, self.edit.as_ref(), !new.is_locked)?;
            show_if(env, self.locked.as_ref(), new.is_locked)?;
        }
        let line = elsewhere.unwrap_or(&self.state);
        if let Some((_, needs)) = &new.state {
            let color = if *needs {
                palette.danger
            } else {
                palette.text_muted
            };
            line.view().set_text_color(env, argb(color))?;
        }
        let state = new.state.as_ref().map(|(words, _)| words.as_str());
        line.say(env, state)?;
        if elsewhere.is_some() {
            self.state.say(env, None)?;
        }
        self.theirs.say(env, new.theirs.as_deref())?;
        self.names
            .show(env, self.edit.as_ref(), new.offers)
            .map(drop)
    }
}

/// The state of a long text in the last field, below everything that scrolls. Such a text pushes
/// whatever is below it out of view, and nobody would see that it isn't saved, also once nobody
/// may write there any more. It keeps its place while there is nothing to say, so that the text
/// doesn't move under the first letter.
struct Saved {
    place: Global<LinearLayout<'static>>,
    line: Line,
    /// How much of the screen it takes. The sentence can need several lines.
    height: Cell<jint>,
}

impl Saved {
    fn new(env: &mut Env, host: &Host, root: &LinearLayout) -> Result<Self> {
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let place = LinearLayout::new(env, context)?;
        place.set_orientation(env, VERTICAL)?;
        let color = style.palette.text_muted;
        let text = style.text(env, context, Size::Ui, color, &style.body)?;
        let view: &View = text.as_ref();
        style.pad(env, view, 4, 1)?;
        announce_changes(env, view)?;
        let least = text.get_line_height(env)? + 2 * style.px(space(1));
        let own: &View = place.as_ref();
        own.set_minimum_height(env, least)?;
        add(env, &place, &text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        add(env, root, &place, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            place: env.new_global_ref(&place)?,
            line: Line::new(env, &text)?,
            height: Cell::new(least),
        })
    }

    /// Whether it takes more or less room than before.
    fn measure(&self, env: &mut Env) -> Result<bool> {
        let view: &View = self.place.as_ref();
        let height = view.get_height(env)?;
        Ok(self.height.replace(height) != height)
    }
}

/// "Undo", "Redo" and the buttons for Markdown, in one line that scrolls sideways.
fn new_formats<'local>(
    env: &mut Env<'local>,
    host: &Host,
    click: &ButtonListener,
) -> Result<HorizontalScrollView<'local>> {
    let context: &Context = host.activity.as_ref();
    let scroll = HorizontalScrollView::new(env, context)?;
    let line = LinearLayout::new(env, context)?;
    let formats = FORMATS.iter().map(|(_, label)| *label);
    let formats = (FIRST_FORMAT..).zip(formats);
    for (id, label) in [(UNDO, "Undo"), (REDO, "Redo")].into_iter().chain(formats) {
        let button = host.style.button(env, context, id, label, None, click)?;
        add(env, &line, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
    }
    let layout = LayoutParams::new(env, WRAP_CONTENT, WRAP_CONTENT)?;
    let group: &ViewGroup = scroll.as_ref();
    let child: &View = line.as_ref();
    group.add_view(env, child, &layout)?;
    show_if(env, scroll.as_ref(), false)?;
    Ok(scroll)
}

/// What is selected, in the order of the text. There is nothing before Android has a caret.
fn chosen(start: jint, end: jint) -> Range<usize> {
    let place = |at: jint| usize::try_from(at).unwrap_or_default();
    place(start.min(end))..place(start.max(end))
}

pub struct PaperScreen {
    app: Rc<App>,
    at: At,
    number: jint,
    base: Base,
    status: Global<TextView<'static>>,
    fields: Vec<Field>,
    buttons: Buttons,
    /// Only if the last field is for a long text, which never changes.
    saved: Option<Saved>,
    /// For Markdown in the last field, right above the keyboard.
    formats: Global<HorizontalScrollView<'static>>,
    has_formats: Cell<bool>,
    /// Below the fields, and in the same scroll. They aren't recycled, so that nothing takes a
    /// field away from under the keyboard.
    column: Global<LinearLayout<'static>>,
    rows: RefCell<Vec<Row>>,
    /// There are as many as there ever were rows.
    views: RefCell<Vec<Global<View<'static>>>>,
    faces: Faces,
    touches: PageTouches,
    /// Someone has just opened it, and wasn't sent into a field yet.
    is_new: Cell<bool>,
    /// The field to go to, once the window can open the keyboard.
    goes_to: Cell<Option<usize>>,
}

impl PaperScreen {
    pub fn new(
        env: &mut Env,
        host: &Host,
        app: Rc<App>,
        view: &view::View,
        number: jint,
    ) -> Result<Self> {
        let shape = &view.shape;
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let heading = Heading {
            title: &shape.title,
            note: None,
            goes_back: shape.goes_back,
        };
        let frame = Frame::new(env, host, number, &heading, style.palette.bg)?;
        let all = LinearLayout::new(env, context)?;
        all.set_orientation(env, VERTICAL)?;
        let written = LinearLayout::new(env, context)?;
        written.set_orientation(env, VERTICAL)?;
        style.pad(env, written.as_ref(), 4, 2)?;
        add(env, &all, &written, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let touches = PageTouches::on(env, host, number, (&frame.root, &all), &written)?;
        let status = status_line(env, host)?;
        style.pad(env, status.as_ref(), 0, 2)?;
        add(env, &written, &status, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        // These fields are empty, whatever others had before a rotation.
        app.page_is_new(&shape.paper);
        let page = app.page(env, &shape.paper)?.unwrap_or_default();
        let mut fields = Vec::new();
        for (at, field) in (0..).zip(&page.fields) {
            fields.push(Field::new(env, host, &written, (at, field), &frame.click)?);
        }
        let buttons = Buttons::new(env, host, number, &written, (FIRST_BUTTON, true))?;

        let column = LinearLayout::new(env, context)?;
        column.set_orientation(env, VERTICAL)?;
        add(env, &all, &column, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let is_long = page.fields.last().is_some_and(|field| field.is_long);
        let saved = if is_long {
            Some(Saved::new(env, host, &frame.root)?)
        } else {
            None
        };
        let formats = new_formats(env, host, &frame.click)?;
        add(env, &frame.root, &formats, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            app,
            at: shape.paper.clone(),
            number,
            status: env.new_global_ref(&status)?,
            fields,
            buttons,
            saved,
            formats: env.new_global_ref(&formats)?,
            has_formats: Cell::new(false),
            column: env.new_global_ref(&column)?,
            rows: RefCell::default(),
            views: RefCell::default(),
            faces: Faces::default(),
            touches,
            is_new: Cell::new(true),
            goes_to: Cell::new(None),
            base: Base::new(env, frame)?,
        })
    }

    /// Says what has changed in the fields since the last time.
    fn tell(&self, env: &mut Env) -> Result<()> {
        for (at, field) in self.fields.iter().enumerate() {
            // An empty field that waits for its text would delete it for everybody.
            let Some(was) = field.said.borrow().clone() else {
                continue;
            };
            let now = field.typing(env)?;
            if was == now {
                continue;
            }
            field.said.replace(Some(now.clone()));
            if was.text == now.text && was.is_composing == now.is_composing {
                self.app.chose(&self.at, at, now.chosen);
            } else {
                self.app.wrote(env, &self.at, at, now)?;
            }
        }
        Ok(())
    }

    /// The field that someone is in.
    fn focused(&self, env: &mut Env) -> Result<Option<usize>> {
        for (at, field) in self.fields.iter().enumerate() {
            let view: &View = field.edit.as_ref();
            if view.is_focused(env)? {
                return Ok(Some(at));
            }
        }
        Ok(None)
    }

    /// Goes to the end of this field and opens the keyboard. Whoever has gone to a field by
    /// themselves meanwhile stays there.
    fn go_to(&self, env: &mut Env, at: usize) -> Result<()> {
        let Some(field) = self.fields.get(at) else {
            return Ok(());
        };
        if self.focused(env)?.is_some() {
            return Ok(());
        }
        let view: &View = field.edit.as_ref();
        view.request_focus(env)?;
        let end = units(&text_of(env, field.edit.as_ref())?);
        field.edit.set_selection(env, end)?;
        let context = view.get_context(env)?;
        show_keyboard(env, &context, view)
    }

    /// The caret and the word that is being composed come after the text, so this waits for
    /// them.
    fn soon(&self, env: &mut Env) -> Result<()> {
        self.touches.soon(env)
    }

    fn show_rows(&self, env: &mut Env, host: &Host, new: Vec<Row>) -> Result<()> {
        while self.views.borrow().len() < new.len() {
            let at = self.views.borrow().len() as jint;
            let ids = Ids {
                row: FIRST_ROW + at,
                more: FIRST_MORE + at,
            };
            let view = row::build(env, host, self.number, ids)?;
            add(env, &self.column, &view, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            let view = env.new_global_ref(&view)?;
            self.views.borrow_mut().push(view);
        }
        let old = self.rows.replace(new.clone());
        for (at, view) in self.views.borrow().iter().enumerate() {
            let row = new.get(at);
            if row == old.get(at) {
                continue;
            }
            show_if(env, view, row.is_some())?;
            // Several rows can be alike, but none has the place of another.
            let id = at as i64;
            match row {
                Some(row) => {
                    let content = (&**view, id, row);
                    row::fill(env, host, &self.app, self.number, content, &self.faces)?;
                }
                None => self.faces.forget(id),
            }
        }
        Ok(())
    }

    /// In the last field, like the buttons beside it.
    fn undo(&self, env: &mut Env, again: bool) -> Result<()> {
        let Some(field) = self.fields.last() else {
            return Ok(());
        };
        // Whoever keeps the text hears of what was typed before that.
        self.tell(env)?;
        let (item, nothing) = if again {
            (MENU_REDO, "There is nothing to do again")
        } else {
            (MENU_UNDO, "There is nothing to undo")
        };
        if field.undo(env, item)? {
            return self.tell(env);
        }
        say(env, field.edit.as_ref(), nothing)
    }

    fn mark(&self, env: &mut Env, at: jint) -> Result<()> {
        let found = usize::try_from(at).ok().and_then(|at| FORMATS.get(at));
        let last = self.fields.len().checked_sub(1);
        let (Some((format, _)), Some(last)) = (found, last) else {
            return Ok(());
        };
        // It goes around what is selected now.
        self.tell(env)?;
        let Some(change) = self.app.mark(&self.at, last, *format) else {
            return Ok(());
        };
        self.fields[last].change(env, &change)?;
        self.tell(env)
    }

    fn row(&self, at: jint) -> Option<Row> {
        let at = usize::try_from(at).ok()?;
        self.rows.borrow().get(at).cloned()
    }

    /// What the row or the button with this name does, wherever it is now.
    fn named(&self, env: &mut Env, name: i64, is_more: bool) -> Result<Option<Action>> {
        let row = {
            let rows = self.rows.borrow();
            rows.iter().find(|row| row.id == name).cloned()
        };
        match row {
            Some(row) if is_more => Ok(row.more),
            Some(row) => Ok(row.tap.map(|(action, _)| action)),
            None => self.buttons.named(env, name, self.touches.across()),
        }
    }

    fn act(&self, env: &mut Env, action: &Action) -> Result<()> {
        // What was typed last belongs to it.
        self.tell(env)?;
        self.app.act(env, action, &Typed::default())
    }
}

impl Screen for PaperScreen {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    fn base(&self) -> Option<&Base> {
        Some(&self.base)
    }

    fn line_pressed(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.open_call(env)
    }

    /// The field that someone writes in, and its state and the buttons below it.
    fn room(&self, style: &Style) -> jint {
        let formats = if self.has_formats.get() {
            style.px(TARGET)
        } else {
            0
        };
        let saved = self.saved.as_ref().map_or(0, |saved| saved.height.get());
        style.bar() + saved + formats
    }

    fn laid_out(&self, env: &mut Env, _: &Host) -> Result<()> {
        if let Some(saved) = &self.saved
            && saved.measure(env)?
        {
            self.base.root.request_apply_insets(env)?;
        }
        let rows = self.rows.borrow();
        let views = self.views.borrow();
        let views = views.iter().map(|view| &**view);
        let rows = rows.iter().map(|row| row.id).zip(views);
        let column: &View = self.column.as_ref();
        self.touches
            .laid_out(env, &self.buttons, Some(column), rows)
    }

    fn touched(
        &self,
        env: &mut Env,
        _: &Host,
        action: jint,
        place: (jfloat, jfloat),
    ) -> Result<Goes> {
        self.touches.touched(env, action, place)
    }

    fn page_scrolled(&self, _: &mut Env, by: jint) -> Result<()> {
        self.touches.scrolled(by);
        Ok(())
    }

    fn fill(&self, env: &mut Env, host: &Host) -> Result<()> {
        for field in &self.fields {
            let listener = SearchListener::new(env, host.id, self.number)?;
            let text: &TextView = field.edit.as_ref();
            text.add_text_changed_listener(env, &listener)?;
        }
        // Before the texts come, because the focus moves the caret.
        if let Some((at, keyboard)) = self.app.take_field(&self.at) {
            self.is_new.set(false);
            if let Some(field) = at.and_then(|at| self.fields.get(at)) {
                let view: &View = field.edit.as_ref();
                view.request_focus(env)?;
                host.open_keyboard_at_start(env, keyboard)?;
            }
        }
        self.refresh(env, host)
    }

    fn collect(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.tell(env)?;
        let focused = self.focused(env)?;
        self.app.leave_field(&self.at, focused, host.has_keyboard());
        Ok(())
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        let told = self.tell(env);
        self.touches.close(env)?;
        self.base.close(env, host)?;
        told
    }

    fn back(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.act(env, &Action::Back)
    }

    fn click(&self, env: &mut Env, _: &Host, id: jint, _: &View) -> Result<()> {
        // What is below the page doesn't move with it.
        match id {
            UNDO | REDO => return self.undo(env, id == REDO),
            FIRST_FORMAT..FIRST_NAME => return self.mark(env, id - FIRST_FORMAT),
            _ => {}
        }
        let is_name = (FIRST_NAME..FIRST_ROW).contains(&id);
        if let Some(name) = self.touches.take(is_name) {
            return match self.named(env, name, id >= FIRST_MORE)? {
                Some(action) => self.act(env, &action),
                None => Ok(()),
            };
        }
        let action = match id {
            FIRST_MORE.. => self.row(id - FIRST_MORE).and_then(|row| row.more),
            FIRST_ROW..FIRST_MORE => {
                let row = self.row(id - FIRST_ROW);
                row.and_then(|row| row.tap).map(|(action, _)| action)
            }
            FIRST_NAME..FIRST_ROW => {
                let place = id - FIRST_NAME;
                let at = usize::try_from(place / NAMES).unwrap_or_default();
                let nth = usize::try_from(place % NAMES).unwrap_or_default();
                let field = self.fields.get(at);
                let Some(name) = field.and_then(|field| field.names.name(nth)) else {
                    return Ok(());
                };
                self.tell(env)?;
                return self.app.take_offer(env, &self.at, at, &name);
            }
            _ => self.buttons.action(id),
        };
        match action {
            Some(action) => self.act(env, &action),
            None => Ok(()),
        }
    }

    fn hold(&self, env: &mut Env, _: &Host, view: &View) -> Result<bool> {
        let hit = self.row(view.get_id(env)? - FIRST_ROW);
        let row = self.touches.meant().row(hit.as_ref(), &self.rows.borrow());
        match row.and_then(|row| row.more) {
            Some(action) => {
                self.touches.take(false);
                self.act(env, &action).map(|()| true)
            }
            None => Ok(false),
        }
    }

    fn text_changed(&self, env: &mut Env, _: &Host, _: String) -> Result<()> {
        self.soon(env)
    }

    fn later(&self, env: &mut Env) -> Result<()> {
        let is_free = self.touches.later(env)?;
        if let Some(at) = self.goes_to.take() {
            self.go_to(env, at)?;
        }
        self.tell(env)?;
        self.app.load_pictures(env)?;
        if is_free {
            Host::refresh_all(env)?;
        }
        Ok(())
    }

    fn refresh(&self, env: &mut Env, host: &Host) -> Result<()> {
        // Others may only change a text of which everything is known.
        self.tell(env)?;
        let Some(page) = self.app.page(env, &self.at)? else {
            return Ok(());
        };
        for (at, (field, new)) in self.fields.iter().zip(&page.fields).enumerate() {
            if let Some(fill) = &new.fill {
                let now = field.put(env, fill)?;
                field.said.replace(Some(now.clone()));
                // That draws everything again, with a newer page.
                return self.app.wrote(env, &self.at, at, now);
            }
        }
        let last = page.fields.len();
        for (nth, (field, new)) in (1..).zip(self.fields.iter().zip(page.fields)) {
            let saved = self.saved.as_ref().filter(|_| nth == last);
            let elsewhere = saved.map(|saved| &saved.line);
            field.show(env, host, new, elsewhere)?;
        }
        // It can come later than the page, such as while a note is loading.
        if page.starts_in.is_some() && self.is_new.replace(false) {
            self.goes_to.set(page.starts_in);
        }
        // They stay for a finger, and the fields go on.
        let holds = self.touches.holds();
        if !holds {
            self.buttons.show(env, host, &page.buttons)?;
        }
        if self.has_formats.replace(page.has_marks) != page.has_marks {
            show_if(env, self.formats.as_ref(), page.has_marks)?;
            self.base.root.request_apply_insets(env)?;
        }
        let Some(view) = self.app.view() else {
            return Ok(());
        };
        say_status(env, &self.status, view.status.as_deref())?;
        self.buttons.wait(env, view.busy)?;
        if !holds {
            self.show_rows(env, host, view.rows)?;
        }
        self.faces.arrive(env, &self.app)?;
        self.soon(env)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_is_in_the_order_of_the_text() {
        assert_eq!(chosen(2, 5), 2..5);
        // Someone dragged from the end to the start.
        assert_eq!(chosen(5, 2), 2..5);
        assert_eq!(chosen(-1, -1), 0..0);
    }
}
