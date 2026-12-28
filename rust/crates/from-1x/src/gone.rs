//! What 1.x has left of an account that somebody deleted in 2.0. Only this changes anything in
//! 1.x's folders, and never while 1.x runs.
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use aulora_api_client::Origin;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::{
    places::{ID, Store},
    read::{Found, MOST_WORK, MOST_WORKSPACES, bytes, has_path, is},
};

/// An account that was deleted. Our file says only what is needed to know it again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gone {
    user: String,
    address: String,
}

fn mark(text: &str) -> String {
    let hash = Sha256::digest(text);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Gone {
    /// The address is one that [`Origin`] has read.
    pub fn new(user: &str, address: &str) -> Self {
        Self {
            user: mark(user),
            address: mark(address),
        }
    }

    pub fn is_user(&self, user: &str) -> bool {
        self.user == mark(user)
    }

    pub fn is_address(&self, address: &str) -> bool {
        self.address == mark(address)
    }

    /// Whether 1.x wrote the address of its workspace like this. One with a path is another
    /// workspace on the same host, and one that nobody can read is never the same.
    pub fn is_workspace(&self, typed: &str) -> bool {
        !has_path(typed) && Origin::parse(typed).is_ok_and(|own| self.is_address(own.as_str()))
    }
}

/// What became of the data that 1.x has left of a deleted account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    /// Nothing is left where this app knows to look.
    Done,
    /// 1.x runs, a file can't be read, or the system refuses. The next start tries again.
    Later,
    /// 1.x has a single store for everybody who used it here, and it isn't certain that nobody
    /// else did, or that the store is the one of 1.x and all of it is known. So that one stays,
    /// and the files of 1.x have nothing of the account.
    Shared,
}

impl Removal {
    /// Say this once, after the deletion.
    pub fn words(self) -> Option<&'static str> {
        match self {
            Self::Done => None,
            Self::Later => Some(
                "The earlier Aulora app still has data of this account on this device, and this \
                 app tries to remove it again at its next start.",
            ),
            Self::Shared => Some(
                "The earlier Aulora app kept everything in one place for everybody who used it \
                 here, so its copy of this account can’t be removed alone.",
            ),
        }
    }
}

/// Removes these accounts from the files of 1.x in the folder `theirs`, and removes the `stores`
/// if nobody else can have anything there. [`Past::forget`](crate::Past::forget) calls it. A
/// phone calls it too, without stores, for the files that 1.x itself has there. 1.x must not run
/// meanwhile.
pub fn remove(gone: &[Gone], theirs: Option<&Path>, stores: &[Store]) -> Removal {
    let Some(theirs) = theirs else {
        return Removal::Done;
    };
    let work = List {
        name: "recovery.json",
        format: "aulora-recovery-snapshot",
        entries: "accounts",
        most: MOST_WORK,
    };
    let work = work.without(theirs, |one| {
        let user = one["userId"].as_str();
        user.is_some_and(|user| gone.iter().any(|gone| gone.is_user(user)))
    });
    let workspaces = List {
        name: "profiles.json",
        format: "aulora-profile-handoff",
        entries: "profiles",
        most: MOST_WORKSPACES,
    };
    let workspaces = workspaces.without(theirs, |one| {
        let address = one["address"].as_str();
        address.is_some_and(|typed| gone.iter().any(|gone| gone.is_workspace(typed)))
    });
    let (Ok(work), Ok(workspaces)) = (work, workspaces) else {
        return Removal::Later;
    };
    // Before anything else: a part that nobody knows can be all that is left.
    let unknown = stores.iter().any(|store| store.has_strangers(stores));
    let stores = stores.iter().filter(|store| store.exists());
    let stores: Vec<_> = stores.collect();
    if stores.is_empty() && !unknown {
        return Removal::Done;
    }
    if unknown || !stores.iter().all(|store| store.is_theirs()) {
        return Removal::Shared;
    }
    // 1.x lists everybody who has something unsent, and every workspace. Without a list nobody
    // knows, and then it is somebody else's too.
    if (work, workspaces) != (Some(0), Some(0)) {
        return Removal::Shared;
    }
    let mut how = Removal::Done;
    for store in stores {
        if discard(&store.path).is_err() {
            how = Removal::Later;
        }
    }
    how
}

fn is_folder(path: &Path) -> bool {
    // It says what a link is, and not what it leads to.
    fs::symlink_metadata(path).is_ok_and(|about| about.is_dir())
}

impl Store {
    /// All of it, or what an earlier time has left.
    fn exists(&self) -> bool {
        let is_there = |path: &Path| fs::symlink_metadata(path).is_ok();
        is_there(&self.path) || is_there(&aside(&self.path))
    }

