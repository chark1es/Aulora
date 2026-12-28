//! The open conversation: its messages, the message field, and the editor.

mod composer;
mod steps;

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use aulora_ui_android::{Base, FIELD_ROOM, Host, Screen, widgets::*};
use jni::{
    Env,
    errors::Result,
    sys::{jint, jlong},
};

use self::{
    composer::{Composer, EDITING},
    steps::Steps,
};
use super::{OFFLINE, rows, show};
use crate::{
    android::*,
    model::{
        chat::{Saving, Typing},
        length,
    },
    state::State,
};

const SEND_BUTTON: jint = 100;
const OLDER_BUTTON: jint = 101;
const NEWER_BUTTON: jint = 102;
const CANCEL_BUTTON: jint = 103;
/// A tap on a message, which starts a reply.
const MESSAGE_ROW: jint = 104;
/// In the row of each message added on this device.
const EDIT_BUTTON: jint = 105;
const SAVE_BUTTON: jint = 106;
const CANCEL_EDIT_BUTTON: jint = 107;

const CLIPBOARD_SERVICE: &str = "clipboard";

// Spoken by TalkBack. The screen already shows what happened.
const ADDED: &str = "Message added";
const BLANK: &str = "Write a message first";
const REPLY_CANCELLED: &str = "Reply cancelled";
const SAVED: &str = "Message changed";
const EDIT_CANCELLED: &str = "Edit cancelled";
/// When an edit has to end before something else can start.
const EDIT_FIRST: &str = "Save or cancel your edit first";
const TOO_LONG: &str = "This is too long to send";
const NOT_SAVED: &str = "Couldn’t change the message";
const COPIED: &str = "Message copied";
const NOT_COPIED: &str = "Couldn’t copy the message";

pub struct Conversation {
    state: Rc<State>,
    number: jint,
    base: Base,
    list: List,
    composer: Composer,
    steps: Option<Steps>,
    /// Until then, a tap may be the second half of a double tap on Save or Cancel.
    guarded_until: Cell<Option<Instant>>,
    /// Whether the text is too long, which takes a line to say.
    too_long: Cell<bool>,
}

impl Conversation {
    pub fn new(env: &mut Env, host: &Host, state: Rc<State>, number: jint) -> Result<Self> {
        let (title, draft, reply, place, edit) = {
            let model = state.model.borrow();
            let chat = &model.chat;
            (
                chat.title().unwrap_or_default(),
                chat.chat.draft().to_owned(),
                chat.reply_preview(),
                chat.search.place(),
                chat.edit.clone(),
            )
        };
        let background = host.style.palette.chat;
        let frame = Frame::new(
            env,
            host,
            number,
            &Heading {
                title,
                note: OFFLINE,
                goes_back: true,
            },
            background,
        )?;
        let click = &frame.click;
        let steps = match place {
            Some(place) => Some(Steps::new(env, host, &frame.header, place, click)?),
            None => None,
        };
        let list = List::new(env, host, number, &frame.root, "Messages", true)?;
        let composer = Composer::new(env, host, &frame.root, &draft, reply.as_deref(), click)?;
        if let Some(edit) = &edit {
            composer.open_editor(env, edit)?;
        }
        Ok(Self {
            state,
            number,
            list,
            composer,
            steps,
            guarded_until: Cell::new(None),
            too_long: Cell::new(false),
            base: Base::new(env, frame)?,
        })
    }

    fn editing(&self) -> bool {
        self.state.model.borrow().chat.edit.is_some()
    }

    /// Says so if the text in the field is too long, and whether it is.
    fn check_length(&self, env: &mut Env) -> Result<bool> {
        let original = {
            let model = self.state.model.borrow();
            model.chat.edit.as_ref().map(|edit| edit.original.clone())
        };
        let text = match original {
            Some(_) => self.composer.edited_text(env)?,
            None => self.composer.text(env)?,
        };
        let problem = length::problem(&text, original.as_deref());
        self.composer.show_problem(env, problem.as_deref())?;
        let too_long = problem.is_some();
        if self.too_long.replace(too_long) != too_long {
            self.base.root.request_apply_insets(env)?;
        }
        Ok(too_long)
    }

    /// Goes back to the editor if there is one, and says why. A tap can arrive
    /// after an edit has hidden the control, and must not use the draft or the
    /// reply that are waiting behind it.
    fn is_busy(&self, env: &mut Env, host: &Host) -> Result<bool> {
        let editing = self.editing();
        if editing {
            self.composer.keep_editing(env, host, EDIT_FIRST)?;
        }
        Ok(editing)
    }

