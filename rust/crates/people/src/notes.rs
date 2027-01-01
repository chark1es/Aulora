//! What someone writes about others for themselves. Nobody else can read it.
//!
//! The words are held here and not in a view. They go to the server when someone saves them, and
//! until then an app keeps them with [`People::keep`].

use std::collections::BTreeMap;

use aulora_account::{Accounts, Do, Now, read};
use aulora_api::{
    Failure, Id,
    people::{GetNote, MAX_NOTE, WriteNote},
};
use aulora_client_chat::merge::both;
use serde::{Deserialize, Serialize};

use crate::{
    People, Say, Step,
    people::{NEWER, OFFLINE, pause},
    places::Doing,
};

const MEANWHILE: &str = "You changed this note on another device since you began. Choose which one \
    to keep, then save again.";
const LOADING: &str = "One moment, this note is still loading.";

/// A note as a view shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Noted {
    pub text: String,
    /// Nobody has saved it.
    pub changed: bool,
    /// Another device has saved this since the person began. See [`People::undo_note`] and
    /// [`People::insist_note`].
    pub meanwhile: Option<String>,
    /// What the server has isn't here yet.
    pub loading: bool,
    pub saving: bool,
    /// The server has a note that it can't open any more. A new one takes its place.
    pub damaged: bool,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Draft {
    /// What the server had when they began. Nothing if that wasn't known.
    base: Option<String>,
    text: String,
}

impl Draft {
    /// With what an earlier start left, which nobody knew of when they wrote this.
    fn join(self, left: Self) -> Self {
        // The older one: if the server has another note since then, they are told.
        let base = left.base.or(self.base);
        let text = both(base.as_deref().unwrap_or_default(), &self.text, &left.text);
        Self { base, text }
    }
}

pub(crate) struct Note {
    views: usize,
    /// What the server has. Empty if there is no note, and nothing if that isn't known.
    here: Option<String>,
    /// Which version that is. Nothing if there is no note.
    revision: Option<i64>,
    damaged: bool,
    draft: Option<Draft>,
    ticket: Option<u64>,
    dirty: bool,
    again: Option<u64>,
    pub problem: Option<String>,
}

impl Default for Note {
    fn default() -> Self {
        Self {
            views: 0,
            here: None,
            revision: None,
            damaged: false,
            draft: None,
            ticket: None,
            dirty: true,
            again: None,
            problem: None,
        }
    }
}

impl Note {
    fn meanwhile(&self) -> Option<&str> {
        let draft = self.draft.as_ref()?;
        let here = self.here.as_deref()?;
        // Without a base there was nothing to compare with, and an empty note loses nothing.
        let known = draft.base.as_deref().unwrap_or_default();
        (here != known && here != draft.text).then_some(here)
    }

    pub fn doubt(&mut self) {
        self.dirty = true;
        self.again = None;
    }

    pub fn wake(&self) -> Option<u64> {
        let waits = self.dirty && self.views > 0 && self.ticket.is_none();
        self.again.filter(|_| waits)
    }

    pub fn is_of_use(&self) -> bool {
        self.views > 0 || self.draft.is_some()
    }

    pub fn ask(&mut self, about: &Id, accounts: &mut Accounts, number: u64, now: Now) -> Vec<Do> {
        let due = self.again.is_none_or(|at| at <= now.ticks);
        if self.views == 0 || !self.dirty || !due || self.ticket.is_some() {
            return vec![];
        }
        let about = about.clone();
        let Some((ticket, dos)) = accounts.ask(number, &GetNote { about }) else {
            return vec![];
        };
        self.ticket = Some(ticket);
        self.dirty = false;
        self.again = None;
        dos
    }

