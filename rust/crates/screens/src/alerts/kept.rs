//! What a phone keeps of its notices between two starts, in a plain file. An iPhone's process for
//! pushes reads it too. So what someone chose counts only once it is written, and whatever can't
//! be read shows the least.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

use aulora_client_notices::{Content, Settings};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::ahead::Given;
use crate::{reach::Known, unified};

/// For all accounts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Memory {
    pub settings: Settings,
    /// Someone doesn't want to be asked about notices in the list of channels.
    pub later: bool,
    pub known: Known,
    /// Who wakes this phone if it isn't the system.
    pub unified: unified::Kept,
    /// The sounds of 1.x were looked at. That happens once.
    pub has_sounds_of_1x: bool,
    /// The reminders that the system has, by the IDs of their notices.
    pub reminders: BTreeMap<String, Given>,
}

impl Memory {
    /// Also says whether what someone chose is lost. Then the notices show only that there is
    /// something, because nobody knows any more what others may see.
    pub fn read(text: Option<&str>) -> (Self, bool) {
        let Some(text) = text else {
            // Nobody has chosen anything yet.
            return (Self::default(), false);
        };
        if let Ok(memory) = serde_json::from_str(text) {
            return (memory, false);
        }
        let all: Value = serde_json::from_str(text).unwrap_or_default();
        let settings = one(&all, "settings");
        let is_lost = settings.is_none();
        let least = Settings {
            content: Content::Nothing,
            ..Settings::default()
        };
        let memory = Self {
            settings: settings.unwrap_or(least),
            later: one(&all, "later").unwrap_or_default(),
            known: one(&all, "known").unwrap_or_default(),
            unified: one(&all, "unified").unwrap_or_default(),
            has_sounds_of_1x: one(&all, "hasSoundsOf1x").unwrap_or_default(),
            reminders: one(&all, "reminders").unwrap_or_default(),
        };
        (memory, is_lost)
    }
}

fn one<T: DeserializeOwned>(all: &Value, name: &str) -> Option<T> {
    T::deserialize(all.get(name)?).ok()
}

/// The file for [`Alert::Keep`](super::Alert::Keep).
pub struct KeptFile(PathBuf);

impl KeptFile {
    pub fn new(file: PathBuf) -> Self {
        Self(file)
    }

    /// For [`Client::use_notices`](crate::Client::use_notices). Nothing if there is no file yet.
    /// One that can't be read is empty, and that isn't the same.
    pub fn read(&self) -> Option<String> {
        match fs::read_to_string(&self.0) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(_) => Some(String::new()),
        }
    }

    /// In one step, so that nobody finds half of it. Tell
    /// [`Client::kept_notices`](crate::Client::kept_notices) what this returns.
    #[must_use]
    pub fn write(&self, text: &str) -> bool {
        self.put(text, |from, to| fs::rename(from, to))
    }

    pub(crate) fn put(
        &self,
        text: &str,
        rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> bool {
        let part = self.0.with_extension("part");
        let write = || {
            let mut file = File::create(&part)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            rename(&part, &self.0)
        };
        if write().is_ok() {
            return true;
        }
        let _ = fs::remove_file(&part);
        let settings = |text: Option<&str>| {
            let (memory, is_lost) = Memory::read(text);
            (!is_lost).then_some(memory.settings)
        };
        if settings(self.read().as_deref()) != settings(Some(text)) {
            // What is still there may show more than someone wants now. A full disk has room for
            // an empty file, and that one shows the least.
            let mut options = OpenOptions::new();
            let _ = options
                .write(true)
                .create(true)
                .truncate(true)
                .open(&self.0);
        }
        false
    }
}