    /// Whether this is what 1.x made, and nothing that somebody has put or linked there.
    fn is_theirs(&self) -> bool {
        let named = self.folder.file_name().is_some_and(|name| name == ID);
        let link = fs::symlink_metadata(&self.path).is_ok_and(|about| about.is_symlink());
        named && is_folder(&self.folder) && !link
    }

    /// Whether 1.x's folder has something that is neither one of the `stores` nor known to be
    /// beside them. Also if nobody can say.
    fn has_strangers(&self, stores: &[Self]) -> bool {
        !self.strangers(stores).is_ok_and(|all| all.is_empty())
    }

    /// What that is.
    fn strangers(&self, stores: &[Self]) -> io::Result<Vec<PathBuf>> {
        let Some(beside) = self.beside else {
            return Ok(vec![]);
        };
        let known = |name: &OsStr| {
            let own = |store: &Self| {
                let is = |path: &Path| path.file_name() == Some(name);
                store.folder == self.folder && (is(&store.path) || is(&aside(&store.path)))
            };
            beside.iter().any(|known| name == *known) || stores.iter().any(own)
        };
        let mut strangers = vec![];
        let all = match fs::read_dir(&self.folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(strangers),
            all => all?,
        };
        for one in all {
            let one = one?;
            if !known(&one.file_name()) {
                strangers.push(one.path());
            }
        }
        Ok(strangers)
    }
}

/// Everything that can belong to these stores and is there, for people who look themselves.
pub(crate) fn parts(stores: &[Store]) -> Vec<PathBuf> {
    let own = stores
        .iter()
        .flat_map(|store| [store.path.clone(), aside(&store.path)]);
    let own = own.filter(|path| fs::symlink_metadata(path).is_ok());
    let mut all: Vec<PathBuf> = own.collect();
    for stranger in stores
        .iter()
        .filter_map(|store| store.strangers(stores).ok())
    {
        all.extend(stranger);
    }
    // Several stores can be in one folder, which was then looked at more than once.
    all.sort();
    all.dedup();
    all
}

/// One of 1.x's files, with a list in it.
struct List {
    name: &'static str,
    format: &'static str,
    entries: &'static str,
    most: u64,
}

impl List {
    /// Takes entries out, and leaves everything else as it is. Returns how many are left, or
    /// nothing if there is no such file.
    fn without(
        &self,
        folder: &Path,
        is_gone: impl Fn(&Value) -> bool,
    ) -> io::Result<Option<usize>> {
        let (mut path, unfinished) = (
            folder.join(self.name),
            folder.join(format!("{}.new", self.name)),
        );
        if path.try_exists()? {
            // What a crash of 1.x left can have the same in it.
            missing_is_fine(fs::remove_file(&unfinished))?;
        } else {
            path = unfinished;
        }
        let unreadable = || io::Error::from(io::ErrorKind::InvalidData);
        let bytes = match bytes(&path, self.most) {
            Found::Here(bytes) => bytes,
            Found::Nothing => return Ok(None),
            Found::Unreadable => return Err(unreadable()),
        };
        let mut file: Value = serde_json::from_slice(&bytes)?;
        if !is(&file, self.format) {
            return Err(unreadable());
        }
        let entries = file.get_mut(self.entries).and_then(Value::as_array_mut);
        let entries = entries.ok_or_else(unreadable)?;
        let before = entries.len();
        entries.retain(|one| !is_gone(one));
        let left = entries.len();
        if left == before {
            return Ok(Some(left));
        }
        // It names one of the entries, or nothing.
        let active = file.get("activeAddress").cloned();
        if let Some(active) = active {
            let mut entries = file[self.entries].as_array().into_iter().flatten();
            let is_there = entries.any(|one| one["address"] == active);
            if !is_there {
                file["activeAddress"] = Value::Null;
            }
        }
        replace(&path, &serde_json::to_vec(&file)?)?;
        Ok(Some(left))
    }
}

/// Other people's unsent messages are in there, so a crash must not cost them any, and only
/// this person may read them.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let beside = path.with_file_name("aulora-2.part");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let write = || {
        let mut file = options.open(&beside)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&beside, path)
    };
    let written = write();
    if written.is_err() {
        let _ = fs::remove_file(&beside);
    }
    written
}

fn missing_is_fine(how: io::Result<()>) -> io::Result<()> {
    match how {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        how => how,
    }
}

fn aside(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".gone");
    path.with_file_name(name)
}

/// Moves it aside first. So 1.x finds all of it or nothing, and never a part.
fn discard(path: &Path) -> io::Result<()> {
    let aside = aside(path);
    // From an earlier time that didn't come to its end.
    delete(&aside)?;
    missing_is_fine(fs::rename(path, &aside))?;
    delete(&aside)
}

/// A link is removed, and not what it leads to.
fn delete(path: &Path) -> io::Result<()> {
    missing_is_fine(match fs::symlink_metadata(path) {
        Ok(about) if about.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    })
}
