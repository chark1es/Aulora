//! The messages of a conversation or a thread, with the field below them.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use aulora_screens::{
    chat::{Does, Hint, Key, Room, Said, State, Text},
    files::{self, Going},
    naming::Offer,
    pictures::Key as Wanted,
    text,
    view::{self, Action, Typed},
};
use aulora_tokens::{Color, Palette, Size};
use aulora_ui_android::{Base, Host, Screen, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use super::written;
use crate::{android::*, app::App};

const ROW: jint = 99;
const SEND_BUTTON: jint = 100;
const CANCEL_BUTTON: jint = 101;
const ATTACH_BUTTON: jint = 102;
/// The first of the names that are offered. The others follow in their order.
const FIRST_NAME: jint = 200;
/// As many as there ever are.
const NAMES: jint = 8;
/// The buttons that take a file out, and those that try it again.
const FIRST_FILE: jint = 300;
const FIRST_RETRY: jint = 400;
/// Those that send a file although it says where it was taken.
const FIRST_ANSWER: jint = 500;

/// Text, several lines, capital letters at the start of a sentence.
const MESSAGE_INPUT: jint = 0x1 | 0x2_0000 | 0x4000;
/// Keep the list visible in landscape: no full-screen editor.
const IME_OPTIONS: jint = 0x1000_0000 | 0x0200_0000;
/// Ten messages, so that nothing of a long text is lost before someone has split it.
const FIELD: jint = 40_000;
/// Rows from the start of the list at which older ones are loaded.
const NEAR: usize = 10;

// The parts of a row, from the top.
const DAY: jint = 0;
const NEW: jint = 1;
const HEAD: jint = 2;
const QUOTE: jint = 3;
const BODY: jint = 4;
const PICTURE: jint = 5;
const FILES: jint = 6;
const NOTES: jint = 7;
const STATE: jint = 8;

/// The longest side of a picture among the messages, in dp.
const PREVIEW: f32 = 240.;

/// A line that takes no room while it has nothing to say. Setting the same text again would
/// lay out the whole screen, and have it read out again.
struct Line {
    view: Global<TextView<'static>>,
    text: RefCell<Option<String>>,
}

impl Line {
    fn new(env: &mut Env, view: &TextView) -> Result<Self> {
        show_if(env, view.as_ref(), false)?;
        Ok(Self {
            view: env.new_global_ref(view)?,
            text: RefCell::new(None),
        })
    }

    /// Whether that was new.
    fn say(&self, env: &mut Env, text: Option<&str>) -> Result<bool> {
        if self.text.borrow().as_deref() == text {
            return Ok(false);
        }
        self.text.replace(text.map(str::to_owned));
        if let Some(text) = text {
            set_text(env, &self.view, text)?;
        }
        show_if(env, self.view.as_ref(), text.is_some())?;
        Ok(true)
    }

    fn is_shown(&self) -> bool {
        self.text.borrow().is_some()
    }
}

/// A file above the field.
struct FileLine {
    /// All of it, with the question below.
    whole: Global<LinearLayout<'static>>,
    text: Global<TextView<'static>>,
    retry: Global<Button<'static>>,
    remove: Global<Button<'static>>,
    /// What someone has to answer before the file leaves, with both answers.
    question: Global<LinearLayout<'static>>,
    question_text: Global<TextView<'static>>,
    send: Global<Button<'static>>,
    give_up: Global<Button<'static>>,
}

pub struct Talk {
    app: Rc<App>,
    room: Room,
    number: jint,
    base: Base,
    list: List,
    status: Line,
    typing: Line,
    problem: Line,
    /// Why nobody can write here, in place of the field.
    refusal: Line,
    /// The field with everything around it.
    composer: Global<LinearLayout<'static>>,
    /// What the text is for, with a button that gives it up.
    cue: Global<LinearLayout<'static>>,
    cue_text: Line,
    /// Names for what someone is typing, in one line that scrolls sideways.
    names: Global<HorizontalScrollView<'static>>,
    name_buttons: Vec<Global<Button<'static>>>,
    offers: RefCell<Vec<Offer>>,
    /// What goes with the message. There are as many lines as there ever were files.
    files: RefCell<Vec<Going>>,
    file_lines: RefCell<Vec<FileLine>>,
    file_list: Global<LinearLayout<'static>>,
    /// Around them. Many scroll in here, so that the field stays in view.
    file_scroll: Global<ScrollView<'static>>,
    file_height: Cell<jint>,
    attach: Global<Button<'static>>,
    may_attach: Cell<bool>,
    /// Rows whose picture isn't there yet, by their IDs.
    pictures: RefCell<HashMap<jlong, (Wanted, Global<ImageView<'static>>)>>,
    /// Where the caret was, as it was said.
    caret: Cell<Option<jint>>,
    field: Global<EditText<'static>>,
    button: Global<Button<'static>>,
    is_edit: Cell<bool>,
    /// Whether the button does anything, as it is shown.
    can_send: Cell<bool>,
    /// What the list shows now. It asks for one row at a time.
    keys: RefCell<Vec<Key>>,
    /// Newer messages exist that aren't in the list, so its end isn't where new ones come.
    behind: Cell<bool>,
    /// The last row whose end was in view, as it was said.
    looked: Cell<Option<Option<jlong>>>,
    /// Someone wants to write, once the window can open the keyboard.
    writes: Cell<bool>,
}

impl Talk {
    pub fn new(
        env: &mut Env,
        host: &Host,
        app: Rc<App>,
        view: &view::View,
        room: &Room,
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
        let frame = Frame::new(env, host, number, &heading, palette.chat)?;
        let line = |env: &mut Env, column: &LinearLayout, color: Color| -> Result<Line> {
            let text = style.text(env, context, Size::Ui, color, &style.body)?;
            style.pad(env, text.as_ref(), 4, 1)?;
            announce_changes(env, text.as_ref())?;
            add(env, column, &text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            Line::new(env, &text)
        };
        let status = line(env, &frame.root, palette.accent_text)?;
        let list = List::new(env, host, number, &frame.root, "Messages", true)?;
        let typing = line(env, &frame.root, palette.text_muted)?;
        let refusal = line(env, &frame.root, palette.text_muted)?;

        let composer = LinearLayout::new(env, context)?;
        composer.set_orientation(env, VERTICAL)?;
        let problem = line(env, &composer, palette.danger)?;
        let cue = LinearLayout::new(env, context)?;
        cue.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
        let bar: &View = cue.as_ref();
        bar.set_background_color(env, argb(palette.accent_soft))?;
        style.pad(env, bar, 2, 0)?;
        let cue_text = style.text(env, context, Size::Ui, palette.text, &style.body)?;
        style.pad(env, cue_text.as_ref(), 2, 1)?;
        cue_text.set_max_lines(env, 2)?;
        let end = TruncateAt::end(env)?;
        cue_text.set_ellipsize(env, &end)?;
        announce_changes(env, cue_text.as_ref())?;
        add(env, &cue, &cue_text, 0, WRAP_CONTENT, 1.)?;
        let cancel = style.button(env, context, CANCEL_BUTTON, "Cancel", None, &frame.click)?;
        add(env, &cue, &cancel, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        show_if(env, cue.as_ref(), false)?;
        add(env, &composer, &cue, MATCH_PARENT, WRAP_CONTENT, 0.)?;

        let file_list = LinearLayout::new(env, context)?;
        file_list.set_orientation(env, VERTICAL)?;
        let file_scroll = ScrollView::new(env, context)?;
        let layout = LayoutParams::new(env, MATCH_PARENT, WRAP_CONTENT)?;
        let group: &ViewGroup = file_scroll.as_ref();
        let child: &View = file_list.as_ref();
        group.add_view(env, child, &layout)?;
        add(env, &composer, &file_scroll, MATCH_PARENT, 0, 0.)?;

        let names = HorizontalScrollView::new(env, context)?;
        let line_of_names = LinearLayout::new(env, context)?;
        let mut name_buttons = Vec::new();
        for id in (FIRST_NAME..).take(NAMES as usize) {
            let button = style.button(env, context, id, "", None, &frame.click)?;
            show_if(env, button.as_ref(), false)?;
            add(env, &line_of_names, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
            name_buttons.push(env.new_global_ref(&button)?);
        }
        let layout = LayoutParams::new(env, WRAP_CONTENT, WRAP_CONTENT)?;
        let group: &ViewGroup = names.as_ref();
        let child: &View = line_of_names.as_ref();
        group.add_view(env, child, &layout)?;
        show_if(env, names.as_ref(), false)?;
        add(env, &composer, &names, MATCH_PARENT, WRAP_CONTENT, 0.)?;

        let bar = LinearLayout::new(env, context)?;
        bar.set_gravity(env, GRAVITY_BOTTOM)?;
        // Android would line up the button with the first line of the text, and cut it off.
        bar.set_baseline_aligned(env, false)?;
        style.pad(env, bar.as_ref(), 2, 1)?;
        let attach = style.button(env, context, ATTACH_BUTTON, "+", None, &frame.click)?;
        name(env, attach.as_ref(), "Add files")?;
        show_if(env, attach.as_ref(), false)?;
        add(env, &bar, &attach, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        let field = style.field(env, context, "Message", "", MESSAGE_INPUT, IME_OPTIONS)?;
        limit(env, field.as_ref(), FIELD)?;
        let text: &TextView = field.as_ref();
        text.set_max_lines(env, 5)?;
        add(env, &bar, &field, 0, WRAP_CONTENT, 1.)?;
        style.gap(env, context, &bar)?;
        let fill = Some(palette.accent);
        let button = style.button(env, context, SEND_BUTTON, "Send", fill, &frame.click)?;
        add(env, &bar, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        add(env, &composer, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        add(env, &frame.root, &composer, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            app,
            room: room.clone(),
            number,
            list,
            status,
            typing,
            problem,
            refusal,
            composer: env.new_global_ref(&composer)?,
            cue: env.new_global_ref(&cue)?,
            cue_text: Line::new(env, &cue_text)?,
            names: env.new_global_ref(&names)?,
            name_buttons,
            offers: RefCell::default(),
            files: RefCell::default(),
            file_lines: RefCell::default(),
            file_list: env.new_global_ref(&file_list)?,
            file_scroll: env.new_global_ref(&file_scroll)?,
            file_height: Cell::new(0),
            attach: env.new_global_ref(&attach)?,
            may_attach: Cell::new(false),
            pictures: RefCell::default(),
            caret: Cell::new(None),
            field: env.new_global_ref(&field)?,
            button: env.new_global_ref(&button)?,
            is_edit: Cell::new(false),
            can_send: Cell::new(true),
            keys: RefCell::default(),
            behind: Cell::new(false),
            looked: Cell::new(None),
            writes: Cell::new(false),
            base: Base::new(env, frame)?,
        })
    }

    fn position(&self, id: jlong) -> Option<usize> {
        self.keys.borrow().iter().position(|(own, _)| *own == id)
    }

    /// The message in a row. Asked at once, because the list reuses its rows for others.
    fn said(&self, env: &mut Env, view: &View) -> Result<Option<Said>> {
        let position = self.list.position(env, view)?;
        Ok(position.and_then(|position| self.app.said(&self.room, position)))
    }

    fn file(&self, at: jint) -> Option<u64> {
        let at = usize::try_from(at).ok()?;
        self.files.borrow().get(at).map(|file| file.file)
    }

    fn does(&self, env: &mut Env, said: &Said, does: Does) -> Result<()> {
        let action = Action::Message(self.room.clone(), said.message.clone(), does);
        self.app.act(env, &action, &Typed::default())
    }

    /// Where someone was, or the first unread message, or the end.
    fn begin(&self, env: &mut Env, host: &Host) -> Result<()> {
        let place = self.app.place(&self.room);
        let place = place.and_then(|(id, above)| Some((id, above, self.position(id)?)));
        match place {
            Some((id, above, position)) if above > 0. => {
                let place = (id, above);
                self.list
                    .hold_inside(env, &host.style, place, Some(position))
            }
            Some((id, _, position)) => self.list.hold_at(env, &host.style, id, Some(position)),
            None => self.list.follow_end(env, self.rows()),
        }
    }

    fn show_rows(&self, env: &mut Env, host: &Host, new: Vec<Key>) -> Result<bool> {
        let was_at_end = self.list.reading(env)?.is_none();
        let was_behind = self.behind.replace(self.app.has_newer(&self.room));
        // Not while it is borrowed, because the list asks for its rows again.
        let old = self.keys.replace(new.clone());
        if old == new {
            return Ok(false);
        }
        self.list.update(env, &old, &new)?;
        if old.is_empty() {
            self.begin(env, host)?;
        } else if was_at_end && !was_behind {
            self.list.follow_end(env, new.len())?;
        }
        Ok(true)
    }

    /// Whether that takes more or less room than before.
    fn offer(&self, env: &mut Env, new: Vec<Offer>) -> Result<bool> {
        if *self.offers.borrow() == new {
            return Ok(false);
        }
        for (at, button) in self.name_buttons.iter().enumerate() {
            let offer = new.get(at);
            if let Some(offer) = offer {
                set_text(env, button.as_ref(), &offer.name)?;
                name(
                    env,
                    button.as_ref(),
                    &format!("{}, {}", offer.name, offer.kind),
                )?;
            }
            show_if(env, button.as_ref(), offer.is_some())?;
        }
        let was_empty = self.offers.borrow().is_empty();
        show_if(env, self.names.as_ref(), !new.is_empty())?;
        if let Some(best) = new.first().filter(|_| was_empty) {
            // Someone who can't see them has to know that they are there.
            let count = new.len();
            let field: &View = self.field.as_ref();
            say(
                env,
                field,
                &format!("{count} names above the field, first {}", best.name),
            )?;
        }
        let changed = was_empty != new.is_empty();
        self.offers.replace(new);
        Ok(changed)
    }

    /// Whether that takes more or less room than before. The lines stay, so that a screen
    /// reader keeps its place while a file is being sent.
    fn show_files(&self, env: &mut Env, host: &Host, new: Vec<Going>) -> Result<bool> {
        if *self.files.borrow() == new {
            return Ok(false);
        }
        while self.file_lines.borrow().len() < new.len() {
            let at = self.file_lines.borrow().len() as jint;
            let line = self.file_line(env, host, at)?;
            self.file_lines.borrow_mut().push(line);
        }
        let palette = host.style.palette;
        for (at, line) in self.file_lines.borrow().iter().enumerate() {
            let file = new.get(at);
            show_if(env, line.whole.as_ref(), file.is_some())?;
            let Some(file) = file else { continue };
            if self.files.borrow().get(at) == Some(file) {
                continue;
            }
            set_text(env, &line.text, &format!("{} · {}", file.name, file.detail))?;
            let color = if file.is_stuck {
                palette.danger
            } else {
                palette.text
            };
            line.text.set_text_color(env, argb(color))?;
            show_if(env, line.retry.as_ref(), file.can_retry)?;
            let words = format!("Try {} again", file.name);
            name(env, line.retry.as_ref(), &words)?;
            let words = format!("Remove {}", file.name);
            name(env, line.remove.as_ref(), &words)?;
            // Beside a question, taking it out is one of the answers.
            show_if(env, line.remove.as_ref(), file.question.is_none())?;
            show_if(env, line.question.as_ref(), file.question.is_some())?;
            if let Some(question) = file.question {
                set_text(env, &line.question_text, question)?;
                name(env, line.give_up.as_ref(), &words)?;
                let words = format!("{}: {}", files::SEND, file.name);
                name(env, line.send.as_ref(), &words)?;
            }
        }
        self.files.replace(new);
        self.fit_files(env, host)
    }

    /// Gives the files as much room as they need, and never more than a few lines. Whether that
    /// is another height than before.
    fn fit_files(&self, env: &mut Env, host: &Host) -> Result<bool> {
        // The half line shows that there is more below.
        const MOST: f32 = 3.5;
        // Up to three lines of text, and the answers.
        const QUESTION: f32 = 2.5;
        let line = |file: &Going| {
            if file.question.is_some() {
                1. + QUESTION
            } else {
                1.
            }
        };
        let lines: f32 = self.files.borrow().iter().map(line).sum();
        let height = host.style.px(TARGET * lines.min(MOST));
        if self.file_height.replace(height) == height {
            return Ok(false);
        }
        let layout = LinearLayoutParams::new(env, MATCH_PARENT, height, 0.)?;
        let scroll: &View = self.file_scroll.as_ref();
        scroll.set_layout_params(env, &layout)?;
        Ok(true)
    }

    /// The first picture of a message, in a place that has the right size at once.
    fn show_picture(
        &self,
        env: &mut Env,
        host: &Host,
        row: &ViewGroup,
        (id, said): (jlong, &Said),
    ) -> Result<()> {
        self.pictures.borrow_mut().remove(&id);
        let view = row.get_child_at(env, PICTURE)?;
        let view = env.cast_local::<ImageView>(view)?;
        let first = said
            .files
            .iter()
            .find_map(|file| Some((file, file.preview?)));
        show_if(env, view.as_ref(), first.is_some())?;
        let Some((file, variant)) = first else {
            return view.set_image_bitmap(env, Bitmap::null());
        };
        let most = host.style.px(PREVIEW) as f32;
        let least = host.style.px(TARGET) as f32;
        // The second is for one that nobody has measured.
        let shape = file.shape.unwrap_or((4000, 3000));
        let (width, height) = files::fit(shape, most, most, least);
        let layout = LinearLayoutParams::new(env, width as jint, height as jint, 0.)?;
        let own: &View = view.as_ref();
        own.set_layout_params(env, &layout)?;
        let wanted = Wanted {
            account: self.room.account,
            file: file.id.clone(),
            variant,
            side: most as jint,
        };
        if let Some(picture) = self.app.picture(&wanted) {
            return view.set_image_bitmap(env, &**picture);
        }
        view.set_image_bitmap(env, Bitmap::null())?;
        let view = env.new_global_ref(&view)?;
        self.pictures.borrow_mut().insert(id, (wanted, view));
        Ok(())
    }

    /// Pictures that have come since their rows were filled. The rows stay as they are.
    fn show_pictures(&self, env: &mut Env) -> Result<()> {
        let mut waiting = self.pictures.take();
        let mut shown = Vec::new();
        for (id, (wanted, view)) in &waiting {
            if let Some(picture) = self.app.picture(wanted) {
                view.set_image_bitmap(env, &**picture)?;
                shown.push(*id);
            }
        }
        waiting.retain(|id, _| !shown.contains(id));
        self.pictures.replace(waiting);
        Ok(())
    }

    fn file_line(&self, env: &mut Env, host: &Host, at: jint) -> Result<FileLine> {
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let click = ButtonListener::new(env, host.id, self.number)?;
        let row = LinearLayout::new(env, context)?;
        row.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
        style.pad(env, row.as_ref(), 2, 0)?;
        let text = style.text(env, context, Size::Ui, style.palette.text, &style.body)?;
        style.pad(env, text.as_ref(), 2, 1)?;
        // Each line has the same height, also with large text.
        text.set_single_line(env, true)?;
        let end = TruncateAt::middle(env)?;
        text.set_ellipsize(env, &end)?;
        add(env, &row, &text, 0, WRAP_CONTENT, 1.)?;
        let retry = style.button(env, context, FIRST_RETRY + at, "Try again", None, &click)?;
        add(env, &row, &retry, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        let remove = style.button(env, context, FIRST_FILE + at, "Remove", None, &click)?;
        add(env, &row, &remove, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        let question = LinearLayout::new(env, context)?;
        question.set_orientation(env, VERTICAL)?;
        style.pad(env, question.as_ref(), 2, 0)?;
        let question_text =
            style.text(env, context, Size::Ui, style.palette.danger, &style.body)?;
        style.pad(env, question_text.as_ref(), 2, 1)?;
        // The focus goes to the question, and not to an answer that Enter would give at once.
        let view: &View = question_text.as_ref();
        view.set_focusable_in_touch_mode(env, true)?;
        add(
            env,
            &question,
            &question_text,
            MATCH_PARENT,
            WRAP_CONTENT,
            0.,
        )?;
        let answers = LinearLayout::new(env, context)?;
        // Both look the same, because nothing is chosen for anyone.
        let send = style.button(env, context, FIRST_ANSWER + at, files::SEND, None, &click)?;
        add(env, &answers, &send, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        let give_up = style.button(env, context, FIRST_FILE + at, files::REMOVE, None, &click)?;
        add(env, &answers, &give_up, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        add(env, &question, &answers, MATCH_PARENT, WRAP_CONTENT, 0.)?;

        let whole = LinearLayout::new(env, context)?;
        whole.set_orientation(env, VERTICAL)?;
        add(env, &whole, &row, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        add(env, &whole, &question, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        add(env, &self.file_list, &whole, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(FileLine {
            whole: env.new_global_ref(&whole)?,
            text: env.new_global_ref(&text)?,
            retry: env.new_global_ref(&retry)?,
            remove: env.new_global_ref(&remove)?,
            question: env.new_global_ref(&question)?,
            question_text: env.new_global_ref(&question_text)?,
            send: env.new_global_ref(&send)?,
            give_up: env.new_global_ref(&give_up)?,
        })
    }

    /// Shows whether the button does anything, also to a screen reader.
    fn allow_sending(&self, env: &mut Env, can_send: bool) -> Result<()> {
        const FAINT: f32 = 0.4;
        let button: &View = self.button.as_ref();
        if !can_send && button.has_focus(env)? {
            // Someone with a keyboard writes the next message, and shouldn't begin at the top.
            let field: &View = self.field.as_ref();
            field.request_focus(env)?;
        }
        button.set_enabled(env, can_send)?;
        button.set_alpha(env, if can_send { 1. } else { FAINT })
    }

    fn follow(&self, env: &mut Env, host: &Host) -> Result<()> {
        for hint in self.app.moves(&self.room) {
            match hint {
                Hint::Show(_, id) => {
                    let position = self.position(id);
                    self.list.hold_at(env, &host.style, id, position)?;
                }
                Hint::End(_) => self.list.follow_end(env, self.rows())?,
                Hint::Ask(_, file) => {
                    let at = self.files.borrow().iter().position(|one| one.file == file);
                    let lines = self.file_lines.borrow();
                    if let Some(line) = at.and_then(|at| lines.get(at)) {
                        // It scrolls there too, and a screen reader follows.
                        let question: &View = line.question_text.as_ref();
                        question.request_focus(env)?;
                    }
                }
                Hint::Write(_) => {
                    self.writes.set(true);
                    self.list.soon(env)?;
                }
                // The app has done these itself.
                Hint::Say(_)
                | Hint::Copy(_)
                | Hint::CopySecret(_)
                | Hint::Authenticator(_)
                | Hint::Picture(_)
                | Hint::Open(_)
                | Hint::Save { .. }
                | Hint::Shared(_)
                | Hint::Microphone
                | Hint::Rested => {}
            }
        }
        Ok(())
    }

    /// The day of a message, if the one before is from another.
    fn new_day(&self, env: &mut Env, host: &Host, said: &Said) -> Result<Option<String>> {
        // Values of `DateUtils.FORMAT_SHOW_*`: the weekday, the date and the year.
        const DAY: jint = 0x2 | 0x10 | 0x4;
        let Some(at) = said.at else { return Ok(None) };
        let day = written(env, host, at, DAY)?;
        let same = match said.before {
            Some(before) => written(env, host, before, DAY)? == day,
            None => false,
        };
        Ok((!same).then_some(day))
    }
}

/// How a mark looks here.
fn mark<'a>(palette: &Palette, one: &'a text::Mark) -> Mark<'a> {
    Mark {
        from: one.from as jint,
        to: one.to as jint,
        look: match &one.look {
            text::Look::Bold => Look::Strong,
            text::Look::Italic => Look::Slanted,
            text::Look::Code => Look::Code,
            text::Look::Link(address) => Look::Link(address),
            text::Look::Name { mine } => {
                Look::Colored(palette.accent_text, mine.then_some(palette.accent_soft))
            }
        },
    }
}

fn part(env: &mut Env, row: &ViewGroup, part: jint, text: Option<&str>) -> Result<()> {
    if let Some(text) = text {
        put(env, row, part, text)?;
    }
    let view = row.get_child_at(env, part)?;
    show_if(env, &view, text.is_some())
}

impl Screen for Talk {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    /// The lines over the field belong to it.
    fn room(&self, style: &Style) -> jint {
        const LINE: f32 = 28.;
        let mut room = style.bar();
        if self.cue_text.is_shown() {
            room += style.px(TARGET);
        }
        if self.problem.is_shown() {
            room += style.px(LINE);
        }
        if !self.offers.borrow().is_empty() {
            room += style.px(TARGET);
        }
        room + self.file_height.get()
    }

    fn fill(&self, env: &mut Env, host: &Host) -> Result<()> {
        let listener = SearchListener::new(env, host.id, self.number)?;
        let text: &TextView = self.field.as_ref();
        text.add_text_changed_listener(env, &listener)?;
        self.list.fill(env)?;
        self.refresh(env, host)?;
        if let Some((cursor, keyboard)) = self.app.take_writing(&self.room) {
            restore_cursor(env, &self.field, cursor)?;
            host.open_keyboard_at_start(env, keyboard)?;
        }
        Ok(())
    }

    /// The text itself is known already, with every change.
    fn collect(&self, env: &mut Env, host: &Host) -> Result<()> {
        if let Some(cursor) = cursor(env, &self.field)? {
            let writing = (self.room.clone(), cursor, host.has_keyboard());
            self.app.leave_writing(writing);
        }
        Ok(())
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        if !self.keys.borrow().is_empty() {
            let place = if self.behind.get() {
                self.list.place(env)?
            } else {
                self.list.reading(env)?
            };
            // A held row stays the one to go back to. The first in view is the one above it,
            // and would move the page a little every time.
            let held = self.list.held().map(|id| (id, 0.));
            let first = place.map(|place| (self.row_id(place.row), place.above));
            let top = first.and_then(|first| held.or(Some(first)));
            self.app.leave_place(&self.room, top);
        }
        self.base.close(env, host)?;
        self.list.close(env)
    }

    /// Gives up an edit, or else leaves the conversation.
    fn back(&self, env: &mut Env, _: &Host) -> Result<()> {
        if self.is_edit.get() {
            return self.app.cancel(env, &self.room);
        }
        self.app.act(env, &Action::Back, &Typed::default())
    }

    fn click(&self, env: &mut Env, _: &Host, id: jint, view: &View) -> Result<()> {
        match id {
            SEND_BUTTON => self.app.send(env, &self.room),
            CANCEL_BUTTON => self.app.cancel(env, &self.room),
            ROW => match self.said(env, view)? {
                Some(said) => self.does(env, &said, Does::Choose),
                None => Ok(()),
            },
            ATTACH_BUTTON => self.app.attach(env, &self.room),
            FIRST_ANSWER.. => match self.file(id - FIRST_ANSWER) {
                Some(file) => self.app.send_anyway(env, &self.room, file),
                None => Ok(()),
            },
            FIRST_RETRY..FIRST_ANSWER => match self.file(id - FIRST_RETRY) {
                Some(file) => self.app.try_again(env, &self.room, file),
                None => Ok(()),
            },
            FIRST_FILE..FIRST_RETRY => match self.file(id - FIRST_FILE) {
                Some(file) => self.app.take_out(env, &self.room, file),
                None => Ok(()),
            },
            FIRST_NAME..FIRST_FILE => {
                let at = usize::try_from(id - FIRST_NAME).unwrap_or_default();
                self.app.complete(env, &self.room, at)
            }
            _ => Ok(()),
        }
    }

    /// A long press on a message, or TalkBack's “Copy message”.
    fn hold(&self, env: &mut Env, _: &Host, view: &View) -> Result<bool> {
        let said = self.said(env, view)?;
        // One with files can have no words.
        let has_words = |said: &Said| matches!(&said.text, Text::Message(text) if !text.is_empty());
        let Some(said) = said.filter(has_words) else {
            return Ok(false);
        };
        self.does(env, &said, Does::Copy)?;
        Ok(true)
    }

    fn text_changed(&self, env: &mut Env, _: &Host, text: String) -> Result<()> {
        self.app.write(env, &self.room, text)?;
        // The caret moves only after this.
        self.list.soon(env)
    }

    fn rows(&self) -> usize {
        self.keys.borrow().len()
    }

    fn row_id(&self, position: usize) -> jlong {
        self.keys.borrow().get(position).map_or(-1, |(id, _)| *id)
    }

    fn new_row<'local>(
        &self,
        env: &mut Env<'local>,
        host: &Host,
        _: &ViewGroup,
    ) -> Result<View<'local>> {
        let style = &host.style;
        let palette = style.palette;
        let context: &Context = host.activity.as_ref();
        let row = LinearLayout::new(env, context)?;
        row.set_orientation(env, VERTICAL)?;
        let view: &View = row.as_ref();
        full_width(env, view)?;
        style.pad(env, view, 4, 1)?;
        view.set_minimum_height(env, style.px(TARGET))?;
        // In the order of the numbers above.
        for (size, color, font) in [
            (Size::Ui, palette.text_muted, &style.strong),
            (Size::Ui, palette.accent_text, &style.strong),
            (Size::Ui, palette.accent_text, &style.strong),
            (Size::Ui, palette.text_muted, &style.body),
            (Size::Copy, palette.text, &style.body),
            (Size::Ui, palette.text, &style.body),
            (Size::Ui, palette.text_muted, &style.body),
            (Size::Ui, palette.text_muted, &style.body),
        ] {
            // Only the message itself has links.
            let text = if matches!(size, Size::Copy) {
                let text: TextView = MessageText::new(env, context)?.into();
                style.dress(env, &text, size, color, font)?;
                text.set_link_text_color(env, argb(palette.accent_text))?;
                text
            } else {
                style.text(env, context, size, color, font)?
            };
            hide(env, &text)?;
            add(env, &row, &text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            if matches!(size, Size::Copy) {
                let picture = ImageView::new(env, context)?;
                let view: &View = picture.as_ref();
                // The row says what it is.
                view.set_important_for_accessibility(env, IMPORTANT_FOR_ACCESSIBILITY_NO)?;
                // Until it has come, and if it can't.
                view.set_background_color(env, argb(palette.surface_1))?;
                add(env, &row, &picture, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
            }
        }
        let quote = {
            let parts: &ViewGroup = row.as_ref();
            let quote = parts.get_child_at(env, QUOTE)?;
            env.cast_local::<TextView>(quote)?
        };
        quote.set_max_lines(env, 2)?;
        let end = TruncateAt::end(env)?;
        quote.set_ellipsize(env, &end)?;
        view.set_id(env, ROW)?;
        let click = ButtonListener::new(env, host.id, self.number)?;
        view.set_on_click_listener(env, &click)?;
        let copy = CopyListener::new(env, host.id, self.number)?;
        view.set_on_long_click_listener(env, &copy)?;
        describe(env, view, "Show what you can do", Some("Copy message"))?;
        // In front, because the background marks what names this person.
        let touch = style.row_feedback(env)?;
        view.set_foreground(env, &touch)?;
        Ok(row.into())
    }

    /// Sets everything each time, because a recycled row may have shown another message.
    fn fill_row(&self, env: &mut Env, host: &Host, row: &View, at: usize) -> Result<()> {
        const TIME: jint = 0x1;
        let Some(said) = self.app.said(&self.room, at) else {
            return Ok(());
        };
        let palette = host.style.palette;
        let parts = env.new_cast_local_ref::<ViewGroup>(row)?;
        let day = self.new_day(env, host, &said)?;
        let time = match said.at {
            Some(at) => Some(written(env, host, at, TIME)?),
            None => None,
        };
        part(env, &parts, DAY, day.as_deref())?;
        part(env, &parts, NEW, said.fresh.then_some("New"))?;
        let has_head = !said.joined || said.fresh || day.is_some();
        let head = match &time {
            Some(time) => format!("{} · {time}", said.author),
            None => said.author.clone(),
        };
        part(env, &parts, HEAD, has_head.then_some(head.as_str()))?;
        let quote = said.quote.as_ref();
        let quote = quote.map(|(author, text)| format!("↪ {author}: {text}"));
        part(env, &parts, QUOTE, quote.as_deref())?;
        let body = parts.get_child_at(env, BODY)?;
        let body = env.cast_local::<TextView>(body)?;
        let marks: Vec<Mark> = said.marks.iter().map(|one| mark(palette, one)).collect();
        set_rich_text(env, &host.style, &body, said.words(), &marks)?;
        let color = match said.text {
            Text::Message(_) => palette.text,
            Text::Happened(_) | Text::Deleted => palette.text_muted,
        };
        body.set_text_color(env, argb(color))?;
        show_if(env, body.as_ref(), !said.words().is_empty())?;
        self.show_picture(env, host, &parts, (self.row_id(at), &said))?;
        let files = said.files.iter().map(|file| (&file.name, &file.detail));
        let files = files.chain(said.going.iter().map(|file| (&file.name, &file.detail)));
        let files = files.map(|(name, detail)| match detail.as_str() {
            "" => name.clone(),
            detail => format!("{name} · {detail}"),
        });
        let files = files.collect::<Vec<_>>().join("\n");
        part(
            env,
            &parts,
            FILES,
            (!files.is_empty()).then_some(files.as_str()),
        )?;
        let notes = (!said.notes.is_empty()).then(|| said.notes.join(" · "));
        part(env, &parts, NOTES, notes.as_deref())?;
        let (state, color) = match &said.state {
            State::Here => (None, palette.text_muted),
            State::Sending => (Some("Sending…".to_owned()), palette.text_muted),
            State::Failed(why) => (Some(format!("Not sent. {why}")), palette.danger),
        };
        part(env, &parts, STATE, state.as_deref())?;
        let view = parts.get_child_at(env, STATE)?;
        let view = env.cast_local::<TextView>(view)?;
        view.set_text_color(env, argb(color))?;
        let spoken = said.spoken(time.as_deref());
        let spoken = day.map_or(spoken.clone(), |day| format!("{day}. {spoken}"));
        name(env, row, &spoken)?;
        if said.for_me {
            let mark = host.style.rounded(env, argb(palette.accent_soft), None)?;
            row.set_background(env, &mark)
        } else {
            row.set_background(env, Drawable::null())
        }
    }

    fn row_leaves(&self, env: &mut Env, id: jlong, row: &View) -> Result<()> {
        // Its views show another message next.
        self.pictures.borrow_mut().remove(&id);
        self.list.row_leaves(env, id, row)
    }

    fn scroll_state(&self, env: &mut Env, state: jint) -> Result<()> {
        self.list.scroll_state(env, state)
    }

    /// The rows can't change while the list is moving, so the rest is for `later`.
    fn scrolled(&self, env: &mut Env) -> Result<()> {
        self.list.scrolled(env, false)?;
        self.list.soon(env)
    }

    fn laid_out(&self, env: &mut Env, host: &Host) -> Result<()> {
        let rows = self.rows();
        self.list
            .laid_out(env, &host.style, rows, |id| self.position(id))?;
        self.list.soon(env)
    }

    /// Loads more where someone is near an end, and says up to where they can have read.
    fn later(&self, env: &mut Env) -> Result<()> {
        self.list.ready();
        if let Some(place) = self.list.place(env)? {
            let at_end = self.list.reading(env)?.is_none();
            self.app.near(env, &self.room, place.row < NEAR, at_end)?;
        }
        let last = self.list.last_ended(env)?;
        let last = last.map(|position| self.row_id(position));
        if self.looked.replace(Some(last)) != Some(last) || self.app.wants_look(&self.room) {
            self.app.look(env, &self.room, last)?;
        }
        let caret = cursor(env, &self.field)?;
        // Nothing is completed in a selection.
        let caret = caret.filter(|(start, end)| start == end).map(|(at, _)| at);
        if self.caret.replace(caret) != caret {
            self.app.caret(env, &self.room, caret)?;
        }
        self.app.load_pictures(env)?;
        if self.writes.take() {
            let view: &View = self.field.as_ref();
            view.request_focus(env)?;
            let context = view.get_context(env)?;
            show_keyboard(env, &context, view)?;
        }
        Ok(())
    }

    fn refresh(&self, env: &mut Env, host: &Host) -> Result<()> {
        if let Some(view) = self.app.view() {
            self.status.say(env, view.status.as_deref())?;
        }
        let Some(board) = self.app.board(env, &self.room)? else {
            return Ok(());
        };
        let changed = self.show_rows(env, host, board.keys)?;
        self.show_pictures(env)?;
        self.follow(env, host)?;
        self.typing.say(env, board.typing.as_deref())?;
        let field = board.field;
        let mut resized = self.problem.say(env, field.problem.as_deref())?;
        if self.cue_text.say(env, field.cue.as_deref())? {
            show_if(env, self.cue.as_ref(), field.cue.is_some())?;
            resized = true;
        }
        resized |= self.offer(env, field.offers)?;
        resized |= self.show_files(env, host, field.files)?;
        if self.may_attach.replace(field.may_attach) != field.may_attach {
            show_if(env, self.attach.as_ref(), field.may_attach)?;
        }
        if self.is_edit.replace(field.is_edit) != field.is_edit {
            let label = if field.is_edit { "Save" } else { "Send" };
            let button: &TextView = self.button.as_ref();
            set_text(env, button, label)?;
        }
        if self.can_send.replace(field.can_send) != field.can_send {
            self.allow_sending(env, field.can_send)?;
        }
        if self.refusal.say(env, field.refusal.as_deref())? {
            show_if(env, self.composer.as_ref(), field.refusal.is_none())?;
        }
        if resized {
            self.base.root.request_apply_insets(env)?;
        }
        // Last, because it reports the new text, which draws once more.
        if let Some(text) = &field.fill {
            set_text(env, self.field.as_ref(), text)?;
            let end = units(text);
            let caret = field.caret.map_or(end, |caret| (caret as jint).min(end));
            self.field.set_selection(env, caret)?;
        }
        if changed || self.app.wants_look(&self.room) {
            self.list.soon(env)?;
        }
        Ok(())
    }
}
