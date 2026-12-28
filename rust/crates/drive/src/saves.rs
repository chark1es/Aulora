//! New content that has to arrive exactly once: a file that is made, a new version, an old one
//! that is brought back, a decision between two, and copies. Each is written down
//! before it leaves, and goes on after a restart.

use aulora_api::{
    Failure, Id,
    files::{Refreshed, Saved},
};
use aulora_client_files::save::{Outcome, Saving, Work};
use serde::{Deserialize, Serialize};

use crate::{
    Now, Order, Say, Want,
    hub::{Asked, Hub, parsed},
};

const GONE: &str = "This file is gone, or you can’t use it any more.";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Save {
    pub number: u64,
    saving: Saving,
    /// The file that the content is in afterwards.
    pub file: Id,
    #[serde(skip)]
    due: Option<u64>,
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
        Work::RefreshCopy(it) => &it.file,
    }
}

#[derive(Default)]
pub(crate) struct Saves {
    pub all: Vec<Save>,
}

impl Saves {
    pub fn start(&mut self, hub: &mut Hub, work: Work) -> u64 {
        let number = hub.number();
        self.start_as(number, work);
        number
    }

    /// Under a number that somebody has already.
    pub fn start_as(&mut self, number: u64, work: Work) {
        self.all.push(Save {
            number,
            file: file(&work).clone(),
            saving: Saving::new(work),
            due: None,
        });
    }

    /// Something is on its way for this file.
    pub fn is_busy(&self, file: &Id) -> bool {
        self.all.iter().any(|save| save.file == *file)
    }

    /// What leaves now. Write everything down first, and then do these.
    pub fn leave(&mut self, hub: &mut Hub, now: Now) -> Vec<Want> {
        let Some(epoch) = hub.epoch else {
            return vec![];
        };
        let mut wants = vec![];
        for save in &mut self.all {
            if let Some(at) = save.due.filter(|at| *at > now.ticks) {
                hub.wake(at);
                continue;
            }
            if let Some(work) = save.saving.next(epoch, now.ticks) {
                let order = Box::new(Order::from(work));
                let ask = hub.expect(Asked::Save(save.number));
                wants.push(Want::Send { ask, order });
            }
        }
        wants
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
            Ok(Refreshed::Unchanged { .. }) => return Some(Came::Unchanged(self.all.remove(at))),
            Ok(Refreshed::Saved { saved }) => Ok(saved),
            Err(_) => parsed::<Saved>(answer),
        };
        let save = &mut self.all[at];
        let outcome = match &saved {
            Ok(saved) => save.saving.answered(Ok(saved.clone()), now.ticks),
            Err(why) => save.saving.answered(Err(Some(why)), now.ticks),
        };
        let why = match outcome {
            Outcome::Saved { saved } => return Some(Came::Saved(self.all.remove(at), saved)),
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
        Some(Came::Refused(self.all.remove(at), why))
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
