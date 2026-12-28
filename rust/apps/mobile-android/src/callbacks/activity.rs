//! An activity's life: what it starts from, and what it leaves behind.
//!
//! A rotation or a theme change hands the whole model to the next activity in
//! memory. If Android ends the process, `Saved` comes back through a `Bundle`.

use std::{cell::RefCell, path::Path, rc::Rc};

use aulora_chat::SessionFile;
use aulora_ui_android::Host;
use jni::{
    Env,
    errors::Result,
    objects::{JClass, JIntArray, JObjectArray, JString},
    refs::{IntoAuto as _, Reference as _},
    sys::{jint, jlong},
};

use crate::{
    android::{Activity, Bundle, Context, Intent, PrintWriter, SpikeActivity},
    model::{
        Model,
        chat::{ChatModel, Typing},
        edit::Edit,
        saved::{Saved, Store, Thread},
    },
    screens,
    state::{self, Session, State},
    voice,
};

/// An `am start --ei` extra: how many synthetic older messages to load. Only a build for
/// the device tests knows it.
#[cfg(feature = "archive")]
const ARCHIVE: &str = "archive";

thread_local! {
    /// The model, and whether its file is unread, on the way through a rotation.
    /// Android creates the new activity right after the old one ends.
    static RETAINED: RefCell<Option<(Model, bool)>> = RefCell::default();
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
    // Without saved state this is a new start, and what a rotation left behind is old.
    let retained = RETAINED.take().filter(|_| !state.is_null());
    let (store, model) = match retained {
        Some((model, unread)) => (Store::resume(file, unread), model),
        None => {
            let (store, chat, edit, audio) = if state.is_null() {
                let (store, chat) = Store::load(file);
                (store, chat, None, false)
            } else {
                restore(env, &state, file)?
            };
            let mut chat = ChatModel::new(chat, edit);
            if !state.is_null() {
                chat.typing = restore_typing(env, &state)?;
            }
            chat.load_archive(archive(env, &activity)?);
            let intent = activity.get_intent(env)?;
            let opens = state.is_null() && !intent.is_null() && voice::is_open(env, &intent)?;
            let audio = audio || opens;
            (store, Model { chat, audio })
        }
    };
    let host = Host::open(env, id, &activity)?;
    let state = Rc::new(State::new(model, store));
    state::insert(Session {
        host: host.clone(),
        state: state.clone(),
    });
    screens::show(env, &host, &state)
}

/// The notification leads back to the audio screen, whatever is open.
pub fn on_new_intent<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
    intent: Intent<'local>,
) -> Result<()> {
    let Some(session) = state::get(id) else {
        return Ok(());
    };
    if intent.is_null() || !voice::is_open(env, &intent)? {
        return Ok(());
    }
    session.host.collect(env)?;
    session.state.model.borrow_mut().audio = true;
    screens::show(env, &session.host, &session.state)
}

#[cfg(not(feature = "archive"))]
fn archive(_: &mut Env, _: &Activity) -> Result<usize> {
    Ok(0)
}

