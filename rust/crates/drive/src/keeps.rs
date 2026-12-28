//! What can be read without a connection: files whose content the device keeps, sealed in the
//! account's store. The latest ones that somebody read stay by themselves, and those that they
//! chose stay until they say otherwise.
//!
//! Only what the server has read out of a file is kept, such as its text and its cells, and
//! only if it is small. Pictures and pages of a PDF aren't: save such a file to the device.

use std::collections::BTreeSet;

use aulora_api::{
    Id,
    documents::Content,
    files::{Conflict, File, Opened},
};
use aulora_client_files::view::{Reading, Step};
use serde::{Deserialize, Serialize};

use crate::{
    Now,
    hub::{Asked, Hub},
    keeper::Slot,
};

/// So many stay by themselves.
const LATEST: usize = 20;
/// So many can be chosen.
const CHOSEN: usize = 100;
/// The most that is kept of one file, as JSON.
const LARGEST: usize = 1_000_000;
/// The kept files are looked at again for newer versions after this time. Whether they can still
/// be read is asked at each new connection.
const CHECK_MS: u64 = 10 * 60 * 1000;

pub(crate) const FILE_SLOT: &str = "drive/file";
pub(crate) const CONTENT_SLOT: &str = "drive/content";

const TOO_MANY: &str = "No more files can be kept on this device. Take one off first.";
const NO_CONTENT: &str =
    "This kind of file can’t be kept here yet. Save it to your device instead.";

