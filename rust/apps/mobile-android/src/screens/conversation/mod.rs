//! The open conversation: its messages, the message field, and the editor.

mod composer;
mod steps;

use std::{
    cell::Cell,
    time::{Duration, Instant},
};

use jni::{
    Env,
    errors::Result,
    sys::{jint, jlong},
};

use self::{
    composer::{Composer, EDITING},
    steps::Steps,
};
use super::{Base, Screen, rows, show};
use crate::{android::*, diagnostics, model::chat::Saving, session::Session, widgets::*};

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
const NOT_SAVED: &str = "Couldn’t change the message";
const COPIED: &str = "Message copied";
const NOT_COPIED: &str = "Couldn’t copy the message";

pub struct Conversation {
    number: jint,
    base: Base,
    list: List,
    composer: Composer,
    steps: Option<Steps>,
    /// Until then, a tap may be the second half of a double tap on Save or Cancel.
    guarded_until: Cell<Option<Instant>>,
}

impl Conversation {
    pub fn new(env: &mut Env, session: &Session, number: jint) -> Result<Self> {
        let (title, draft, reply, place, edit) = {
            let model = session.model.borrow();
            let chat = &model.chat;
            (
                chat.title().unwrap_or_default(),
                chat.chat.draft().to_owned(),
                chat.reply_preview(),
                chat.search.place(),
                chat.edit.clone(),
            )
        };
        let background = session.style.palette.chat;
        let frame = Frame::new(env, session, number, title, background, true)?;
        let click = &frame.click;
        let steps = match place {
            Some(place) => Some(Steps::new(env, session, &frame.header, place, click)?),
            None => None,
        };
        let list = List::new(env, session, number, &frame.root, "Messages", true)?;
        let composer = Composer::new(env, session, &frame.root, &draft, reply.as_deref(), click)?;
        if let Some(edit) = &edit {
            composer.open_editor(env, edit)?;
        }
        Ok(Self {
            number,
            list,
            composer,
            steps,
            guarded_until: Cell::new(None),
            base: Base::new(env, frame)?,
        })
    }

    fn editing(&self, session: &Session) -> bool {
        session.model.borrow().chat.edit.is_some()
    }

    /// Goes back to the editor if there is one, and says why. A tap can arrive
    /// after an edit has hidden the control, and must not use the draft or the
    /// reply that are waiting behind it.
    fn is_busy(&self, env: &mut Env, session: &Session) -> Result<bool> {
        let editing = self.editing(session);
        if editing {
            self.composer.keep_editing(env, session, EDIT_FIRST)?;
        }
        Ok(editing)
    }

    fn send(&self, env: &mut Env, session: &Session) -> Result<()> {
        if self.is_busy(env, session)? {
            return Ok(());
        }
        self.collect(env, session)?;
        let sent = session.model.borrow_mut().chat.send();
        if !sent {
            self.composer.view().request_focus(env)?;
            return say(env, self.composer.view(), BLANK);
        }
        // Now, because a crash wouldn't wait until the app is paused.
        session.keep();
        self.composer.clear(env)?;
        self.hide_steps(env)?;
        self.list.changed(env)?;
        self.list.follow_end(env, self.rows(session))?;
        say(env, self.composer.view(), ADDED)
    }

    /// Starts a reply. The draft isn't read or changed, so text that a keyboard is
    /// still composing stays as it is.
    fn reply(&self, env: &mut Env, session: &Session, row: &View) -> Result<()> {
        if self.is_busy(env, session)? {
            return Ok(());
        }
        let Some(position) = self.list.position(env, row)? else {
            return Ok(());
        };
        let (id, preview) = {
            let mut model = session.model.borrow_mut();
            if !model.chat.reply(position) {
                return Ok(());
            }
            (model.chat.id(position), model.chat.reply_preview())
        };
        // The preview and the keyboard are about to resize the list.
        self.list.hold(id);
        self.composer.show_reply(env, preview.as_deref())?;
        self.composer.focus(env, session)?;
        say(env, self.composer.view(), &preview.unwrap_or_default())
    }

