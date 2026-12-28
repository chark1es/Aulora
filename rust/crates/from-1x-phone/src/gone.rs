//! What 1.x still has on this phone of an account that somebody deleted in 2.0. 1.x never runs
//! here again, so nothing of it comes back. [`Past::forget`](aulora_from_1x::Past::forget) sees
//! to our own copy.
use std::{collections::BTreeSet, fs, io, path::Path};

use aulora_api_client::Origin;
use aulora_from_1x::{Gone, Removal, remove};
use serde_json::Value;

use crate::{
    ACTIVE, DRAFT, Entries, FOLDER, OUTBOX, PROFILES, Problem, Store, convert, is_sign_in, replace,
    text_of, value,
};

/// Ours. The accounts of which something can still be there, and no name of one.
const FILE: &str = "1x-gone.json";
/// The number of unread messages, by workspace.
const UNREAD: &str = "aulora.workspaceNotifications.v1";
/// What somebody searched for, by workspace and person.
const SEARCHES: &str = "aulora.search.recent:";
/// There is one for each workspace.
const TOKEN: &str = "aulora.auth.token:";
/// Files that somebody opened, by their IDs.
const CACHES: [&str; 2] = ["shared-attachments", "shared-thumbnails"];

/// Somebody has deleted this account from here, so everything goes that 1.x has of it on this
/// phone. Nobody else loses a message. The folders are those of [`find`](crate::find), and
/// `cache` is the system's one for the app. Say [`Removal::words`]. Call it away from the main
/// thread.
///
/// Not for somebody who signs out, or whose session ends: they can come back.
///
/// # Errors
///
/// If this can't be written down, and something is left. Then the next start knows nothing of it.
pub fn forget(
    store: &Store,
    theirs: &Path,
    ours: &Path,
    cache: &Path,
    user: &str,
    address: &str,
) -> io::Result<Removal> {
    let mut gone = list(ours)?;
    let one = Gone::new(user, address);
    if !gone.contains(&one) {
        gone.push(one);
    }
    // First, in case the app ends meanwhile.
    let saved = save(ours, &gone);
    let how = go_on(store, theirs, ours, cache, &gone);
    if how != Removal::Done {
        saved?;
    }
    Ok(how)
}

/// Goes on with what [`forget`] couldn't remove. Call it once after each start, and after
/// [`returned`] for everybody who is signed in.
///
/// # Errors
///
/// If nobody can say now whether there is something to do.
pub fn forget_again(store: &Store, theirs: &Path, ours: &Path, cache: &Path) -> io::Result<()> {
    let gone = list(ours)?;
    if !gone.is_empty() {
        go_on(store, theirs, ours, cache, &gone);
    }
    Ok(())
}

/// This person is signed in, so their account is still there, or there again. Nothing more of
/// it is removed.
///
/// # Errors
///
/// If this can't be written down. Then don't call [`forget_again`].
pub fn returned(ours: &Path, user: &str) -> io::Result<()> {
    let mut gone = list(ours)?;
    let before = gone.len();
    gone.retain(|one| !one.is_user(user));
    if gone.len() == before {
        return Ok(());
    }
    save(ours, &gone)
}

/// Takes the deleted accounts out of our own copy, which was just made. Nobody has opened it yet.
pub(crate) fn leave_out(ours: &Path) -> io::Result<()> {
    let gone = list(ours)?;
    if gone.is_empty() || remove(&gone, Some(&ours.join(FOLDER)), &[]) == Removal::Done {
        Ok(())
    } else {
        Err(io::ErrorKind::ResourceBusy.into())
    }
}

fn list(ours: &Path) -> io::Result<Vec<Gone>> {
    let text = text_of(&ours.join(FILE))?;
    let gone = text.and_then(|text| serde_json::from_str(&text).ok());
    Ok(gone.unwrap_or_default())
}

fn save(ours: &Path, gone: &[Gone]) -> io::Result<()> {
    if gone.is_empty() {
        return missing_is_fine(fs::remove_file(ours.join(FILE)));
    }
    fs::create_dir_all(ours)?;
    replace(ours, FILE, &serde_json::to_string(gone)?)
}

fn missing_is_fine(how: io::Result<()>) -> io::Result<()> {
    match how {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        how => how,
    }
}

fn go_on(store: &Store, theirs: &Path, ours: &Path, cache: &Path, gone: &[Gone]) -> Removal {
    let theirs = theirs.join(FOLDER);
    let files = remove(gone, Some(&theirs), &[]);
    // Without the store, nobody can say which files other people still need.
    let is_done = clean(store, gone).is_ok_and(|mut unsent| {
        for name in ["recovery.json", "recovery.json.new"] {
            match text_of(&theirs.join(name)) {
                Ok(text) => unsent.extend(text),
                Err(_) => return false,
            }
        }
        empty(cache, &unsent).is_ok()
    });
    // If the list stays although nothing is left, the next start finds nothing to do.
    if is_done && files == Removal::Done {
        let _ = save(ours, &[]);
        Removal::Done
    } else {
        Removal::Later
    }
}