    fn send(&self, env: &mut Env, host: &Host) -> Result<()> {
        if self.is_busy(env, host)? {
            return Ok(());
        }
        if self.check_length(env)? {
            self.composer.view().request_focus(env)?;
            return say(env, self.composer.view(), TOO_LONG);
        }
        self.collect(env, host)?;
        let sent = self.state.model.borrow_mut().chat.send();
        if !sent {
            self.composer.view().request_focus(env)?;
            return say(env, self.composer.view(), BLANK);
        }
        // Now, because a crash wouldn't wait until the app is paused.
        self.state.keep();
        self.composer.clear(env)?;
        self.hide_steps(env)?;
        self.list.changed(env)?;
        self.list.follow_end(env, self.rows())?;
        say(env, self.composer.view(), ADDED)
    }

    /// Starts a reply. The draft isn't read or changed, so text that a keyboard is
    /// still composing stays as it is.
    fn reply(&self, env: &mut Env, host: &Host, row: &View) -> Result<()> {
        if self.is_busy(env, host)? {
            return Ok(());
        }
        let Some(position) = self.list.position(env, row)? else {
            return Ok(());
        };
        let (id, preview) = {
            let mut model = self.state.model.borrow_mut();
            if !model.chat.reply(position) {
                return Ok(());
            }
            (model.chat.id(position), model.chat.reply_preview())
        };
        // The preview and the keyboard are about to resize the list.
        self.list.hold(id);
        self.composer.show_reply(env, preview.as_deref())?;
        self.base.root.request_apply_insets(env)?;
        self.composer.focus(env, host)?;
        say(env, self.composer.view(), &preview.unwrap_or_default())
    }

    fn cancel_reply(&self, env: &mut Env, host: &Host) -> Result<()> {
        if self.is_busy(env, host)? {
            return Ok(());
        }
        self.state.model.borrow_mut().chat.chat.cancel_reply();
        // First, because the focused Cancel button is about to disappear.
        self.composer.view().request_focus(env)?;
        self.composer.show_reply(env, None)?;
        self.base.root.request_apply_insets(env)?;
        say(env, self.composer.view(), REPLY_CANCELLED)
    }

    /// Puts the editor in place of the message field, for the message that
    /// `button` is in now. The list reuses its rows for others.
    fn start_edit(&self, env: &mut Env, host: &Host, button: &View) -> Result<()> {
        if self.is_busy(env, host)? {
            return Ok(());
        }
        let Some(position) = self.list.position(env, button)? else {
            return Ok(());
        };
        let (id, edit) = {
            let mut model = self.state.model.borrow_mut();
            model.chat.start_edit(position);
            (model.chat.id(position), model.chat.edit.clone())
        };
        let Some(edit) = edit else {
            return Ok(());
        };
        // The editor and the keyboard are about to resize the list.
        self.list.hold(id);
        self.composer.open_editor(env, &edit)?;
        self.base.root.request_apply_insets(env)?;
        self.composer.keep_editing(env, host, EDITING)
    }

    fn save_edit(&self, env: &mut Env, host: &Host) -> Result<()> {
        if self.editing() && self.check_length(env)? {
            return self.composer.keep_editing(env, host, TOO_LONG);
        }
        self.collect(env, host)?;
        let saving = self.state.model.borrow_mut().chat.save_edit();
        match saving {
            Saving::Saved => {
                self.state.keep();
                self.hide_steps(env)?;
                self.list.changed(env)?;
                self.end_edit(env, SAVED)
            }
            Saving::Unchanged => self.end_edit(env, EDIT_CANCELLED),
            Saving::Blank => self.composer.keep_editing(env, host, BLANK),
            Saving::Refused => self.composer.keep_editing(env, host, NOT_SAVED),
            Saving::Nothing => Ok(()),
        }
    }

    fn cancel_edit(&self, env: &mut Env) -> Result<()> {
        let edit = self.state.model.borrow_mut().chat.edit.take();
        match edit {
            Some(_) => self.end_edit(env, EDIT_CANCELLED),
            None => Ok(()),
        }
    }