    fn cancel_reply(&self, env: &mut Env, session: &Session) -> Result<()> {
        if self.is_busy(env, session)? {
            return Ok(());
        }
        session.model.borrow_mut().chat.chat.cancel_reply();
        // First, because the focused Cancel button is about to disappear.
        self.composer.view().request_focus(env)?;
        self.composer.show_reply(env, None)?;
        say(env, self.composer.view(), REPLY_CANCELLED)
    }

    /// Puts the editor in place of the message field, for the message that
    /// `button` is in now. The list reuses its rows for others.
    fn start_edit(&self, env: &mut Env, session: &Session, button: &View) -> Result<()> {
        if self.is_busy(env, session)? {
            return Ok(());
        }
        let Some(position) = self.list.position(env, button)? else {
            return Ok(());
        };
        let (id, edit) = {
            let mut model = session.model.borrow_mut();
            model.chat.start_edit(position);
            (model.chat.id(position), model.chat.edit.clone())
        };
        let Some(edit) = edit else {
            return Ok(());
        };
        // The editor and the keyboard are about to resize the list.
        self.list.hold(id);
        self.composer.open_editor(env, &edit)?;
        self.composer.keep_editing(env, session, EDITING)
    }

    fn save_edit(&self, env: &mut Env, session: &Session) -> Result<()> {
        self.collect(env, session)?;
        let saving = session.model.borrow_mut().chat.save_edit();
        match saving {
            Saving::Saved => {
                session.keep();
                self.hide_steps(env)?;
                self.list.changed(env)?;
                self.end_edit(env, SAVED)
            }
            Saving::Unchanged => self.end_edit(env, EDIT_CANCELLED),
            Saving::Blank => self.composer.keep_editing(env, session, BLANK),
            Saving::Refused => self.composer.keep_editing(env, session, NOT_SAVED),
            Saving::Nothing => Ok(()),
        }
    }

    fn cancel_edit(&self, env: &mut Env, session: &Session) -> Result<()> {
        let edit = session.model.borrow_mut().chat.edit.take();
        match edit {
            Some(_) => self.end_edit(env, EDIT_CANCELLED),
            None => Ok(()),
        }
    }

