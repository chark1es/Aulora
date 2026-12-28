//! An activity's life: what it starts from, and what it leaves behind.
//!
//! A rotation or a theme change hands the whole model to the next activity in
//! memory. If Android ends the process, `Saved` comes back through a `Bundle`.

use std::{cell::RefCell, path::Path, rc::Rc};

use aulora_chat::SessionFile;
use jni::{
    Env,
    errors::Result,
    objects::{JClass, JIntArray, JObjectArray, JString},
    refs::{IntoAuto as _, Reference as _},
    sys::{jint, jlong},
};

use crate::{
    android::{Activity, Bundle, Context, PrintWriter, SpikeActivity},
    diagnostics,
    model::{
        Model,
        chat::ChatModel,
        edit::Edit,
        saved::{Saved, Store, Thread},
    },
    screens,
    session::{self, Session},
    voice,
    widgets::Style,
};

/// An `am start --ei` extra: how many synthetic older messages to load. Launchers
/// never send it.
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
    diagnostics::count(|counts| &counts.sessions);
    let activity = env.cast_local::<Activity>(activity)?;
    let file = session_file(env, &activity);
    let (store, model) = match RETAINED.take() {
        Some((model, unread)) => (Store::resume(file, unread), model),
        None => {
            let (store, chat, edit, audio) = if state.is_null() {
                let (store, chat) = Store::load(file);
                (store, chat, None, false)
            } else {
                restore(env, &state, file)?
            };
            let mut chat = ChatModel::new(chat, edit);
            chat.load_archive(archive(env, &activity)?);
            (store, Model { chat, audio })
        }
    };
    // Before Android 15 the window would make room for the bars by itself.
    let window = activity.get_window(env)?;
    window.set_decor_fits_system_windows(env, false)?;
    let style = Style::load(env, &activity)?;
    let activity = env.new_global_ref(&activity)?;
    let session = Rc::new(Session::new(id, activity, style, model, store));
    session::insert(session.clone());
    screens::show(env, &session)
}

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
    match session::get(id) {
        // A finished activity can stop after its replacement has saved.
        Some(session) if session::is_newest(id) => {
            session.collect(env)?;
            session.store.save(&session.model.borrow().chat.chat);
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
    let Some(session) = session::get(id) else {
        return Ok(());
    };
    session.collect(env)?;
    let (saved, edit, audio) = {
        let model = session.model.borrow();
        let chat = &model.chat.chat;
        let edit = model.chat.edit.as_ref().map(|edit| edit.to_saved(chat));
        (Saved::capture(chat), edit, model.audio)
    };
    write(env, &state, &saved)?;
    if let Some(edit) = edit {
        put_strings(env, &state, EDIT, &edit.each_ref().map(String::as_str))?;
    }
    put_int(env, &state, AUDIO, audio.into())?;
    put_int(env, &state, UNREAD, session.store.unread().into())
}

pub fn on_destroy<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
) -> Result<()> {
    let Some(session) = session::get(id) else {
        return Ok(());
    };
    let retained = session.activity.is_changing_configurations(env)?;
    let closed = session.close(env);
    // Even if that failed. Dropping it releases every reference to the activity.
    session::remove(id);
    if retained {
        let model = session.model.take();
        RETAINED.set(Some((model, session.store.unread())));
    }
    closed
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
    let Some(session) = session::get(id) else {
        return Ok(());
    };
    let mut granted = vec![-1; results.len(env)?];
    results.get_region(env, 0, &mut granted)?;
    let mut answers = Vec::new();
    for (index, result) in granted.into_iter().enumerate() {
        let name = permissions.get_element(env, index)?.try_to_string(env)?;
        answers.push((name, result == GRANTED));
    }
    voice::answered(env, &session.activity, &answers)
}

/// `adb shell dumpsys activity`, which only the shell and the system can ask for.
pub fn dump<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: SpikeActivity<'local>,
    writer: PrintWriter<'local>,
) -> Result<()> {
    let rows = match session::get(id) {
        Some(session) => session.shown().map_or(0, |shown| shown.rows(&session)),
        None => 0,
    };
    let (live, late) = session::counts();
    let mut more = vec![("live", live as u64), ("late", late), ("rows", rows as u64)];
    more.extend(voice::report());
    let line = env.new_string(diagnostics::report(&more))?;
    writer.println(env, &line)
}

const SELECTED: &str = "selected";
const DRAFTS: &str = "drafts";
const UNREAD: &str = "unread";
const EDIT: &str = "edit";
const AUDIO: &str = "audio";

type Restored = (Store, aulora_chat::Chat, Option<Edit>, bool);

fn restore(env: &mut Env, state: &Bundle, file: Option<SessionFile>) -> Result<Restored> {
    let unread = get_int(env, state, UNREAD, 0)? != 0;
    let saved = read(env, state)?;
    let (store, chat) = if unread {
        (Store::resume(file, true), saved.restore())
    } else {
        let (store, cached) = Store::load(file);
        (store, saved.recover(&cached))
    };
    // Absent without an edit, and in state from an older version.
    let edit = get_strings(env, state, EDIT)?
        .try_into()
        .ok()
        .and_then(|saved| Edit::from_saved(&chat, saved));
    let audio = get_int(env, state, AUDIO, 0)? != 0;
    Ok((store, chat, edit, audio))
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