    /// True if it was the answer to this one. `saving` says that its text is on its way.
    pub fn answered(
        &mut self,
        ticket: u64,
        answer: &Result<String, Failure>,
        saving: bool,
        now: Now,
    ) -> bool {
        if self.ticket.take_if(|own| *own == ticket).is_none() {
            return false;
        }
        match answer {
            Ok(text) => match read::<GetNote>(text) {
                // An answer from before the last change says nothing about it.
                Some(_) if self.dirty => {}
                Some(found) => {
                    self.damaged = found.as_ref().is_some_and(|note| note.body.is_none());
                    let revision = found.as_ref().map(|note| note.updated_at);
                    let text = found.and_then(|note| note.body);
                    self.has(text.unwrap_or_default(), revision, saving);
                    self.problem = None;
                }
                None => self.problem = Some(NEWER.to_owned()),
            },
            Err(failure) => {
                self.problem = Some(failure.message.clone());
                if let Some(after) = pause(failure) {
                    self.dirty = true;
                    self.again = Some(now.ticks + after);
                }
            }
        }
        true
    }

    fn has(&mut self, text: String, revision: Option<i64>, saving: bool) {
        // The server removes a note of mere spaces.
        let is_same =
            |draft: &Draft| draft.text == text || (text.is_empty() && draft.text.trim().is_empty());
        // What is on its way takes the place of this, and then the draft is a change again.
        if !saving && self.draft.as_ref().is_some_and(is_same) {
            self.draft = None;
        }
        self.here = Some(text);
        self.revision = revision;
    }

    pub fn saved(&mut self, text: String, revision: Option<i64>) {
        self.damaged = false;
        self.problem = None;
        if let Some(draft) = &mut self.draft {
            // Someone may have gone on typing.
            draft.base = Some(text.clone());
        }
        self.has(text, revision, false);
    }

    /// Back to what the server has. That is about to change while a text is on its way, so the
    /// old one stays as a draft.
    fn go_back(&mut self, saving: bool) {
        self.problem = None;
        self.draft = self.here.clone().filter(|_| saving).map(|text| Draft {
            base: Some(text.clone()),
            text,
        });
    }

    /// Nothing in it may be seen any more. Its views stay open.
    pub fn clear(&mut self) {
        *self = Self {
            views: self.views,
            ..Self::default()
        };
    }

    pub fn rescue(&mut self) -> Option<String> {
        let words = self.draft.take()?.text;
        Some(words).filter(|words| !words.trim().is_empty())
    }
}

/// Whether `kept`, from [`People::keep`], has exactly this text as the note about this person. The same
/// words about somebody else are another note.
pub fn keeps_note(kept: &str, about: &Id, text: &str) -> bool {
    let kept: BTreeMap<Id, Draft> = serde_json::from_str(kept).unwrap_or_default();
    kept.get(about).is_some_and(|draft| draft.text == text)
}

impl People {
    /// The note about this person, for every view of it.
    pub fn note(&self, about: &Id) -> Noted {
        let Some(note) = self.notes.get(about) else {
            return Noted::default();
        };
        let here = note.here.clone().unwrap_or_default();
        Noted {
            changed: note.draft.is_some(),
            meanwhile: note.meanwhile().map(str::to_owned),
            loading: note.here.is_none() && note.problem.is_none(),
            saving: self.saves_note(about),
            damaged: note.damaged,
            problem: note.problem.clone(),
            text: note.draft.as_ref().map_or(here, |draft| draft.text.clone()),
        }
    }

    pub fn open_note(&mut self, accounts: &mut Accounts, about: &Id, now: Now) -> Step {
        let note = self.notes.entry(about.clone()).or_default();
        note.views += 1;
        self.finish(accounts, Step::default(), now)
    }

    /// A view of it is gone. What isn't saved stays.
    pub fn close_note(&mut self, about: &Id) {
        if let Some(note) = self.notes.get_mut(about) {
            note.views = note.views.saturating_sub(1);
            if note.views == 0 {
                note.problem = None;
                // Nobody follows what happens to it from now on.
                note.doubt();
            }
        }
        self.notes.retain(|_, note| note.is_of_use());
    }