#[cfg(feature = "archive")]
fn archive(env: &mut Env, activity: &Activity) -> Result<usize> {
    let intent = activity.get_intent(env)?;
    if intent.is_null() {
        return Ok(0);
    }
    let name = env.new_string(ARCHIVE)?;
    let size = intent.get_int_extra(env, &name, 0)?;
    Ok(usize::try_from(size).unwrap_or(0))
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
    if let Some(session) = state::get(id) {
        // Whoever comes back finds the keyboard as they left it.
        session.host.open_keyboard_at_start(env, false)?;
    }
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
    match state::get(id) {
        // A finished activity can stop after its replacement has saved.
        Some(session) if session.host.is_newest() => {
            session.host.collect(env)?;
            session.state.keep();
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
    let Some(session) = state::get(id) else {
        return Ok(());
    };
    session.host.collect(env)?;
    let (saved, edit, audio, typing) = {
        let model = session.state.model.borrow();
        let chat = &model.chat.chat;
        let edit = model.chat.edit.as_ref().map(|edit| edit.to_saved(chat));
        (Saved::capture(chat), edit, model.audio, model.chat.typing)
    };
    write(env, &state, &saved)?;
    if let Some(edit) = edit {
        put_strings(env, &state, EDIT, &edit.each_ref().map(String::as_str))?;
    }
    if let Some(typing) = typing {
        put_int(env, &state, CURSOR_START, typing.cursor.0)?;
        put_int(env, &state, CURSOR_END, typing.cursor.1)?;
        put_int(env, &state, KEYBOARD, typing.keyboard.into())?;
    }
    put_int(env, &state, AUDIO, audio.into())?;
    put_int(env, &state, UNREAD, session.state.unread().into())
}

pub fn on_destroy<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
) -> Result<()> {
    let Some(session) = state::get(id) else {
        return Ok(());
    };
    let retained = session.host.activity.is_changing_configurations(env)?;
    let ended = session.host.end(env);
    // Even if that failed. Dropping it releases every reference to the activity.
    state::remove(id);
    if retained {
        let model = session.state.model.take();
        RETAINED.set(Some((model, session.state.unread())));
    }
    ended
}

pub fn on_request_permissions_result<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
    _: jint,
    permissions: JObjectArray<'local, JString<'local>>,
    results: JIntArray<'local>,
) -> Result<()> {
    const GRANTED: jint = 0;
    let Some(session) = state::get(id) else {
        return Ok(());
    };
    let mut granted = vec![-1; results.len(env)?];
    results.get_region(env, 0, &mut granted)?;
    let mut answers = Vec::new();
    for (index, result) in granted.into_iter().enumerate() {
        let name = permissions.get_element(env, index)?.try_to_string(env)?;
        answers.push((name, result == GRANTED));
    }
    voice::answered(env, &session.host.activity, &answers)
}

/// Only before Android 13. Newer versions ask whoever has registered.
pub fn on_back_pressed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
) -> Result<()> {
    match state::get(id).map(|session| session.host) {
        Some(host) => host.go_back(env),
        None => Ok(()),
    }
}

/// `adb shell dumpsys activity`, which only the shell and the system can ask for.
pub fn dump<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
    writer: PrintWriter<'local>,
) -> Result<()> {
    let Some(session) = state::get(id) else {
        return Ok(());
    };
    let line = env.new_string(session.host.report(voice::report()))?;
    writer.println(env, &line)
}

const SELECTED: &str = "selected";
const DRAFTS: &str = "drafts";
const UNREAD: &str = "unread";
const EDIT: &str = "edit";
const AUDIO: &str = "audio";
const CURSOR_START: &str = "cursor-start";
const CURSOR_END: &str = "cursor-end";
const KEYBOARD: &str = "keyboard";

type Restored = (Store, aulora_chat::Chat, Option<Edit>, bool);

fn restore(env: &mut Env, state: &Bundle, file: Option<SessionFile>) -> Result<Restored> {
    let unread = get_int(env, state, UNREAD, 0)? != 0;
    let saved = read(env, state)?;
    let (store, mut chat) = if unread {
        (Store::resume(file, true), saved.restore())
    } else {
        let (store, cached) = Store::load(file);
        (store, saved.recover(&cached))
    };
    // Absent without an edit, and in state from an older version.
    let edit = get_strings(env, state, EDIT)?
        .try_into()
        .ok()
        .and_then(|saved| Edit::restore(&mut chat, saved));
    let audio = get_int(env, state, AUDIO, 0)? != 0;
    Ok((store, chat, edit, audio))
}

fn restore_typing(env: &mut Env, state: &Bundle) -> Result<Option<Typing>> {
    let start = get_int(env, state, CURSOR_START, -1)?;
    let end = get_int(env, state, CURSOR_END, -1)?;
    let keyboard = get_int(env, state, KEYBOARD, 0)? != 0;
    Ok((start >= 0 && end >= 0).then_some(Typing {
        cursor: (start, end),
        keyboard,
    }))
}

fn write(env: &mut Env, bundle: &Bundle, saved: &Saved) -> Result<()> {
    let selected = saved.selected.map_or(-1, |index| index as jint);
    put_int(env, bundle, SELECTED, selected)?;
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
    let selected = usize::try_from(get_int(env, bundle, SELECTED, -1)?).ok();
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

fn put_int(env: &mut Env, bundle: &Bundle, key: &str, value: jint) -> Result<()> {
    let key = env.new_string(key)?;
    bundle.put_int(env, &key, value)
}

fn get_int(env: &mut Env, bundle: &Bundle, key: &str, missing: jint) -> Result<jint> {
    let key = env.new_string(key)?;
    bundle.get_int(env, &key, missing)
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
