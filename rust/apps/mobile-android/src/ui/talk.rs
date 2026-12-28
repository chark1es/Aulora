//! The messages of a conversation or a thread, with the field below them.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use aulora_screens::{
    aim::Meant,
    chat::{Does, Hint, Key, Room, Said, State, Text},
    files::{self, Going},
    pictures::{Key as Wanted, What},
    view::{self, Action, Typed},
};
use aulora_tokens::{Color, Size};
use aulora_ui_android::{Base, Goes, Host, Screen, widgets::*};
use jni::{
    Env,
    errors::Result,
    objects::JObject,
    refs::Global,
    sys::{jfloat, jint, jlong},
};

use super::{
    message::{self, BODY, DAY, FILES, Ids, NEW, NOTES, PICTURE, STATE},
    parts::{Buttons, Line, Names, Waiting, mark},
    play::{self, Controls, Spot},
    row::{Faces, turn},
    touches::Touches,
    wall::{DOWN, MOVE, SWIPE, swiped},
    written,
};
use crate::{
    android::*,
    app::{App, Goal, pasted},
};

const ROW: jint = 99;
const SEND_BUTTON: jint = 100;
const CANCEL_BUTTON: jint = 101;
const ATTACH_BUTTON: jint = 102;
const ALSO_SWITCH: jint = 103;
/// What can be pressed in a message.
const IDS: Ids = Ids {
    row: ROW,
    quote: 104,
    reaction: 105,
    replies: 106,
    card: 107,
};
/// The first of the buttons that lie over the list.
const FIRST_JUMP: jint = 150;
/// The first of the buttons beside the title. The others follow in their order.
const FIRST_ACTION: jint = 50;
/// The first of the buttons that play a file of a message. The others follow in the order of its
/// files, and as many have one.
const FIRST_PLAY: jint = 70;
const PLAYS: jint = 20;
/// The first of the names that are offered. The others follow in their order.
const FIRST_NAME: jint = 200;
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

const ALSO: &str = "Also send to channel";

// Values of `Gravity`.
const TOP: jint = 0x30;
const BOTTOM_CENTER: jint = 0x51;

