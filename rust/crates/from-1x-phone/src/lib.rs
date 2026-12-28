//! What the 1.x app kept for itself on a phone. 1.9.2 copies the part that 2.0 needs into two
//! files, and older ones don't. This makes the same files from the store, in a folder of our own,
//! so that everything after that is the same for everybody. `docs/rust-redesign/client-handoff.md` describes them.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use aulora_from_1x::{Past, Places};

mod android;
mod convert;
mod iphone;

const PROFILES: &str = "aulora.profiles.v1";
const ACTIVE: &str = "aulora.activeProfile.v1";
const OUTBOX: &str = "aulora/outbox/";
const DRAFT: &str = "aulora/draft/";
/// Cookies, tokens, and a sign-in that was on its way.
const SIGN_INS: &str = "aulora.auth.";
/// Where the two files are, below a folder.
const FOLDER: &str = "migration/v1";
/// Ours, and empty. The store was read, and is never read again.
const READ: &str = "1x-is-read";
/// The same for the sign-ins in it, which are gone.
const OVER: &str = "1x-is-over";

/// Whether 2.0 wants what is under this key.
fn is_wanted(key: &str) -> bool {
    key == PROFILES || key == ACTIVE || key.starts_with(OUTBOX) || key.starts_with(DRAFT)
}

fn is_sign_in(key: &str) -> bool {
    key.starts_with(SIGN_INS)
}

/// Keys with their values, in the order of the keys. It can hold messages, so never print it.
type Entries = Vec<(String, String)>;

/// Where 1.x keeps everything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Store {
    /// A database of SQLite.
    Android(PathBuf),
    /// A folder.
    Iphone(PathBuf),
}

/// What came of [`hand_over`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    /// 1.x was never here, or left nothing.
    Nothing,
    /// The files are in our folder.
    HandedOver,
    /// 1.x was here, and nobody will ever read what it kept.
    Damaged,
}

enum Problem {
    NotNow(io::Error),
    Damaged,
}

impl From<io::Error> for Problem {
    fn from(error: io::Error) -> Self {
        Self::NotNow(error)
    }
}

impl Store {
    /// `databases` is the app's folder for those.
    pub fn of_android(databases: &Path) -> Self {
        Self::Android(databases.join("RKStorage"))
    }

    /// `support` is the app's own folder in Application Support, which is named by its ID.
    pub fn of_iphone(support: &Path) -> Self {
        Self::Iphone(support.join("RCTAsyncLocalStorage_V1"))
    }

    fn path(&self) -> &Path {
        match self {
            Self::Android(path) | Self::Iphone(path) => path,
        }
    }

    /// A folder that is only there if 1.x was. It is what `Places::web` asks for.
    pub fn trace(&self) -> Option<PathBuf> {
        let path = self.path();
        match self {
            Self::Android(_) if path.is_file() => path.parent().map(Path::to_owned),
            Self::Iphone(_) if path.is_dir() => Some(path.to_owned()),
            _ => None,
        }
    }

    /// Nothing if 1.x was never here.
    fn read(&self) -> Result<Option<Entries>, Problem> {
        match self {
            Self::Android(path) => android::read(path),
            Self::Iphone(path) => iphone::read(path),
        }
    }
}

/// What 1.x left on this phone. `theirs` is the folder in which 1.9.2 has `migration/v1`, and
/// `ours` one of our own, which nothing else uses. It reads the disk, so call it away from the
/// main thread.
///
/// # Errors
///
/// If something can't be read now, such as before somebody has unlocked the phone once. Ask
/// again at the next start.
pub fn find(store: &Store, theirs: &Path, ours: &Path) -> io::Result<Past> {
    let read = ours.join(READ);
    let is_read = read.try_exists()?;
    if !is_read {
        hand_over(store, theirs, ours)?;
    }
    let places = Places {
        data: Some(ours.to_owned()),
        web: store.trace(),
    };
    let past = Past::open(ours, &places)?;
    if !is_read {
        fs::write(read, "")?;
    }
    Ok(past)
}