fn is_looked_at(key: &str) -> bool {
    [PROFILES, ACTIVE, UNREAD].contains(&key) || key.starts_with(OUTBOX)
}

/// Whose key it is. Nothing if it isn't one person's, or if nobody can tell.
fn user_of(key: &str) -> Option<String> {
    for prefix in [OUTBOX, DRAFT] {
        if key.starts_with(prefix) {
            return convert::owner(key, prefix).1;
        }
    }
    // An address has colons too, and an ID has none.
    let (_, user) = key.strip_prefix(SEARCHES)?.rsplit_once(':')?;
    Some(user.to_owned())
}

/// Takes the accounts out of the store. Returns what other people haven't sent.
fn clean(store: &Store, gone: &[Gone]) -> Result<Vec<String>, Problem> {
    let Some(entries) = store.read(is_looked_at)? else {
        return Ok(vec![]);
    };
    let is_theirs = |key: &str| {
        let user = user_of(key);
        user.is_some_and(|user| gone.iter().any(|gone| gone.is_user(&user)))
    };
    let Workspaces { keys, new, is_last } = workspaces(&entries, gone).unwrap_or_default();
    // The cookie is one for all workspaces, so it goes with the last of them.
    let goes = |key: &str| is_theirs(key) || keys.contains(key) || (is_last && is_sign_in(key));
    store.change(&goes, &new)?;
    let others = entries
        .into_iter()
        .filter(|(key, _)| key.starts_with(OUTBOX) && !is_theirs(key));
    Ok(others.map(|(_, value)| value).collect())
}

/// What has to change because workspaces go.
#[derive(Default)]
struct Workspaces {
    keys: BTreeSet<String>,
    new: Vec<(&'static str, String)>,
    /// No other workspace is left.
    is_last: bool,
}

/// Nothing if none of them is in 1.x's list, or if nobody can read that.
fn workspaces(entries: &Entries, gone: &[Gone]) -> Option<Workspaces> {
    let list: Value = serde_json::from_str(value(entries, PROFILES)?).ok()?;
    let site = |one: &Value| Origin::parse(one["siteUrl"].as_str()?).ok();
    let (out, left): (Vec<&Value>, Vec<&Value>) = list.as_array()?.iter().partition(|one| {
        let address = one["baseUrl"].as_str();
        address.is_some_and(|typed| gone.iter().any(|gone| gone.is_workspace(typed)))
    });
    if out.is_empty() {
        return None;
    }
    let mut all = Workspaces {
        is_last: left.is_empty(),
        ..Workspaces::default()
    };
    let ids: Vec<&str> = out.iter().filter_map(|one| one["id"].as_str()).collect();
    if value(entries, ACTIVE).is_some_and(|active| ids.contains(&active)) {
        all.keys.insert(ACTIVE.to_owned());
    }
    // Two workspaces on one host have one session, and the other one still needs it.
    let needed: Vec<Origin> = left.iter().filter_map(|one| site(one)).collect();
    let sites = out.iter().filter_map(|one| site(one));
    let sites = sites.filter(|site| !needed.contains(site));
    all.keys.extend(sites.map(|site| format!("{TOKEN}{site}")));
    let unread = value(entries, UNREAD).and_then(|text| serde_json::from_str(text).ok());
    if let Some(Value::Object(mut unread)) = unread {
        for by_workspace in unread.values_mut().filter_map(Value::as_object_mut) {
            by_workspace.retain(|id, _| !ids.contains(&id.as_str()));
        }
        all.new.push((UNREAD, Value::Object(unread).to_string()));
    }
    // The last one, because the next try learns from it what else has to go.
    let left: Vec<Value> = left.into_iter().cloned().collect();
    all.new.push((PROFILES, Value::Array(left).to_string()));
    Some(all)
}

/// Removes the files that people opened. The server has them too. One that an unsent message
/// names stays, because it may be nowhere else.
fn empty(cache: &Path, unsent: &[String]) -> io::Result<()> {
    for folder in CACHES {
        let files = match fs::read_dir(cache.join(folder)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            files => files?,
        };
        for file in files {
            let file = file?;
            let id = file.file_name();
            let id = id.to_string_lossy();
            if unsent.iter().any(|text| text.contains(&*id)) {
                continue;
            }
            missing_is_fine(if file.file_type()?.is_dir() {
                fs::remove_dir_all(file.path())
            } else {
                fs::remove_file(file.path())
            })?;
        }
    }
    Ok(())
}
