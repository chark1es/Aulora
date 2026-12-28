//! The two files, read with care: a damaged entry costs only itself, and a file that can't be
//! read says so.
use std::{
    fs,
    io::{self, Read as _},
    path::Path,
};

use aulora_api::Id;
use aulora_api_client::{BadAddress, Origin};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// Longer than any list of workspaces.
pub(crate) const MOST_WORKSPACES: u64 = 1024 * 1024;
/// 1.x kept its unsent messages where a web page may keep 5 to 10 MB.
pub(crate) const MOST_WORK: u64 = 32 * 1024 * 1024;

/// A workspace that somebody had in 1.x.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub address: String,
    pub name: String,
}

/// A workspace of 1.x at an address that no server of 2.0 can have. The person has to know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Elsewhere {
    /// As 1.x had it.
    pub address: String,
    pub name: String,
}

impl Elsewhere {
    /// For the person.
    pub fn words(&self) -> String {
        let Self { address, name } = self;
        let why = if Origin::parse(address).is_err() {
            "This app connects only to addresses that start with https://"
        } else {
            "The new servers have no address with a path"
        };
        format!("{name} was at {address}. {why}. Ask its operator for the new one.")
    }
}

/// All that 1.x had.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Workspaces {
    /// Each address is one that this app would take from somebody's hands too. The one that was
    /// open last comes first.
    pub open: Vec<Workspace>,
    pub elsewhere: Vec<Elsewhere>,
}

/// What became of a message in 1.x.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Nobody pressed Send.
    Draft,
    /// It left, and no answer came. The server can have it.
    Uncertain,
    /// The server refused it.
    Refused,
}

impl State {
    /// For the person.
    pub fn words(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Uncertain => "Not confirmed. It may have arrived, so look there first",
            Self::Refused => "Not accepted by the server",
        }
    }
}

/// Something that somebody wrote in 1.x and that isn't known to have arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Work {
    /// The same for the same text of the same message, and another once 1.x has changed it.
    pub key: String,
    /// The address that 1.x talked to. It can be another one than that of the workspace.
    pub server: Option<String>,
    /// Whose it is. The person has the same ID in 2.0. Nothing if 1.x didn't know either.
    pub user: Option<Id>,
    pub state: State,
    pub text: String,
    /// Nothing for the draft of a reply, which only names its thread.
    pub channel: Option<Id>,
    /// The first message of the thread.
    pub thread: Option<Id>,
    /// Unix milliseconds.
    pub at: Option<i64>,
    /// Why the server refused it.
    pub reason: Option<String>,
    /// The names of its files. 1.x kept no copy of them.
    pub files: Vec<String>,
}

impl Work {
    /// What goes into the clipboard.
    pub fn for_copying(&self) -> String {
        if self.files.is_empty() {
            return self.text.clone();
        }
        let files = format!("Files: {}", self.files.join(", "));
        if self.text.trim().is_empty() {
            files
        } else {
            format!("{}\n\n{files}", self.text)
        }
    }

    /// The name of the server that 1.x talked to, without what is before it.
    pub fn host(&self) -> Option<&str> {
        let server = self.server.as_deref()?;
        Some(server.split_once("://").map_or(server, |(_, host)| host))
    }
}

/// A file that was found.
#[derive(Debug, PartialEq, Eq)]
pub enum Found<T> {
    Nothing,
    Here(T),
    /// There is one, and this version can't read it.
    Unreadable,
}

pub(crate) fn bytes(path: &Path, most: u64) -> Found<Vec<u8>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Found::Nothing,
        // Such as without the right to look into the folder.
        Err(_) => return Found::Unreadable,
    };
    let mut bytes = vec![];
    match file.take(most + 1).read_to_end(&mut bytes) {
        Ok(read) if read as u64 <= most => Found::Here(bytes),
        _ => Found::Unreadable,
    }
}

