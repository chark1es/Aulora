//! New content that has to arrive exactly once: a file that is made, a new version, an old one
//! that is brought back, a decision between two, and copies. Each is written down
//! before it leaves, and goes on after a restart. One that makes a file of an upload is a part of
//! that upload's record, so the two are never apart.

use std::collections::BTreeSet;

use aulora_api::{
    Failure, Id,
    files::{Refreshed, Saved},
};
use aulora_client_files::save::{Outcome, Saving, Work};
use serde::{Deserialize, Serialize};

use crate::{
    Now, Say,
    hub::{Asked, Hub, parsed},
    keeper::{Slot, WORK},
};

const GONE: &str = "This file is gone, or you can’t use it any more.";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Save {
    pub number: u64,
    saving: Saving,
    /// The file that the content is in afterwards.
    pub file: Id,
    /// The upload that it makes a file of.
    #[serde(default)]
    pub upload: Option<u64>,
    #[serde(skip)]
    due: Option<u64>,
    /// The version of its record that has what leaves. Nothing if that isn't written yet.
    #[serde(skip)]
    needs: Option<u64>,
}

/// Where everything about one operation is written down.
pub(crate) fn work(number: u64) -> Slot {
    Slot::new(WORK, number.to_string())
}

/// What came of one.
pub(crate) enum Came {
    /// It isn't over yet.
    Later,
    Saved(Save, Saved),
    /// Nothing new was there.
    Unchanged(Save),
    Refused(Save, String),
}

/// The file that this is about.
fn file(work: &Work) -> &Id {
    match work {
        Work::Create(it) => &it.file,
        Work::New(it) => &it.file,
        Work::Save(it) => &it.file,
        Work::Restore(it) => &it.file,
        Work::Resolve(it) => &it.file,
        Work::Import(it) => &it.file,
        Work::CopyGoogle(it) => &it.file,
        Work::CopyClean(it) => &it.copy,
        Work::CopyDrawn(it) => &it.copy,
        Work::RefreshCopy(it) => &it.file,
    }
}

#[derive(Default)]
pub(crate) struct Saves {
    pub all: Vec<Save>,
    /// Their records aren't what they are now.
    pub dirty: BTreeSet<u64>,
}

impl Saves {
    pub fn start(&mut self, hub: &mut Hub, work: Work) -> u64 {
        let number = hub.number();
        self.start_as(number, None, work);
        number
    }

    /// Under a number that somebody has already, or for an upload.
    pub fn start_as(&mut self, number: u64, upload: Option<u64>, work: Work) {
        self.all.push(Save {
            number,
            file: file(&work).clone(),
            saving: Saving::new(work),
            upload,
            due: None,
            needs: None,
        });
        self.dirty.insert(number);
    }

    /// From before a restart. `is_there` says that its record is as it is now.
    pub fn restore(&mut self, mut save: Save, is_there: bool) {
        save.needs = is_there.then_some(0);
        if !is_there {
            self.dirty.insert(save.number);
        }
        self.all.push(save);
    }

    pub fn get(&self, number: u64) -> Option<&Save> {
        self.all.iter().find(|save| save.number == number)
    }

    /// This version of the record has the save as it is now.
    pub fn written(&mut self, number: u64, version: u64) {
        let save = self.all.iter_mut().find(|save| save.number == number);
        if let Some(save) = save {
            save.needs = Some(version);
        }
    }

    fn remove(&mut self, at: usize) -> Save {
        let save = self.all.remove(at);
        self.dirty.insert(save.number);
        save
    }

    /// Something is on its way for this file.
    pub fn is_busy(&self, file: &Id) -> bool {
        self.all.iter().any(|save| save.file == *file)
    }

    /// Fixes what leaves next. Write all that is dirty down, and then call
    /// [`leave`](Self::leave).
    pub fn begin(&mut self, hub: &Hub, now: Now) {
        let Some(epoch) = hub.epoch else { return };
        for save in &mut self.all {
            if save.due.is_none_or(|at| at <= now.ticks) && save.saving.begin(epoch, now.ticks) {
                save.needs = None;
                self.dirty.insert(save.number);
            }
        }
    }

    /// Sends those whose record is on the disk.
    pub fn leave(&mut self, hub: &mut Hub, now: Now) {
        if !hub.is_online() {
            return;
        }
        for save in &mut self.all {
            if let Some(at) = save.due.filter(|at| *at > now.ticks) {
                hub.wake(at);
                continue;
            }
            let slot = work(save.upload.unwrap_or(save.number));
            let down = save.needs.is_some_and(|needs| hub.is_down(&slot, needs));
            if !down {
                continue;
            }
            if let Some(leaves) = save.saving.leave(now.ticks) {
                hub.send(leaves, Asked::Save(save.number));
            }
        }
    }

    pub fn answered(
        &mut self,
        hub: &mut Hub,
        number: u64,
        answer: Result<String, Failure>,
        now: Now,
    ) -> Option<Came> {
        let at = self.all.iter().position(|save| save.number == number)?;
        // Only a refresh can find nothing new.
        let saved = match parsed::<Refreshed>(answer.clone()) {
            Ok(Refreshed::Unchanged { .. }) => return Some(Came::Unchanged(self.remove(at))),
            Ok(Refreshed::Saved { saved }) => Ok(saved),
            Err(_) => parsed::<Saved>(answer),
        };
        let save = &mut self.all[at];
        let outcome = match &saved {
            Ok(saved) => save.saving.answered(Ok(saved.clone()), now.ticks),
            Err(why) => save.saving.answered(Err(Some(why)), now.ticks),
        };
        let why = match outcome {
            Outcome::Saved { saved } => return Some(Came::Saved(self.remove(at), saved)),
            Outcome::Later(due) => {
                save.due = Some(due);
                hub.wake(due);
                return Some(Came::Later);
            }
            // The account sees to that. It goes on with the next connection.
            Outcome::SignIn => return Some(Came::Later),
            Outcome::Moved(why) | Outcome::Refused(why) => why,
            Outcome::Gone => GONE.into(),
        };
        Some(Came::Refused(self.remove(at), why))
    }

    /// Whoever asked for it is told, unless it was an upload.
    pub fn refused(hub: &mut Hub, act: u64, why: String) {
        hub.say(Say::Acted {
            act,
            result: Err(why),
        });
    }

    pub fn online(&mut self) {
        for save in &mut self.all {
            save.saving.go_on();
            save.due = None;
        }
    }
}
