//! What Rust does with each Android callback. The generated bridge calls these.
//!
//! Android calls all of them on its main thread, so sessions live there and
//! nothing is shared. A session is dropped with its activity. Each navigation
//! starts a new screen, and a callback from an earlier one does nothing.
//!
//! Changing a view can call straight back in here (setting an adapter asks for
//! its count, and setting text reports a change), so no `RefCell` stays borrowed
//! across a call to Android.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use aulora_chat::{Chat, SessionFile};
use jni::{
    Env,
    errors::Result,
    objects::{JCharSequence, JClass, JObjectArray, JString},
    refs::{Global, IntoAuto as _, Reference as _},
    sys::{jboolean, jint, jlong},
};

use crate::{
    android::{Activity, Bundle, Context, SpikeActivity, View, ViewConfiguration, ViewGroup},
    edit::Edit,
    saved::{Saved, Store, Thread},
    screen::{
        self, BACK_BUTTON, CANCEL_BUTTON, CANCEL_EDIT_BUTTON, CLEAR_BUTTON, EDIT_BUTTON,
        MESSAGE_ROW, NEWER_BUTTON, OLDER_BUTTON, Row, SAVE_BUTTON, SEND_BUTTON, Style, Views,
    },
    search::Search,
};

thread_local! {
    static SESSIONS: RefCell<HashMap<jlong, Rc<Session>>> = RefCell::default();
    /// The whole chat, an unfinished edit, and whether the chat's file is unread,
    /// on the way through a rotation. Android creates the new activity right after
    /// the old one ends.
    static RETAINED: RefCell<Option<(Chat, Option<Edit>, bool)>> = RefCell::default();
}

pub struct Session {
    pub id: jlong,
    pub activity: Global<Activity<'static>>,
    pub style: Style,
    pub chat: RefCell<Chat>,
    /// Belongs to the open conversation. Leaving that always ends it first.
    pub edit: RefCell<Option<Edit>>,
    /// Until then, a tap may be the second half of a double tap on Save or Cancel.
    guarded_until: Cell<Option<Instant>>,
    store: Store,
    pub search: RefCell<Search>,
    pub screen: Cell<jint>,
    pub views: RefCell<Option<Rc<Views>>>,
}

fn session(id: jlong) -> Option<Rc<Session>> {
    SESSIONS.with_borrow(|sessions| sessions.get(&id).cloned())
}

/// The session, unless the screen that sent this callback has been replaced.
fn current(id: jlong, screen: jint) -> Option<Rc<Session>> {
    session(id).filter(|session| session.screen.get() == screen)
}

impl Session {
    /// A text field owns its text while someone types. Read the draft, and the
    /// edit if there is one, before anything that uses them or removes the fields.
    fn take_text(&self, env: &mut Env) -> Result<()> {
        let views = self.views.borrow().clone();
        if let Some(composer) = views.as_ref().and_then(|views| views.composer.as_ref()) {
            let text = composer.text(env)?;
            self.chat.borrow_mut().edit(text);
            if self.editing() {
                let text = composer.edited_text(env)?;
                if let Some(edit) = self.edit.borrow_mut().as_mut() {
                    edit.text = text;
                }
            }
        }
        Ok(())
    }

    fn editing(&self) -> bool {
        self.edit.borrow().is_some()
    }

    /// Ends an edit, or else leaves the conversation, or else the search. Android
    /// handles Back when there is none of them.
    fn back(&self, env: &mut Env) -> Result<()> {
        if self.editing() {
            return self.cancel_edit(env);
        }
        self.take_text(env)?;
        let left = self.chat.borrow_mut().back();
        if left {
            self.search.borrow_mut().forget();
            screen::show(env, self)
        } else {
            self.clear_search(env)
        }
    }

    /// A tap can arrive after an edit has hidden Send, and must not use the draft
    /// or the reply that are waiting behind it. The same goes for Cancel reply.
    fn send(&self, env: &mut Env) -> Result<()> {
        if self.editing() {
            return self.keep_editing(env, screen::EDIT_FIRST);
        }
        self.take_text(env)?;
        let sent = self.chat.borrow_mut().send();
        if sent {
            self.search.borrow_mut().forget();
        }
        let views = self.views.borrow().clone();
        match views {
            Some(views) => views.sent(env, sent),
            None => Ok(()),
        }
    }