    /// Brings back the message field. Send is now where Save was. Cancel reply, or
    /// a message, is where Cancel was.
    fn end_edit(&self, env: &mut Env, spoken: &str) -> Result<()> {
        self.composer.close_editor(env)?;
        self.check_length(env)?;
        self.base.root.request_apply_insets(env)?;
        say(env, self.composer.view(), spoken)?;
        // The second tap starts within the first of these. Android reports it when
        // the finger lifts, which for a tap is within the second.
        let wait = ViewConfiguration::get_double_tap_timeout(env)?
            + ViewConfiguration::get_long_press_timeout(env)?;
        let wait = Duration::from_millis(wait.unsigned_abs().into());
        self.guarded_until.set(Some(Instant::now() + wait));
        Ok(())
    }

    fn just_ended_edit(&self) -> bool {
        self.guarded_until
            .get()
            .is_some_and(|until| Instant::now() < until)
    }

    fn hide_steps(&self, env: &mut Env) -> Result<()> {
        match &self.steps {
            Some(steps) => steps.hide(env),
            None => Ok(()),
        }
    }

    /// Goes to another match. The message field isn't touched, so the keyboard and
    /// any text it is still composing stay as they are.
    fn step(&self, env: &mut Env, host: &Host, newer: bool) -> Result<()> {
        let (id, position, place, message) = {
            let mut model = self.state.model.borrow_mut();
            model.chat.search.step(newer);
            let chat = &model.chat;
            let (Some(found), Some(place)) = (chat.search.found(), chat.search.place()) else {
                return Ok(());
            };
            let message = &chat.chat.messages()[found];
            let message = format!("{}: {}", message.author, message.body);
            let id = found as jlong;
            (id, chat.position(id), place, message)
        };
        self.list.changed(env)?;
        self.list.hold_at(env, &host.style, id, position)?;
        match &self.steps {
            Some(steps) => steps.show(env, place, &message),
            None => Ok(()),
        }
    }

    /// Copies the message in a row, and nothing but its text. Takes no focus, so
    /// the message field and the keyboard stay as they are.
    fn copy(&self, env: &mut Env, host: &Host, row: &View) -> Result<bool> {
        // Asked now, because the list reuses its rows for other messages.
        let Some(position) = self.list.position(env, row)? else {
            return Ok(false);
        };
        let Some(body) = self.state.model.borrow().chat.body(position) else {
            return Ok(false);
        };
        let copied = set_clipboard(env, host.activity.as_ref(), &body).is_ok();
        if !copied {
            // Android can refuse. That isn't worth closing the app for.
            env.exception_clear();
        }
        say(env, row, if copied { COPIED } else { NOT_COPIED })?;
        Ok(copied)
    }
}

fn set_clipboard(env: &mut Env, context: &Context, text: &str) -> Result<()> {
    let name = env.new_string(CLIPBOARD_SERVICE)?;
    let service = context.get_system_service(env, &name)?;
    let clipboard = env.cast_local::<ClipboardManager>(service)?;
    let label = env.new_string("Message")?;
    let text = env.new_string(text)?;
    let clip = ClipData::new_plain_text(env, &label, &text)?;
    clipboard.set_primary_clip(env, &clip)
}

impl Screen for Conversation {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    /// The bar above the field says what a reply or an edit is about.
    fn room(&self) -> f32 {
        const BAR: f32 = 48.;
        const LINE: f32 = 28.;
        let has_bar = {
            let chat = &self.state.model.borrow().chat;
            chat.edit.is_some() || chat.chat.replying_to().is_some()
        };
        let mut room = FIELD_ROOM;
        if has_bar {
            room += BAR;
        }
        if self.too_long.get() {
            room += LINE;
        }
        room
    }

    fn text_changed(&self, env: &mut Env, _: &Host, _: String) -> Result<()> {
        self.check_length(env).map(drop)
    }

    fn fill(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.composer.watch(env, host, self.number)?;
        self.check_length(env)?;
        let typing = self.state.model.borrow_mut().chat.typing.take();
        if let Some(typing) = typing {
            let editing = self.editing();
            self.composer.restore_cursor(env, editing, typing.cursor)?;
            host.open_keyboard_at_start(env, typing.keyboard)?;
        }
        self.list.fill(env)?;
        let (start, inside) = {
            let model = self.state.model.borrow();
            let id = model.chat.start_at();
            let start = id.map(|id| (id, model.chat.position(id)));
            let inside = model.chat.reading.map(|reading| (reading, start));
            (start, inside)
        };
        if let Some(((id, above), Some((_, position)))) = inside
            && above > 0.
        {
            return self
                .list
                .hold_inside(env, &host.style, (id, above), position);
        }
        // Before the list is attached, so that its first frame is in place.
        match start {
            Some((id, position)) => self.list.hold_at(env, &host.style, id, position),
            None => self.list.follow_end(env, self.rows()),
        }
    }