/// The person has seen or copied everything of 1.x, so its sign-ins go. With `messages`,
/// nothing of it waits for them any more, and our copy of the messages goes too. It does no
/// harm to call it again. Call it away from the main thread too, and after [`find`].
///
/// # Errors
///
/// If something of it can still be there. Ask again at the next start.
pub fn leave(store: &Store, ours: &Path, messages: bool) -> io::Result<()> {
    if messages {
        tidy_up(ours)?;
    }
    let over = ours.join(OVER);
    if over.try_exists()? {
        return Ok(());
    }
    // Nobody can take one thing out of a damaged store, today or later.
    let _ = forget_sign_ins(store)?;
    fs::write(over, "")
}

/// Puts the two files of 1.9.2 into `migration/v1` below `ours`, from the store. What the store
/// doesn't have comes from `theirs`, where 1.9.2 wrote them itself. Nothing of 1.x is changed.
///
/// # Errors
///
/// If something can't be read now, or the files can't be written. Ask again at the next start,
/// and don't look at the files before that.
fn hand_over(store: &Store, theirs: &Path, ours: &Path) -> io::Result<Found> {
    let (entries, is_damaged) = match store.read() {
        Ok(entries) => (entries.unwrap_or_default(), false),
        Err(Problem::Damaged) => (vec![], true),
        Err(Problem::NotNow(error)) => return Err(error),
    };
    let (from, to) = (theirs.join(FOLDER), ours.join(FOLDER));
    fs::create_dir_all(&to)?;
    let mut found = false;
    for (name, text) in [
        ("profiles.json", convert::profiles(&entries)),
        ("recovery.json", convert::recovery(&entries)),
    ] {
        found |= match text {
            Some(text) => replace(&to, name, &text).map(|()| true)?,
            None => copy(&from, &to, name)?,
        };
    }
    let file = to.join("recovery.json");
    if is_damaged && !file.try_exists()? {
        // It says at every start that there were messages which nobody can read.
        fs::write(file, "{}")?;
    }
    Ok(match (found, is_damaged) {
        (true, _) => Found::HandedOver,
        (false, true) => Found::Damaged,
        (false, false) => Found::Nothing,
    })
}

/// Removes the files that [`hand_over`] made. They have messages in them, so do it once nobody
/// waits for one.
///
/// # Errors
///
/// If they can still be there.
fn tidy_up(ours: &Path) -> io::Result<()> {
    match fs::remove_dir_all(ours.join("migration")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// The file as it is, and the one that 1.9.2 may have been writing. Whoever reads them decides
/// which one is whole. True if there was any.
fn copy(from: &Path, to: &Path, name: &str) -> io::Result<bool> {
    let mut found = false;
    for name in [name.to_owned(), format!("{name}.new")] {
        match fs::copy(from.join(&name), to.join(&name)) {
            Ok(_) => found = true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(found)
}

/// Removes the sign-ins of 1.x from this phone. It does no harm to do that again. False if the
/// store is damaged: then nobody can take one thing out of it, and it stays as it is, because it
/// can have messages that nobody has seen.
///
/// # Errors
///
/// If they can still be there. Ask again at the next start.
fn forget_sign_ins(store: &Store) -> io::Result<bool> {
    let done = match store {
        Store::Android(path) => android::forget(path),
        Store::Iphone(path) => iphone::forget(path),
    };
    match done {
        Ok(()) => Ok(true),
        Err(Problem::NotNow(error)) => Err(error),
        Err(Problem::Damaged) => Ok(false),
    }
}

/// In one step, so that nobody ever finds half of it.
fn replace(folder: &Path, name: &str, text: &str) -> io::Result<()> {
    let beside = folder.join(format!("{name}.new"));
    fs::write(&beside, text)?;
    fs::rename(&beside, folder.join(name))
}

#[cfg(test)]
mod tests;