    /// Brings back the message field. Send is now where Save was. Cancel reply, or
    /// a message, is where Cancel was.
    fn end_edit(&self, env: &mut Env, spoken: &str) -> Result<()> {
        self.composer.close_editor(env)?;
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
    fn step(&self, env: &mut Env, session: &Session, newer: bool) -> Result<()> {
        let (id, position, place, message) = {
            let mut model = session.model.borrow_mut();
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
        self.list.hold_at(env, &session.style, id, position)?;
        match &self.steps {
            Some(steps) => steps.show(env, place, &message),
            None => Ok(()),
        }
    }

    /// Copies the message in a row, and nothing but its text. Takes no focus, so
    /// the message field and the keyboard stay as they are.
    fn copy(&self, env: &mut Env, session: &Session, row: &View) -> Result<bool> {
        // Asked now, because the list reuses its rows for other messages.
        let Some(position) = self.list.position(env, row)? else {
            return Ok(false);
        };
        let Some(body) = session.model.borrow().chat.body(position) else {
            return Ok(false);
        };
        let copied = set_clipboard(env, session.activity.as_ref(), &body).is_ok();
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

    fn fill(&self, env: &mut Env, session: &Session) -> Result<()> {
        self.list.fill(env)?;
        let start = {
            let model = session.model.borrow();
            let id = model.chat.start_at();
            id.map(|id| (id, model.chat.position(id)))
        };
        // Before the list is attached, so that its first frame is in place.
        match start {
            Some((id, position)) => self.list.hold_at(env, &session.style, id, position),
            None => self.list.follow_end(env, self.rows(session)),
        }
    }

    fn collect(&self, env: &mut Env, session: &Session) -> Result<()> {
        let draft = self.composer.text(env)?;
        let edited = if self.editing(session) {
            Some(self.composer.edited_text(env)?)
        } else {
            None
        };
        let reading = self.list.reading(env, self.rows(session))?;
        let mut model = session.model.borrow_mut();
        model.chat.typed(draft, edited);
        // A held row stays the one to go back to. The first row in view is the one
        // above it, and would move the page back a little every time.
        let first = reading.map(|position| model.chat.id(position));
        model.chat.reading = self.list.held().or(first);
        Ok(())
    }

    fn close(&self, env: &mut Env, session: &Session) -> Result<()> {
        self.base.close(env, session)?;
        self.list.close(env)
    }

    /// Ends an edit, or else leaves the conversation.
    fn back(&self, env: &mut Env, session: &Session) -> Result<()> {
        if self.editing(session) {
            return self.cancel_edit(env, session);
        }
        self.collect(env, session)?;
        session.model.borrow_mut().chat.leave();
        show(env, session)
    }

    fn click(&self, env: &mut Env, session: &Session, id: jint, view: &View) -> Result<()> {
        match id {
            // What a double tap on Save or Cancel can reach. Any of these could
            // use up or replace the draft or reply, or open another edit.
            SEND_BUTTON | CANCEL_BUTTON | MESSAGE_ROW | EDIT_BUTTON if self.just_ended_edit() => {
                Ok(())
            }
            SEND_BUTTON => self.send(env, session),
            OLDER_BUTTON => self.step(env, session, false),
            NEWER_BUTTON => self.step(env, session, true),
            CANCEL_BUTTON => self.cancel_reply(env, session),
            MESSAGE_ROW => self.reply(env, session, view),
            EDIT_BUTTON => self.start_edit(env, session, view),
            SAVE_BUTTON => self.save_edit(env, session),
            CANCEL_EDIT_BUTTON => self.cancel_edit(env, session),
            _ => Ok(()),
        }
    }

    /// A long press on a message, or TalkBack's “Copy message”.
    fn hold(&self, env: &mut Env, session: &Session, view: &View) -> Result<bool> {
        self.copy(env, session, view)
    }

    fn rows(&self, session: &Session) -> usize {
        session.model.borrow().chat.rows()
    }

    fn row_id(&self, session: &Session, position: usize) -> jlong {
        session.model.borrow().chat.id(position)
    }

    fn new_row<'local>(
        &self,
        env: &mut Env<'local>,
        session: &Session,
        _: &ViewGroup,
    ) -> Result<View<'local>> {
        rows::new_message(env, session, self.number, MESSAGE_ROW, EDIT_BUTTON)
    }

    fn fill_row(&self, env: &mut Env, session: &Session, row: &View, at: usize) -> Result<()> {
        let content = session.model.borrow().chat.row(at);
        match content {
            Some(content) => rows::fill_message(env, &session.style, row, &content),
            None => Ok(()),
        }
    }

    fn row_leaves(&self, env: &mut Env, id: jlong, row: &View) -> Result<()> {
        self.list.row_leaves(env, id, row)
    }

    fn scroll_state(&self, env: &mut Env, state: jint) -> Result<()> {
        self.list.scroll_state(env, state)
    }

    fn scrolled(&self, env: &mut Env, session: &Session) -> Result<()> {
        let has_older = session.model.borrow().chat.has_older();
        self.list.scrolled(env, self.rows(session), has_older)
    }

    fn later(&self, env: &mut Env, session: &Session) -> Result<()> {
        self.list.ready();
        let count = session.model.borrow_mut().chat.load_older();
        if count == 0 {
            return Ok(());
        }
        diagnostics::count(|counts| &counts.pages);
        self.list.grew_above(env, count)
    }

    fn laid_out(&self, env: &mut Env, session: &Session) -> Result<()> {
        self.list
            .laid_out(env, &session.style, self.rows(session), |id| {
                session.model.borrow().chat.position(id)
            })
    }
}