    /// Someone typed. Nothing is sent before [`People::save_note`].
    pub fn write_note(&mut self, about: &Id, text: String) {
        let saving = self.saves_note(about);
        let note = self.notes.entry(about.clone()).or_default();
        if note.here.as_ref() == Some(&text) {
            note.go_back(saving);
            return;
        }
        note.problem = None;
        match &mut note.draft {
            Some(draft) => draft.text = text,
            None => {
                let base = note.here.clone();
                note.draft = Some(Draft { base, text });
            }
        }
    }

    /// Back to what the server has.
    pub fn undo_note(&mut self, about: &Id) {
        let saving = self.saves_note(about);
        if let Some(note) = self.notes.get_mut(about) {
            note.go_back(saving);
        }
    }

    /// They would rather have their own words than those of the other device.
    pub fn insist_note(&mut self, about: &Id) {
        if let Some(note) = self.notes.get_mut(about) {
            note.problem = None;
            let here = note.here.clone();
            if let Some(draft) = &mut note.draft {
                draft.base = here;
            }
        }
    }

    /// An empty note is removed.
    pub fn save_note(&mut self, accounts: &mut Accounts, about: &Id, now: Now) -> Step {
        let mut step = Step::default();
        let is_saving = self.saves_note(about);
        let note = self.notes.get(about);
        let Some((note, draft)) = note.and_then(|note| Some((note, note.draft.as_ref()?))) else {
            return self.finish(accounts, step, now);
        };
        if is_saving {
            return self.finish(accounts, step, now);
        }
        let blank = draft.text.trim().is_empty();
        let body = if blank { "" } else { draft.text.as_str() }.to_owned();
        let problem = if !self.is_connected(accounts) {
            Some(OFFLINE.to_owned())
        } else if note.here.is_none() {
            // It could replace a note that they have never seen.
            Some(LOADING.to_owned())
        } else if note.meanwhile().is_some() {
            Some(MEANWHILE.to_owned())
        } else if body.chars().count() > MAX_NOTE {
            Some(format!("A note can have at most {MAX_NOTE} characters."))
        } else {
            None
        };
        if let Some(text) = problem {
            self.blame_note(about, text, &mut step);
            return self.finish(accounts, step, now);
        }
        let command = WriteNote {
            about: about.clone(),
            body: body.clone(),
            // If the server has another one by now, it refuses this, and `meanwhile` has it.
            seen: note.revision,
        };
        let doing = Doing::Note(about.clone(), body);
        self.send(accounts, &command, doing, now, &mut step);
        self.finish(accounts, step, now)
    }

    pub(crate) fn blame_note(&mut self, about: &Id, text: String, step: &mut Step) {
        if let Some(note) = self.notes.get_mut(about) {
            note.problem = Some(text.clone());
        }
        step.says.push(Say::Tell(text));
    }

    /// Every note that isn't saved, with whom it is about, for copying.
    pub fn unsaved_notes(&self) -> impl Iterator<Item = (&Id, &str)> {
        let all = self.notes.iter();
        let drafts = all.filter_map(|(about, note)| Some((about, note.draft.as_ref()?)));
        let words = drafts.map(|(about, draft)| (about, draft.text.as_str()));
        words.filter(|(_, words)| !words.trim().is_empty())
    }

    /// Every note that isn't saved, for the app to seal and keep until [`People::restore`].
    /// Nothing if all are.
    pub fn keep(&self) -> Option<String> {
        let drafts = self.notes.iter();
        let drafts = drafts.filter_map(|(about, note)| Some((about, note.draft.as_ref()?)));
        let drafts: BTreeMap<&Id, &Draft> = drafts.collect();
        if drafts.is_empty() {
            return None;
        }
        serde_json::to_string(&drafts).ok()
    }

    /// The app has started again with this from [`People::keep`]. It can come late, if the device
    /// couldn't read it at first. Then what was typed since stands beside it, and nothing is lost.
    pub fn restore(&mut self, kept: &str) {
        let kept: BTreeMap<Id, Draft> = serde_json::from_str(kept).unwrap_or_default();
        for (about, left) in kept {
            let note = self.notes.entry(about).or_default();
            note.draft = Some(match note.draft.take() {
                Some(now) => now.join(left),
                None => left,
            });
        }
    }
}