    fn collect(&self, env: &mut Env, host: &Host) -> Result<()> {
        let draft = self.composer.text(env)?;
        let edited = if self.editing() {
            Some(self.composer.edited_text(env)?)
        } else {
            None
        };
        let reading = self.list.reading(env)?;
        let cursor = self.composer.cursor(env, edited.is_some())?;
        let typing = cursor.map(|cursor| Typing {
            cursor,
            keyboard: host.has_keyboard(),
        });
        let mut model = self.state.model.borrow_mut();
        model.chat.typed(draft, edited);
        model.chat.typing = typing;
        // A held row stays the one to go back to. The first row in view is the one
        // above it, and would move the page back a little every time.
        let first = reading.map(|place| (model.chat.id(place.row), place.above));
        model.chat.reading = self.list.held().map(|id| (id, 0.)).or(first);
        Ok(())
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.base.close(env, host)?;
        self.list.close(env)
    }

    /// Ends an edit, or else leaves the conversation.
    fn back(&self, env: &mut Env, host: &Host) -> Result<()> {
        if self.editing() {
            return self.cancel_edit(env);
        }
        self.collect(env, host)?;
        self.state.model.borrow_mut().chat.leave();
        show(env, host, &self.state)
    }

    fn click(&self, env: &mut Env, host: &Host, id: jint, view: &View) -> Result<()> {
        match id {
            // What a double tap on Save or Cancel can reach. Any of these could
            // use up or replace the draft or reply, or open another edit.
            SEND_BUTTON | CANCEL_BUTTON | MESSAGE_ROW | EDIT_BUTTON if self.just_ended_edit() => {
                Ok(())
            }
            SEND_BUTTON => self.send(env, host),
            OLDER_BUTTON => self.step(env, host, false),
            NEWER_BUTTON => self.step(env, host, true),
            CANCEL_BUTTON => self.cancel_reply(env, host),
            MESSAGE_ROW => self.reply(env, host, view),
            EDIT_BUTTON => self.start_edit(env, host, view),
            SAVE_BUTTON => self.save_edit(env, host),
            CANCEL_EDIT_BUTTON => self.cancel_edit(env),
            _ => Ok(()),
        }
    }

    /// A long press on a message, or TalkBack's “Copy message”.
    fn hold(&self, env: &mut Env, host: &Host, view: &View) -> Result<bool> {
        self.copy(env, host, view)
    }

    fn rows(&self) -> usize {
        self.state.model.borrow().chat.rows()
    }

    fn row_id(&self, position: usize) -> jlong {
        self.state.model.borrow().chat.id(position)
    }

    fn new_row<'local>(
        &self,
        env: &mut Env<'local>,
        host: &Host,
        _: &ViewGroup,
    ) -> Result<View<'local>> {
        rows::new_message(env, host, self.number, MESSAGE_ROW, EDIT_BUTTON)
    }

    fn fill_row(&self, env: &mut Env, host: &Host, row: &View, at: usize) -> Result<()> {
        let content = self.state.model.borrow().chat.row(at);
        match content {
            Some(content) => rows::fill_message(env, &host.style, row, &content),
            None => Ok(()),
        }
    }

    fn row_leaves(&self, env: &mut Env, id: jlong, row: &View) -> Result<()> {
        self.list.row_leaves(env, id, row)
    }

    fn scroll_state(&self, env: &mut Env, state: jint) -> Result<()> {
        self.list.scroll_state(env, state)
    }

    fn scrolled(&self, env: &mut Env) -> Result<()> {
        let has_older = self.state.model.borrow().chat.has_older();
        self.list.scrolled(env, has_older)
    }

    fn later(&self, env: &mut Env) -> Result<()> {
        self.list.ready();
        let count = self.state.model.borrow_mut().chat.load_older();
        if count == 0 {
            return Ok(());
        }
        self.list.grew_above(env, count)
    }

    fn laid_out(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.list.laid_out(env, &host.style, self.rows(), |id| {
            self.state.model.borrow().chat.position(id)
        })
    }
}