/// 1.x writes `<name>.new` in full and then moves it. An iPhone removes the old one first, so
/// for a moment only the new one is there.
pub(crate) fn file<T>(
    folder: &Path,
    name: &str,
    most: u64,
    read: impl Fn(&Value) -> Option<T>,
) -> Found<T> {
    let mut unreadable = false;
    for name in [name.to_owned(), format!("{name}.new")] {
        match bytes(&folder.join(name), most) {
            Found::Here(bytes) => {
                let value = serde_json::from_slice(&bytes).ok();
                match value.as_ref().and_then(&read) {
                    Some(found) => return Found::Here(found),
                    None => unreadable = true,
                }
            }
            Found::Unreadable => unreadable = true,
            Found::Nothing => {}
        }
    }
    if unreadable {
        Found::Unreadable
    } else {
        Found::Nothing
    }
}

pub(crate) fn is(value: &Value, format: &str) -> bool {
    value["format"] == format && value["version"] == 1
}

/// 1.x wrote no slash at the end, and no query.
pub(crate) fn has_path(address: &str) -> bool {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    rest.split_once('/')
        .is_some_and(|(_, path)| !path.is_empty())
}

pub fn workspaces(folder: &Path) -> Found<Workspaces> {
    file(folder, "profiles.json", MOST_WORKSPACES, |value| {
        let profiles = value["profiles"]
            .as_array()
            .filter(|_| is(value, "aulora-profile-handoff"))?;
        let mut all = Workspaces::default();
        for one in profiles {
            let Some(typed) = one["address"].as_str() else {
                continue;
            };
            let name = one["name"].as_str().unwrap_or_default();
            let name: String = name.trim().chars().take(100).collect();
            let address = match Origin::parse(typed) {
                Ok(address) if !has_path(typed) => address.as_str().to_owned(),
                // Without its path it can be the address of another one.
                Ok(_) | Err(BadAddress::NotEncrypted) => {
                    let address = typed.to_owned();
                    let name = if name.is_empty() {
                        "A workspace".to_owned()
                    } else {
                        name
                    };
                    if all.elsewhere.iter().all(|known| known.address != address) {
                        all.elsewhere.push(Elsewhere { address, name });
                    }
                    continue;
                }
                Err(_) => continue,
            };
            if all.open.iter().any(|known| known.address == address) {
                continue;
            }
            let name = if name.is_empty() {
                address.clone()
            } else {
                name
            };
            let was_open = value["activeAddress"].as_str() == Some(typed);
            let at = if was_open { 0 } else { all.open.len() };
            all.open.insert(at, Workspace { address, name });
        }
        Some(all)
    })
}

/// Everything unsent, in the order of 1.x.
pub fn work(folder: &Path) -> Found<Vec<Work>> {
    file(folder, "recovery.json", MOST_WORK, |value| {
        let accounts = value["accounts"]
            .as_array()
            .filter(|_| is(value, "aulora-recovery-snapshot"))?;
        let all = accounts.iter().flat_map(|account| {
            let items = account["items"].as_array().into_iter().flatten();
            items.filter_map(|item| item_of(account, item))
        });
        Some(all.collect())
    })
}

fn item_of(account: &Value, item: &Value) -> Option<Work> {
    let text = |value: &Value| {
        let text = value.as_str().filter(|text| !text.is_empty());
        text.map(str::to_owned)
    };
    let id = |value: &Value| value.as_str().and_then(Id::new);
    let state = match item["state"].as_str()? {
        "draft" => State::Draft,
        "rejected" => State::Refused,
        // Whatever it is, it isn't known to have arrived.
        _ => State::Uncertain,
    };
    let files = item["attachments"].as_array().into_iter().flatten();
    let files: Vec<String> = files.filter_map(|file| text(&file["name"])).collect();
    let body = item["text"].as_str().unwrap_or_default().to_owned();
    if body.trim().is_empty() && files.is_empty() {
        return None;
    }
    let mut key = Sha256::new();
    for part in [&account["userId"], &account["server"], &item["id"]] {
        let part = part.as_str().unwrap_or_default();
        key.update((part.len() as u64).to_le_bytes());
        key.update(part);
    }
    key.update(&body);
    let key = key.finalize();
    Some(Work {
        key: key[..16].iter().map(|byte| format!("{byte:02x}")).collect(),
        server: text(&account["server"]),
        user: id(&account["userId"]),
        state,
        text: body,
        channel: id(&item["channelId"]),
        thread: id(&item["threadRootId"]),
        at: item["createdAt"].as_i64(),
        reason: text(&item["failureReason"]),
        files,
    })
}