    /// Starts a reply to the message at `position`. The draft isn't read or
    /// changed, so text that a keyboard is still composing stays as it is.
    fn reply(&self, env: &mut Env, position: jint) -> Result<()> {
        if self.editing() {
            return self.keep_editing(env, screen::EDIT_FIRST);
        }
        let Ok(index) = usize::try_from(position) else {
            return Ok(());
        };
        if !self.chat.borrow_mut().reply_to(index) {
            return Ok(());
        }
        let views = self.views.borrow().clone();
        match views {
            Some(views) => views.replying(env, self, index),
            None => Ok(()),
        }
    }

    /// The row a message is in now, because the list reuses rows for others.
    fn reply_to_row(&self, env: &mut Env, message: &View) -> Result<()> {
        let views = self.views.borrow().clone();
        match views {
            Some(views) => {
                let position = views.position(env, message)?;
                self.reply(env, position)
            }
            None => Ok(()),
        }
    }

    fn cancel_reply(&self, env: &mut Env) -> Result<()> {
        if self.editing() {
            return self.keep_editing(env, screen::EDIT_FIRST);
        }
        self.chat.borrow_mut().cancel_reply();
        let views = self.views.borrow().clone();
        match views {
            Some(views) => views.reply_cancelled(env),
            None => Ok(()),
        }
    }

    /// Starts editing the message that `button` is in. Asks the list which one
    /// that is now, because it reuses rows for others.
    fn edit_row(&self, env: &mut Env, button: &View) -> Result<()> {
        if self.editing() {
            return self.keep_editing(env, screen::EDIT_FIRST);
        }
        let views = self.views.borrow().clone();
        let Some(views) = views else {
            return Ok(());
        };
        let position = views.position(env, button)?;
        let edit = usize::try_from(position)
            .ok()
            .and_then(|index| Edit::start(&self.chat.borrow(), index));
        let Some(edit) = edit else {
            return Ok(());
        };
        self.edit.replace(Some(edit.clone()));
        views.editing(env, self, &edit)
    }

    /// Does nothing without an edit, such as for a second tap that began before
    /// the editor went away. Saving the same text is the same as Cancel.
    fn save_edit(&self, env: &mut Env) -> Result<()> {
        self.take_text(env)?;
        let edit = self.edit.borrow().clone();
        let Some(edit) = edit else {
            return Ok(());
        };
        if edit.is_unchanged() {
            return self.cancel_edit(env);
        }
        if !edit.save(&mut self.chat.borrow_mut()) {
            let reason = if edit.is_blank() {
                screen::BLANK
            } else {
                screen::NOT_SAVED
            };
            return self.keep_editing(env, reason);
        }
        self.edit.replace(None);
        // The message may not match any more. As after Send, the results
        // themselves are searched again on the way back to them.
        self.search.borrow_mut().forget();
        self.end_edit(env, true)
    }

    fn cancel_edit(&self, env: &mut Env) -> Result<()> {
        match self.edit.replace(None) {
            Some(_) => self.end_edit(env, false),
            None => Ok(()),
        }
    }

