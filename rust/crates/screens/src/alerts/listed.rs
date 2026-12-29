//! The reminders that a phone may show, in a plain file of their own. It is written before the
//! system gets one of them, and before it loses one. So whatever shows a reminder asks this list
//! first, also after a restart, and nothing is shown that it doesn't have. A list that is missing or
//! can't be read has nothing.
//!
//! It doesn't say what an event is called.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use aulora_client_notices::{Content, Cue, Notice};
use serde::{Deserialize, Serialize};

/// One of them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Given {
    /// Whose it is, by a name that lasts.
    pub owner: String,
    /// By this phone's clock, as everywhere here.
    pub at: i64,
    /// How much it may show and whether it is heard, as somebody had chosen it then.
    pub shows: Content,
    pub cue: Option<Cue>,
    /// See [`mark`].
    pub mark: u32,
}

/// By the IDs of their notices.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Reminders(pub(super) BTreeMap<String, Given>);

impl Reminders {
    /// Whether this one may be shown: the ID and the moment that [`Alert::Later`](super::Alert)
    /// had, and what [`mark`] said about it.
    pub fn allows(&self, id: &str, at: i64, mark: u32) -> bool {
        let own = self.0.get(id);
        own.is_some_and(|own| (own.at, own.mark) == (at, mark))
    }

    pub fn has(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }
}

/// Differs between two reminders that say something else. It is short and the same in every
/// version. Whoever has it can only try whether a guess fits.
pub fn mark(notice: &Notice) -> u32 {
    let says = (&notice.place, &notice.title, &notice.body, &notice.cue);
    let says = serde_json::to_vec(&says).unwrap_or_default();
    // FNV-1a.
    says.iter().fold(0x811c_9dc5, |mark, byte| {
        (mark ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

/// The file for [`Alert::List`](super::Alert::List).
pub struct ReminderFile(PathBuf);

impl ReminderFile {
    /// `folder` is where [`KeptFile`](super::KeptFile) is too.
    pub fn new(folder: &Path) -> Self {
        Self(folder.join("ahead.json"))
    }

    pub fn read(&self) -> Reminders {
        let text = fs::read_to_string(&self.0).ok();
        let read = text.and_then(|text| serde_json::from_str(&text).ok());
        read.unwrap_or_default()
    }

    /// Tell [`Client::listed`](crate::Client::listed) what this returns. If it can't be written, it
    /// goes: the one before may allow what nobody wants any more.
    #[must_use]
    pub fn write(&self, text: &str) -> bool {
        self.put(text, |from, to| fs::rename(from, to))
    }

    pub(crate) fn put(
        &self,
        text: &str,
        rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> bool {
        if swap(&self.0, text, rename) {
            return true;
        }
        if fs::remove_file(&self.0).is_err() {
            // Without the right to remove it, it can still be emptied.
            let _ = File::options().write(true).truncate(true).open(&self.0);
        }
        false
    }
}

/// Puts this in place of what a file has, in one step, so that nobody finds half of it.
pub(super) fn swap(
    file: &Path,
    text: &str,
    rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> bool {
    let part = file.with_extension("part");
    let write = || {
        let mut out = File::create(&part)?;
        io::Write::write_all(&mut out, text.as_bytes())?;
        out.sync_all()?;
        rename(&part, file)
    };
    let is_written = write().is_ok();
    if !is_written {
        let _ = fs::remove_file(&part);
    }
    is_written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(at: i64) -> Reminders {
        let own = Given {
            owner: "mira".into(),
            at,
            shows: Content::Full,
            cue: None,
            mark: 7,
        };
        Reminders(BTreeMap::from([("own:x".to_owned(), own)]))
    }

    #[test]
    fn only_what_the_file_has_may_be_shown() {
        let name = format!("aulora-ahead-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let file = ReminderFile::new(&folder);
        assert_eq!(file.read(), Reminders::default(), "nothing is there yet");

        let text = serde_json::to_string(&list(5)).unwrap();
        assert!(file.write(&text));
        let read = file.read();
        assert!(read.allows("own:x", 5, 7) && read.has("own:x"));
        for (id, at, mark) in [("own:y", 5, 7), ("own:x", 6, 7), ("own:x", 5, 8)] {
            assert!(!read.allows(id, at, mark), "{id} {at} {mark}");
        }

        // One that can't be replaced may have what nobody wants any more.
        assert!(!file.put("{}", |_, _| Err(io::Error::other("made up"))));
        assert_eq!(file.read(), Reminders::default());
        let at = folder.join("ahead.json");
        assert!(!at.exists() && !at.with_extension("part").exists());

        for broken in ["", "null", &text[..text.len() - 1], "[1]"] {
            fs::write(&at, broken).unwrap();
            assert_eq!(file.read(), Reminders::default(), "{broken}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