pub(crate) fn stream(file: &Id) -> String {
    format!("file:{file}")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct KeptFile {
    /// When it was true, by the server's clock.
    pub at: i64,
    pub file: File,
    pub conflicts: Vec<Conflict>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct KeptContent {
    pub revision: i64,
    pub content: Content,
}

/// One in the list of all that are kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub file: Id,
    /// The version whose content is here.
    pub revision: i64,
    /// When somebody last read it here.
    pub used: i64,
    pub chosen: bool,
}

#[derive(Default)]
pub(crate) struct Keeps {
    pub all: Vec<Entry>,
    /// These are asked for, one after another.
    check: Vec<Id>,
    checking: bool,
    checked: Option<u64>,
    /// Somebody has changed these here, so what is kept of them is older.
    changed: BTreeSet<Id>,
    /// A new version of a chosen file that is on its way.
    reading: Option<Reading>,
}

/// Whether a file has content that can be kept at all.
fn has_content(file: &File) -> bool {
    use aulora_api::files::Format::{Docx, Pptx, Text, Xlsx};
    matches!(file.format, Docx | Xlsx | Pptx | Text)
}

impl Keeps {
    pub fn get(&self, file: &Id) -> Option<&Entry> {
        self.all.iter().find(|entry| entry.file == *file)
    }

    /// Writes down what an open file is like. True if the list of all has changed.
    pub fn seen(
        &mut self,
        hub: &mut Hub,
        file: &File,
        conflicts: &[Conflict],
        content: Option<&Content>,
        now: Now,
    ) -> bool {
        if file.deleted_at.is_some() || !has_content(file) {
            return false;
        }
        let Some(content) = content else {
            // What is here stays readable, and only what is said about it is newer.
            if self.get(&file.id).is_some() {
                self.describe(hub, file, conflicts, now);
            }
            return false;
        };
        let text = serde_json::to_string(content).unwrap_or_default();
        if text.is_empty() || text.len() > LARGEST {
            return self.forget(hub, &file.id);
        }
        self.describe(hub, file, conflicts, now);
        let kept = KeptContent {
            revision: file.revision,
            content: content.clone(),
        };
        hub.keep(Slot::new(stream(&file.id), CONTENT_SLOT), &kept);
        let chosen = self.get(&file.id).is_some_and(|entry| entry.chosen);
        self.all.retain(|entry| entry.file != file.id);
        self.all.push(Entry {
            file: file.id.clone(),
            revision: file.revision,
            used: now.server,
            chosen,
        });
        self.trim(hub);
        true
    }

    fn describe(&self, hub: &mut Hub, file: &File, conflicts: &[Conflict], now: Now) {
        let kept = KeptFile {
            at: now.server,
            file: file.clone(),
            conflicts: conflicts.to_vec(),
        };
        hub.keep(Slot::new(stream(&file.id), FILE_SLOT), &kept);
    }

    fn trim(&mut self, hub: &mut Hub) {
        while self.all.iter().filter(|entry| !entry.chosen).count() > LATEST {
            // The last one that was read is at the end.
            let Some(at) = self.all.iter().position(|entry| !entry.chosen) else {
                return;
            };
            let old = self.all.remove(at);
            erase(hub, &old.file);
        }
    }

    /// True if it was there.
    pub fn forget(&mut self, hub: &mut Hub, file: &Id) -> bool {
        let count = self.all.len();
        self.all.retain(|entry| entry.file != *file);
        let was_there = self.all.len() != count;
        if was_there {
            erase(hub, file);
        }
        was_there
    }

    /// Somebody wants to have a file here, or doesn't any more. If its content isn't here yet,
    /// it is fetched.
    pub fn choose(&mut self, hub: &mut Hub, file: &File, keep: bool) -> Result<(), String> {
        if !keep {
            if let Some(entry) = self.all.iter_mut().find(|entry| entry.file == file.id) {
                entry.chosen = false;
            }
            self.trim(hub);
            return Ok(());
        }
        if !has_content(file) {
            return Err(NO_CONTENT.into());
        }
        if self.all.iter().filter(|entry| entry.chosen).count() >= CHOSEN {
            return Err(TOO_MANY.into());
        }
        match self.all.iter_mut().find(|entry| entry.file == file.id) {
            Some(entry) => entry.chosen = true,
            None => self.all.push(Entry {
                file: file.id.clone(),
                // Not one that exists, so it is fetched.
                revision: 0,
                used: 0,
                chosen: true,
            }),
        }
        self.check.push(file.id.clone());
        self.next(hub);
        Ok(())
    }

    /// Somebody has typed into this file and closed it. What is kept has to follow.
    pub fn refresh(&mut self, hub: &mut Hub, file: &Id) {
        if self.get(file).is_some() {
            self.changed.insert(file.clone());
            self.check.push(file.clone());
            self.next(hub);
        }
    }

    pub fn online(&mut self, hub: &mut Hub, now: Now) {
        (self.checking, self.reading) = (false, None);
        // The connection can end again in a moment, so one question names all of them.
        let all: Vec<Id> = self.all.iter().map(|entry| entry.file.clone()).collect();
        if !all.is_empty() {
            let question = aulora_api::files::Readable { files: all.clone() };
            hub.ask(question, Asked::Readable(all));
        }
        let old = self.checked.is_none_or(|at| at + CHECK_MS <= now.ticks);
        if old {
            self.checked = Some(now.ticks);
            self.check = self.all.iter().map(|entry| entry.file.clone()).collect();
        }
        self.next(hub);
    }

    /// One at a time, so that this never stands in the way of what somebody does.
    fn next(&mut self, hub: &mut Hub) {
        if self.checking || !hub.is_online() {
            return;
        }
        if let Some(file) = self.check.pop() {
            self.checking = true;
            let question = aulora_api::files::Open { file: file.clone() };
            hub.ask(question, Asked::Check(file));
        }
    }

    /// How a kept file stands. `None` if it is gone, and then nothing of it stays here.
    pub fn checked(&mut self, hub: &mut Hub, id: &Id, found: Option<&Opened>, now: Now) {
        self.checking = false;
        if let Some(opened) = found {
            let entry = self.get(id).cloned();
            let changed = self.changed.remove(id);
            let newer =
                entry.filter(|it| (it.chosen || changed) && it.revision != opened.file.revision);
            if newer.is_some() && opened.url.is_some() {
                self.describe(hub, &opened.file, &[], now);
                let reading = Reading::new(id.clone(), opened.file.revision);
                if let Some(question) = reading.next() {
                    self.checking = true;
                    hub.send(question, Asked::KeepView(id.clone()));
                }
                self.reading = Some(reading);
                return;
            }
        }
        self.next(hub);
    }

    /// A failure that passes. The next connection tries again.
    pub fn failed(&mut self, hub: &mut Hub) {
        (self.checking, self.reading) = (false, None);
        self.next(hub);
    }

    /// The next part of a chosen file. True if it is here as a whole now.
    pub fn viewed(
        &mut self,
        hub: &mut Hub,
        file: &Id,
        answer: aulora_api::files::Viewed,
        now: Now,
    ) -> bool {
        self.checking = false;
        let Some(reading) = &mut self.reading else {
            return false;
        };
        let step = reading.take(answer);
        if step == Ok(Step::More)
            && let Some(question) = reading.next()
        {
            self.checking = true;
            hub.send(question, Asked::KeepView(file.clone()));
            return false;
        }
        let mut whole = false;
        if let (Ok(Step::Done), Some(reading)) = (step, self.reading.take())
            && let Some(content) = reading.content()
            && let Some(entry) = self.all.iter_mut().find(|entry| entry.file == *file)
        {
            let kept = KeptContent {
                revision: reading.revision(),
                content: content.clone(),
            };
            let small = serde_json::to_string(&kept).is_ok_and(|text| text.len() <= LARGEST);
            if small {
                (entry.revision, entry.used) = (kept.revision, now.server);
                hub.keep(Slot::new(stream(file), CONTENT_SLOT), &kept);
                whole = true;
            } else {
                hub.tell("This file is too large to be kept on this device.");
                self.forget(hub, file);
            }
        }
        self.reading = None;
        self.next(hub);
        whole
    }
}

fn erase(hub: &mut Hub, file: &Id) {
    for name in [FILE_SLOT, CONTENT_SLOT] {
        hub.forget(Slot::new(stream(file), name));
    }
}