    /// Send is now where Save was. Cancel reply, or a message, is where Cancel was.
    fn end_edit(&self, env: &mut Env, saved: bool) -> Result<()> {
        let views = self.views.borrow().clone();
        if let Some(views) = views {
            views.edit_ended(env, saved)?;
        }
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

    fn keep_editing(&self, env: &mut Env, reason: &str) -> Result<()> {
        let views = self.views.borrow().clone();
        match views {
            Some(views) => views.keep_editing(env, self, reason),
            None => Ok(()),
        }
    }

    /// Goes to another match. The message field isn't touched, so the keyboard and
    /// any text it is still composing stay as they are.
    fn step(&self, env: &mut Env, newer: bool) -> Result<()> {
        self.search.borrow_mut().step(newer);
        let views = self.views.borrow().clone();
        match views {
            Some(views) => views.stepped(env, self),
            None => Ok(()),
        }
    }

    /// Copies the message in a row, and nothing but its text. Takes no focus, so
    /// the message field and the keyboard stay as they are.
    fn copy(&self, env: &mut Env, message: &View) -> Result<bool> {
        let views = self.views.borrow().clone();
        let Some(views) = views else {
            return Ok(false);
        };
        // Asked now, because the list reuses its rows for other messages.
        let position = views.position(env, message)?;
        let body = usize::try_from(position).ok().and_then(|index| {
            let chat = self.chat.borrow();
            chat.messages()
                .get(index)
                .map(|message| message.body.clone())
        });
        match body {
            Some(body) => screen::copy(env, &self.activity, message, &body),
            None => Ok(false),
        }
    }

    fn filter(&self, env: &mut Env, query: String) -> Result<()> {
        let (before, after) = {
            let mut search = self.search.borrow_mut();
            let before = search.summary();
            search.set(&self.chat.borrow(), query);
            (before, search.summary())
        };
        let views = self.views.borrow().clone();
        match views {
            Some(views) => views.filtered(env, self, before, after),
            None => Ok(()),
        }
    }

    /// Emptying the field reports a change, which resets the filter.
    fn clear_search(&self, env: &mut Env) -> Result<()> {
        let views = self.views.borrow().clone();
        match views {
            Some(views) => views.clear_search(env),
            None => Ok(()),
        }
    }
}

pub fn on_create<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    activity: SpikeActivity<'local>,
    state: Bundle<'local>,
) -> Result<()> {
    let activity = env.cast_local::<Activity>(activity)?;
    let file = session_file(env, &activity);
    let (store, chat, edit) = if let Some((chat, edit, unread)) = RETAINED.take() {
        (Store::resume(file, unread), chat, edit)
    } else if state.is_null() {
        let (store, chat) = Store::load(file);
        (store, chat, None)
    } else {
        let key = env.new_string(UNREAD)?;
        let unread = state.get_int(env, &key, 0)? != 0;
        let saved = read(env, &state)?;
        let (store, chat) = if unread {
            (Store::resume(file, true), saved.restore())
        } else {
            let (store, cached) = Store::load(file);
            (store, saved.recover(&cached))
        };
        // Absent without an edit, and in state from an older version.
        let edit = get_strings(env, &state, EDIT)?
            .try_into()
            .ok()
            .and_then(|saved| Edit::from_saved(&chat, saved));
        (store, chat, edit)
    };
    let session = Rc::new(Session {
        id,
        style: Style::load(env, &activity)?,
        activity: env.new_global_ref(&activity)?,
        chat: RefCell::new(chat),
        edit: RefCell::new(edit),
        guarded_until: Cell::default(),
        store,
        search: RefCell::default(),
        screen: Cell::new(0),
        views: RefCell::default(),
    });
    SESSIONS.with_borrow_mut(|sessions| sessions.insert(id, session.clone()));
    screen::show(env, &session)
}

/// In the app's private storage, and left out of backups and device transfers.
fn session_file(env: &mut Env, activity: &Activity) -> Option<SessionFile> {
    let context: &Context = activity.as_ref();
    let directory = context
        .get_no_backup_files_dir(env)
        .and_then(|directory| directory.get_absolute_path(env))
        .and_then(|path| path.try_to_string(env));
    match directory {
        Ok(directory) => Some(SessionFile::new(Path::new(&directory).join("session"))),
        Err(_) => {
            // The app still works without the file, so nothing is thrown.
            env.exception_clear();
            None
        }
    }
}

pub fn on_pause<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
) -> Result<()> {
    store(env, id)
}

/// Saves again, in case the first try failed or a keyboard finished its text late.
pub fn on_stop<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
) -> Result<()> {
    store(env, id)
}

fn store(env: &mut Env, id: jlong) -> Result<()> {
    // A finished activity can stop after its replacement has saved.
    let replaced = SESSIONS.with_borrow(|sessions| sessions.keys().any(|&other| other > id));
    match session(id) {
        Some(session) if !replaced => {
            session.take_text(env)?;
            session.store.save(&session.chat.borrow());
            Ok(())
        }
        _ => Ok(()),
    }
}