/// The longest side of a picture among the messages, in dp.
const PREVIEW: f32 = 240.;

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
    touches: Touches,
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
    names: Names,
    /// Beside the title, such as the one that calls.
    actions: Buttons,
    /// What goes with the message. There are as many lines as there ever were files.
    files: RefCell<Vec<Going>>,
    file_lines: RefCell<Vec<FileLine>>,
    file_list: Global<LinearLayout<'static>>,
    /// Around them. Many scroll in here, so that the field stays in view.
    file_scroll: Global<ScrollView<'static>>,
    file_height: Cell<jint>,
    attach: Global<Button<'static>>,
    may_attach: Cell<bool>,
    pictures: Waiting,
    faces: Faces,
    /// Of what plays in a row.
    controls: RefCell<Option<Rc<Controls>>>,
    /// Over the list, such as the one that leads to the newest messages.
    jumps: Buttons,
    /// Whether a reply goes to the channel too, where there is that choice.
    also: Cell<Option<bool>>,
    also_switch: Global<Switch<'static>>,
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
    /// Where the finger came down. Nothing once this touch was a swipe.
    touch: Cell<Option<(jfloat, jfloat)>>,
    /// Someone swiped to the members, who come once the list has let the finger go.
    leaves: Cell<bool>,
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
        let actions = Buttons::in_header(env, host, number, (&frame, &heading), FIRST_ACTION)?;
        actions.show(env, host, &view.shape.buttons)?;
        let line = |env: &mut Env, column: &LinearLayout, color: Color| -> Result<Line> {
            let text = style.text(env, context, Size::Ui, color, &style.body)?;
            style.pad(env, text.as_ref(), 4, 1)?;
            announce_changes(env, text.as_ref())?;
            add(env, column, &text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            Line::new(env, &text)
        };
        let status = line(env, &frame.root, palette.accent_text)?;
        let (stage, over) = new_stage(env, host, &frame.root)?;
        let list = List::new(env, host, number, &stage, "Messages", true)?;
        let touches = Touches::on(env, host, number, &list)?;
        let jumps = Buttons::new(env, host, number, &over, (FIRST_JUMP, true))?;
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

        let names = Names::new(env, host, &composer, FIRST_NAME, &frame.click)?;
        let also_switch = Switch::new(env, context)?;
        let text: &TextView = also_switch.as_ref();
        style.dress(env, text, Size::Ui, palette.text, &style.body)?;
        set_text(env, text, ALSO)?;
        let own: &View = also_switch.as_ref();
        own.set_id(env, ALSO_SWITCH)?;
        own.set_on_click_listener(env, &frame.click)?;
        own.set_minimum_height(env, style.px(TARGET))?;
        style.pad(env, own, 4, 0)?;
        show_if(env, own, false)?;
        add(env, &composer, &also_switch, MATCH_PARENT, WRAP_CONTENT, 0.)?;

        let bar = LinearLayout::new(env, context)?;
        bar.set_gravity(env, GRAVITY_BOTTOM)?;
        // Android would line up the button with the first line of the text, and cut it off.
        bar.set_baseline_aligned(env, false)?;
        style.pad(env, bar.as_ref(), 2, 1)?;
        let attach = style.button(env, context, ATTACH_BUTTON, "+", None, &frame.click)?;
        name(env, attach.as_ref(), "Add files")?;
        show_if(env, attach.as_ref(), false)?;
        add(env, &bar, &attach, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        let field =
            style.message_field(env, host, number, "Message", MESSAGE_INPUT, IME_OPTIONS)?;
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
            touches,
            status,
            typing,
            problem,
            refusal,
            composer: env.new_global_ref(&composer)?,
            cue: env.new_global_ref(&cue)?,
            cue_text: Line::new(env, &cue_text)?,
            names,
            actions,
            files: RefCell::default(),
            file_lines: RefCell::default(),
            file_list: env.new_global_ref(&file_list)?,
            file_scroll: env.new_global_ref(&file_scroll)?,
            file_height: Cell::new(0),
            attach: env.new_global_ref(&attach)?,
            may_attach: Cell::new(false),
            pictures: Waiting::default(),
            faces: Faces::default(),
            controls: RefCell::default(),
            jumps,
            also: Cell::new(None),
            also_switch: env.new_global_ref(&also_switch)?,
            caret: Cell::new(None),
            field: env.new_global_ref(&field)?,
            button: env.new_global_ref(&button)?,
            is_edit: Cell::new(false),
            can_send: Cell::new(true),
            keys: RefCell::default(),
            behind: Cell::new(false),
            looked: Cell::new(None),
            writes: Cell::new(false),
            touch: Cell::new(None),
            leaves: Cell::new(false),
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

    /// Shows what somebody can do with the message that they meant.
    fn choose(&self, env: &mut Env, view: &View, meant: Meant) -> Result<()> {
        match self.meant(env, view, meant)? {
            Some(said) => self.does(env, &said, Does::Choose),
            None => Ok(()),
        }
    }

    /// The message that somebody meant who touched this view. New ones move the others up all the
    /// time. Nothing if it is gone.
    fn meant(&self, env: &mut Env, view: &View, meant: Meant) -> Result<Option<Said>> {
        match meant {
            Meant::Now => self.said(env, view),
            Meant::Row(id) => {
                let position = self.position(id);
                Ok(position.and_then(|position| self.app.said(&self.room, position)))
            }
        }
    }

    /// Something in a message, other than all of it.
    fn press(&self, env: &mut Env, id: jint, view: &View) -> Result<()> {
        let Some(said) = self.said(env, view)? else {
            return Ok(());
        };
        let action = if id == IDS.quote {
            said.quote.and_then(|quote| quote.tap)
        } else if id == IDS.replies {
            said.replies.map(|(_, action)| action)
        } else if id == IDS.card {
            let text = env.new_cast_local_ref::<TextView>(view)?;
            let text = text_of(env, &text)?;
            message::pressed_card(&text, &said.cards).map(|card| card.tap.clone())
        } else {
            let text = env.new_cast_local_ref::<TextView>(view)?;
            let text = text_of(env, &text)?;
            message::pressed(&text, &said.reactions).and_then(|reaction| reaction.tap.clone())
        };
        match action {
            Some(action) => self.app.act(env, &action, &Typed::default()),
            None => Ok(()),
        }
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
        column: &ViewGroup,
        (id, said): (jlong, &Said),
    ) -> Result<()> {
        let view = column.get_child_at(env, PICTURE)?;
        let view = env.cast_local::<ImageView>(view)?;
        self.pictures.release(env, &view)?;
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
            what: What::Message(file.id.clone(), variant),
            side: most as jint,
        };
        if let Some(picture) = self.app.picture(&wanted) {
            return view.set_image_bitmap(env, &**picture);
        }
        match crate::files::stand_in(env, file) {
            Some(colors) => view.set_image_bitmap(env, &colors)?,
            None => view.set_image_bitmap(env, Bitmap::null())?,
        }
        self.pictures.wait(env, id, wanted, &view)
    }

    /// Films and sounds, each with a button or with what plays it.
    fn show_players(
        &self,
        env: &mut Env,
        host: &Host,
        column: &ViewGroup,
        said: &Said,
    ) -> Result<()> {
        let files = said.files.iter().filter_map(|file| {
            let stage = file.plays.as_ref()?;
            Some((file, stage))
        });
        let files: Vec<_> = files.collect();
        let Some(place) = message::players(env, column, !files.is_empty())? else {
            return Ok(());
        };
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let click = ButtonListener::new(env, host.id, self.number)?;
        let track = self.app.track().0;
        for ((file, stage), id) in files.into_iter().zip(FIRST_PLAY..FIRST_PLAY + PLAYS) {
            if let Some(words) = stage.words() {
                let ink = style.palette.text_muted;
                let text = style.text(env, context, Size::Ui, ink, &style.body)?;
                set_text(env, &text, words)?;
                add(env, &place, &text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            }
            if let Some((_, label)) = stage.press(self.room.account, &What::message(&file.id)) {
                let button = style.button(env, context, id, label, None, &click)?;
                name(env, button.as_ref(), &format!("{label} {}", file.name))?;
                add(env, &place, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
                continue;
            }
            let Some(track) = &track else { continue };
            let most = style.px(PREVIEW) as f32;
            let spot = Spot {
                file: (self.room.account, What::message(&file.id)),
                name: Some(&file.name),
                most: Some((most, most)),
            };
            let controls = Controls::new(env, host, (&place, &click), &track.kind, spot, None)?;
            controls.show(env, self.app.playing.player().as_ref())?;
            let old = self.controls.replace(Some(Rc::new(controls)));
            drop(old);
        }
        Ok(())
    }

    /// Someone presses the button of the film or the sound at this place.
    fn play(&self, env: &mut Env, view: &View, at: jint) -> Result<()> {
        let Some(said) = self.said(env, view)? else {
            return Ok(());
        };
        let mut files = said.files.iter().filter(|file| file.plays.is_some());
        let file = usize::try_from(at).ok().and_then(|at| files.nth(at));
        let press = file.and_then(|file| {
            let stage = file.plays.as_ref()?;
            stage.press(self.room.account, &What::message(&file.id))
        });
        match press {
            Some((does, _)) => self.app.act(env, &does, &Typed::default()),
            None => Ok(()),
        }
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
        // It goes with the place where it was taken.
        let view: &View = send.as_ref();
        view.set_filter_touches_when_obscured(env, true)?;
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
                // `App::draw` has done these itself: it opens the store's page, and has 1.x's
                // files and sign-ins removed.
                Hint::Store | Hint::Leave1x { .. } | Hint::Forget1x { .. } => {}
                // And these.
                Hint::Say(_)
                | Hint::Copy(_)
                | Hint::CopySecret(_)
                | Hint::Share(_)
                | Hint::Authenticator(_)
                | Hint::Picture(_)
                | Hint::Files(..)
                | Hint::Open(_)
                | Hint::Save { .. }
                | Hint::OpenSaved(..)
                | Hint::Shared(_)
                | Hint::Choose(..)
                | Hint::Microphone
                | Hint::Camera
                | Hint::TakeSound
                | Hint::Float
                | Hint::Screen
                | Hint::Cue(..)
                | Hint::Tick
                | Hint::KeepCalls(_)
                | Hint::KeepHiding(_)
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

/// Room for the list, and a card over its end that is only there while something is in it.
fn new_stage<'local>(
    env: &mut Env<'local>,
    host: &Host,
    root: &LinearLayout,
) -> Result<(LinearLayout<'local>, LinearLayout<'local>)> {
    let style = &host.style;
    let context: &Context = host.activity.as_ref();
    let stage = FrameLayout::new(env, context)?;
    add(env, root, &stage, MATCH_PARENT, 0, 1.)?;
    let group: &ViewGroup = stage.as_ref();
    let under = LinearLayout::new(env, context)?;
    under.set_orientation(env, VERTICAL)?;
    let layout = FrameLayoutParams::new(env, MATCH_PARENT, MATCH_PARENT, TOP)?;
    let child: &View = under.as_ref();
    group.add_view(env, child, &layout)?;
    let edge = LinearLayout::new(env, context)?;
    style.pad(env, edge.as_ref(), 2, 2)?;
    let layout = FrameLayoutParams::new(env, WRAP_CONTENT, WRAP_CONTENT, BOTTOM_CENTER)?;
    let child: &View = edge.as_ref();
    group.add_view(env, child, &layout)?;
    let card = LinearLayout::new(env, context)?;
    let border = Some((1., style.palette.control));
    let shape = style.rounded(env, argb(style.palette.surface_1), border)?;
    let view: &View = card.as_ref();
    view.set_background(env, &shape)?;
    add(env, &edge, &card, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
    Ok((under, card))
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

    fn base(&self) -> Option<&Base> {
        Some(&self.base)
    }

    fn line_pressed(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.open_call(env)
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
        if !self.names.is_empty() {
            room += style.px(TARGET);
        }
        if self.also.get().is_some() {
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

    fn handed(&self, env: &mut Env, clip: &ClipData, leave: &JObject) -> Result<bool> {
        let Some(found) = pasted(env, clip, leave)? else {
            return Ok(false);
        };
        let may = self.may_attach.get();
        self.app.hand(env, &self.room, found, may)?;
        Ok(true)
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
        let meant = self.touches.take();
        let is_play = (FIRST_PLAY..FIRST_PLAY + PLAYS).contains(&id);
        let is_part = [IDS.quote, IDS.reaction, IDS.replies, IDS.card].contains(&id)
            || is_play
            || play::is_control(id);
        match id {
            SEND_BUTTON => self.app.send(env, &self.room),
            CANCEL_BUTTON => self.app.cancel(env, &self.room),
            ROW => self.choose(env, view, meant),
            // Whoever hits a part of a message that has just moved didn't aim at that part. What
            // they can do with the message is never wrong, and nothing happens yet.
            _ if is_part && !meant.counts_parts() => self.choose(env, view, meant),
            _ if is_play => self.play(env, view, id - FIRST_PLAY),
            _ if play::is_control(id) => {
                // It can replace the row that it is in.
                let controls = self.controls.borrow().clone();
                match controls {
                    Some(controls) => controls.click(env, &self.app, id).map(drop),
                    None => Ok(()),
                }
            }
            ATTACH_BUTTON => self.app.attach(env, &Goal::Message(self.room.clone())),
            ALSO_SWITCH => {
                let is_on = self.also.get().unwrap_or_default();
                self.app.also(env, &self.room, !is_on)?;
                // Android has turned it already, whatever came of it.
                let is_on = self.also.get().unwrap_or_default();
                self.also_switch.set_checked(env, is_on)
            }
            _ if is_part => self.press(env, id, view),
            FIRST_JUMP..FIRST_NAME => match self.jumps.action(id) {
                Some(action) => self.app.act(env, &action, &Typed::default()),
                None => Ok(()),
            },
            FIRST_ACTION..ROW => match self.actions.action(id) {
                Some(action) => self.app.act(env, &action, &Typed::default()),
                None => Ok(()),
            },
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
        let said = self.meant(env, view, self.touches.meant())?;
        // One with files can have no words.
        let has_words = |said: &Said| matches!(&said.text, Text::Message(text) if !text.is_empty());
        let Some(said) = said.filter(has_words) else {
            return Ok(false);
        };
        self.touches.take();
        self.does(env, &said, Does::Copy)?;
        Ok(true)
    }

    /// Every touch on the list, before its rows get it. They get all of it, except for the rest of
    /// a swipe to the members.
    fn touched(
        &self,
        env: &mut Env,
        host: &Host,
        action: jint,
        (x, y): (jfloat, jfloat),
    ) -> Result<Goes> {
        let goes = self.touches.touched(env, &self.list, action, y)?;
        match (action, self.touch.get()) {
            // The members belong to the conversation, and not to one of its threads.
            (DOWN, _) => self.touch.set(self.room.thread.is_none().then_some((x, y))),
            (MOVE, Some((from_x, from_y))) => {
                let style = &host.style;
                let (far, went) = (style.px(SWIPE) as f32, (x - from_x, y - from_y));
                if swiped(went, far, style.right_to_left) == Some(true) {
                    self.touch.set(None);
                    self.leaves.set(true);
                    self.list.soon(env)?;
                    return Ok(Goes::Nowhere);
                }
            }
            _ => {}
        }
        Ok(goes)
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
        let row = message::build(env, host, self.number, IDS)?;
        let view: &View = row.as_ref();
        let click = ButtonListener::new(env, host.id, self.number)?;
        view.set_on_click_listener(env, &click)?;
        let copy = CopyListener::new(env, host.id, self.number)?;
        view.set_on_long_click_listener(env, &copy)?;
        describe(env, view, "Show what you can do", Some("Copy message"))?;
        // In front, because the background marks what names this person.
        let touch = host.style.row_feedback(env)?;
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
        let id = self.row_id(at);
        let (place, column) = message::parts(env, &parts)?;
        // The day can begin between two messages of the same person.
        let face = said.face.as_ref().filter(|_| has_head);
        self.faces.show(env, host, &self.app, &place, (id, face))?;
        message::indent(env, host, &column, face.is_some())?;
        let head = has_head.then_some(&said);
        message::show_head(env, host, &column, head, time.as_deref())?;
        message::show_quote(env, host, &column, said.quote.as_ref())?;
        let body = message::text_at(env, &column, BODY)?;
        let marks: Vec<Mark> = said.marks.iter().map(|one| mark(palette, one)).collect();
        set_rich_text(env, &host.style, &body, said.words(), &marks)?;
        let color = match said.text {
            Text::Message(_) => palette.text,
            Text::Happened(_) | Text::Deleted => palette.text_muted,
        };
        body.set_text_color(env, argb(color))?;
        show_if(env, body.as_ref(), !said.words().is_empty())?;
        self.show_picture(env, host, &column, (id, &said))?;
        let files = said.files.iter().map(|file| (&file.name, &file.detail));
        let files = files.chain(said.going.iter().map(|file| (&file.name, &file.detail)));
        let files = files.map(|(name, detail)| match detail.as_str() {
            "" => name.clone(),
            detail => format!("{name} · {detail}"),
        });
        let files = files.collect::<Vec<_>>().join("\n");
        part(
            env,
            &column,
            FILES,
            (!files.is_empty()).then_some(files.as_str()),
        )?;
        self.show_players(env, host, &column, &said)?;
        let notes = (!said.notes.is_empty()).then(|| said.notes.join(" · "));
        part(env, &column, NOTES, notes.as_deref())?;
        let cards = (self.number, IDS.card);
        message::show_cards(env, host, cards, &column, &said.cards)?;
        let ids = (self.number, IDS.reaction);
        message::show_reactions(env, host, ids, &column, &said.reactions)?;
        let replies = said.replies.as_ref().map(|(words, _)| words.as_str());
        message::show_replies(env, host, &column, replies)?;
        let (state, color) = match &said.state {
            State::Here => (None, palette.text_muted),
            State::Sending => (Some("Sending…".to_owned()), palette.text_muted),
            State::Failed(why) => (Some(format!("Not sent. {why}")), palette.danger),
        };
        part(env, &column, STATE, state.as_deref())?;
        let view = message::text_at(env, &column, STATE)?;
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
        self.list.row_leaves(env, id, row)
    }

    fn scroll_state(&self, env: &mut Env, state: jint) -> Result<()> {
        let id = |at| self.row_id(at);
        self.touches.scroll_state(env, &self.list, state, id)?;
        self.list.scroll_state(env, state)
    }

    /// The rows can't change while the list is moving, so the rest is for `later`.
    fn scrolled(&self, env: &mut Env) -> Result<()> {
        self.touches.scrolled();
        self.list.scrolled(env, false)?;
        self.list.soon(env)
    }

    fn laid_out(&self, env: &mut Env, host: &Host) -> Result<()> {
        let rows = self.rows();
        self.list
            .laid_out(env, &host.style, rows, |id| self.position(id))?;
        self.touches
            .laid_out(env, &self.list, |at| self.row_id(at))?;
        self.list.soon(env)
    }

    /// Loads more where someone is near an end, and says up to where they can have read.
    fn later(&self, env: &mut Env) -> Result<()> {
        self.list.ready();
        self.touches.later(env, &self.list, |at| self.row_id(at))?;
        if self.leaves.take() {
            let members = Action::OpenMembers(self.room.account, self.room.channel.clone());
            return self.app.act(env, &members, &Typed::default());
        }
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
            self.actions.show(env, host, &view.shape.buttons)?;
        }
        let Some(board) = self.app.board(env, &self.room)? else {
            return Ok(());
        };
        let changed = self.show_rows(env, host, board.keys)?;
        self.pictures.arrive(env, &self.app)?;
        self.faces.arrive(env, &self.app)?;
        let controls = self.controls.borrow().clone();
        if let Some(controls) = controls {
            controls.show(env, self.app.playing.player().as_ref())?;
        }
        self.jumps.show(env, host, &board.jumps)?;
        self.follow(env, host)?;
        self.typing.say(env, board.typing.as_deref())?;
        let field = board.field;
        let mut resized = self.problem.say(env, field.problem.as_deref())?;
        if self.cue_text.say(env, field.cue.as_deref())? {
            show_if(env, self.cue.as_ref(), field.cue.is_some())?;
            resized = true;
        }
        let own: &View = self.field.as_ref();
        resized |= self.names.show(env, own, field.offers)?;
        resized |= self.show_files(env, host, field.files)?;
        let also = self.also.replace(field.also);
        if also != field.also {
            show_if(env, self.also_switch.as_ref(), field.also.is_some())?;
            let is_on = field.also.unwrap_or_default();
            turn(env, &host.style, &self.also_switch, is_on)?;
            resized |= also.is_some() != field.also.is_some();
        }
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