pub fn on_save_instance_state<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
    state: Bundle<'local>,
) -> Result<()> {
    let Some(session) = session(id) else {
        return Ok(());
    };
    session.take_text(env)?;
    let saved = Saved::capture(&session.chat.borrow());
    write(env, &state, &saved)?;
    let edit = session.edit.borrow().clone();
    if let Some(edit) = edit {
        let saved = edit.to_saved(&session.chat.borrow());
        put_strings(env, &state, EDIT, &saved.each_ref().map(String::as_str))?;
    }
    let key = env.new_string(UNREAD)?;
    state.put_int(env, &key, session.store.unread().into())
}

pub fn on_destroy<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
) -> Result<()> {
    // Dropped after the borrow ends, because it releases Java references.
    let ended = SESSIONS.with_borrow_mut(|sessions| sessions.remove(&id));
    if let Some(session) = ended
        && session.activity.is_changing_configurations(env)?
    {
        let (chat, edit) = (session.chat.take(), session.edit.take());
        RETAINED.set(Some((chat, edit, session.store.unread())));
    }
    Ok(())
}

pub fn get_count<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<jint> {
    Ok(current(id, screen).map_or(0, |session| {
        let chat = session.chat.borrow();
        let count = match chat.selected() {
            Some(_) => chat.messages().len(),
            None => session.search.borrow().summary().matches,
        };
        count as jint
    }))
}

pub fn get_view<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    position: jint,
    recycled: View<'local>,
    parent: ViewGroup<'local>,
) -> Result<View<'local>> {
    let Some(session) = current(id, screen) else {
        // Android requires a view, even from an adapter that is on its way out.
        return screen::empty_row(env, &parent);
    };
    let row = {
        let chat = session.chat.borrow();
        let search = session.search.borrow();
        let index = position as usize;
        let reading = chat.selected().is_some();
        let row = if reading {
            chat.messages().get(index).map(|message| Row {
                conversation: false,
                found: search.found() == Some(index),
                editable: chat.can_edit(index),
                first: message.author,
                second: message.body.clone(),
            })
        } else {
            search.hit(index).map(|hit| Row {
                conversation: true,
                found: false,
                editable: false,
                first: chat.conversations()[hit.conversation].title,
                second: hit.preview.clone().unwrap_or_default(),
            })
        };
        // The two kinds of row hold different views, so keep the kind.
        row.unwrap_or_else(|| Row {
            conversation: !reading,
            ..Row::default()
        })
    };
    session.style.row(env, &session, recycled, &parent, &row)
}

pub fn on_item_click<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    position: jint,
) -> Result<()> {
    let Some(session) = current(id, screen) else {
        return Ok(());
    };
    let reading = session.chat.borrow().selected().is_some();
    if reading {
        // Enter on a hardware keyboard. Touch and TalkBack click the row itself.
        return session.reply(env, position);
    }
    let opened = session
        .search
        .borrow_mut()
        .open(&mut session.chat.borrow_mut(), position as usize);
    if opened {
        screen::show(env, &session)?;
    }
    Ok(())
}

pub fn on_click<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    button: View<'local>,
) -> Result<()> {
    let Some(session) = current(id, screen) else {
        return Ok(());
    };
    match button.get_id(env)? {
        // What a double tap on Save or Cancel can reach. Any of these could use up
        // or replace the draft or reply, or open another edit.
        SEND_BUTTON | CANCEL_BUTTON | MESSAGE_ROW | EDIT_BUTTON if session.just_ended_edit() => {
            Ok(())
        }
        BACK_BUTTON => session.back(env),
        SEND_BUTTON => session.send(env),
        CLEAR_BUTTON => session.clear_search(env),
        OLDER_BUTTON => session.step(env, false),
        NEWER_BUTTON => session.step(env, true),
        CANCEL_BUTTON => session.cancel_reply(env),
        MESSAGE_ROW => session.reply_to_row(env, &button),
        EDIT_BUTTON => session.edit_row(env, &button),
        SAVE_BUTTON => session.save_edit(env),
        CANCEL_EDIT_BUTTON => session.cancel_edit(env),
        _ => Ok(()),
    }
}

/// A long press on a message, or TalkBack's “Copy message”. Android vibrates if
/// this returns true.
pub fn on_long_click<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    message: View<'local>,
) -> Result<jboolean> {
    match current(id, screen) {
        Some(session) => session.copy(env, &message),
        None => Ok(false),
    }
}

pub fn on_text_changed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    text: JCharSequence<'local>,
) -> Result<()> {
    let Some(session) = current(id, screen) else {
        return Ok(());
    };
    let query = screen::to_string(env, &text)?;
    session.filter(env, query)
}

pub fn on_back_invoked<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<()> {
    match current(id, screen) {
        Some(session) => session.back(env),
        None => Ok(()),
    }
}

/// A touch starts a touch scroll. TalkBack's scroll actions start a smooth one,
/// which Android reports as a fling. Going to a match reports neither.
pub fn on_scroll_state_changed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    state: jint,
) -> Result<()> {
    const SCROLL_STATE_IDLE: jint = 0;
    if state != SCROLL_STATE_IDLE
        && let Some(session) = current(id, screen)
    {
        let views = session.views.borrow().clone();
        if let Some(views) = views {
            views.release(env)?;
        }
    }
    Ok(())
}

/// Runs after each layout of a conversation.
pub fn on_global_layout<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<()> {
    let Some(session) = current(id, screen) else {
        return Ok(());
    };
    let views = session.views.borrow().clone();
    match views {
        Some(views) => views.laid_out(env, &session.style),
        None => Ok(()),
    }
}

const SELECTED: &str = "selected";
const DRAFTS: &str = "drafts";
const UNREAD: &str = "unread";
const EDIT: &str = "edit";

fn write(env: &mut Env, bundle: &Bundle, saved: &Saved) -> Result<()> {
    let key = env.new_string(SELECTED)?;
    bundle.put_int(env, &key, saved.selected.map_or(-1, |index| index as jint))?;
    let drafts: Vec<&str> = saved.threads.iter().map(|t| t.draft.as_str()).collect();
    put_strings(env, bundle, DRAFTS, &drafts)?;
    for (index, thread) in saved.threads.iter().enumerate() {
        let added: Vec<&str> = thread.added.iter().map(String::as_str).collect();
        put_strings(env, bundle, &format!("added:{index}"), &added)?;
        if let Some([author, excerpt]) = &thread.reply {
            let reply = [author.as_str(), excerpt.as_str()];
            put_strings(env, bundle, &format!("reply:{index}"), &reply)?;
        }
    }
    Ok(())
}

fn read(env: &mut Env, bundle: &Bundle) -> Result<Saved> {
    let key = env.new_string(SELECTED)?;
    let selected = usize::try_from(bundle.get_int(env, &key, -1)?).ok();
    let mut threads = Vec::new();
    for (index, draft) in get_strings(env, bundle, DRAFTS)?.into_iter().enumerate() {
        let added = get_strings(env, bundle, &format!("added:{index}"))?;
        // Absent without a reply, and in state from an older version.
        let reply = get_strings(env, bundle, &format!("reply:{index}"))?;
        threads.push(Thread {
            draft,
            reply: reply.try_into().ok(),
            added,
        });
    }
    Ok(Saved { selected, threads })
}

fn put_strings(env: &mut Env, bundle: &Bundle, key: &str, values: &[&str]) -> Result<()> {
    let key = env.new_string(key)?;
    let array = JObjectArray::<JString>::new(env, values.len(), JString::null())?;
    for (index, value) in values.iter().enumerate() {
        let value = env.new_string(value)?.auto();
        array.set_element(env, index, &value)?;
    }
    bundle.put_string_array(env, &key, &array)
}

fn get_strings(env: &mut Env, bundle: &Bundle, key: &str) -> Result<Vec<String>> {
    let key = env.new_string(key)?;
    let array = bundle.get_string_array(env, &key)?;
    if array.is_null() {
        return Ok(Vec::new());
    }
    (0..array.len(env)?)
        .map(|index| array.get_element(env, index)?.auto().try_to_string(env))
        .collect()
}
