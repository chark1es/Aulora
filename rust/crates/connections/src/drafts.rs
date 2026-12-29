//! What someone is writing: a comment, or the form for an event or a meeting. All windows
//! share it, and it is still there after a restart.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use aulora_api::Id;
use aulora_storage::{Result, Store};

use crate::{
    Ctx, Part,
    cabinet::{Came, Job, stream},
    letters::{KEPT, has_refused},
};

const PREFIX: &str = "connections.draft.";
/// The names of those that aren't empty, because the store finds a draft only by its name.
const WRITTEN: &str = "connections.drafts";
const UNKEPT: &str = "What you write here can’t be saved on this device. It’s gone when you quit.";

/// Whether this device has a form or a comment that this person hasn't sent, or one that GitHub or
/// Google has refused, also if nobody has looked at any since the start. Ask before all of it is deleted. Can wait for the disk.
///
/// # Errors
///
/// The store can't be read. Then there can be some.
pub fn has_unsaved(store: &Store, me: &Id) -> Result<bool> {
    let stream = stream(me);
    let written = store.draft(&stream, WRITTEN)?;
    Ok(!written.text.is_empty() || has_refused(&store.draft(&stream, KEPT)?.text))
}

#[derive(Default)]
struct Draft {
    /// Nothing until the device has said what it has.
    text: Option<String>,
    /// How many writes are on their way.
    writing: usize,
}

#[derive(Default)]
pub(crate) struct Drafts {
    all: BTreeMap<String, Draft>,
    /// Where something is written, also in those that nobody has opened.
    written: BTreeSet<String>,
    /// Goes up with every change of a text.
    changes: u64,
    /// Whether the device has said what was written before this start.
    known: bool,
    /// It was said once that nothing can be saved.
    said: bool,
}

impl Drafts {
    /// Whether a slot in the store is one of these.
    pub fn is_own(slot: &str) -> bool {
        slot.starts_with(PREFIX) || slot == WRITTEN
    }

    pub fn begin(&self, ctx: &mut Ctx<'_>) {
        ctx.step.jobs.push(Job::read(WRITTEN));
    }

    /// Nothing until the device has said it.
    pub fn is_any(&self) -> Option<bool> {
        (self.known || !self.written.is_empty()).then_some(!self.written.is_empty())
    }

    pub fn changes(&self) -> u64 {
        self.changes
    }

    fn list(&self) -> Job {
        let text = if self.written.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&self.written).unwrap_or_default()
        };
        Job::write(WRITTEN, text)
    }

    pub fn open(&mut self, ctx: &mut Ctx<'_>, name: &str) {
        let slot = format!("{PREFIX}{name}");
        if let Entry::Vacant(place) = self.all.entry(slot) {
            ctx.step.jobs.push(Job::read(place.key().clone()));
            place.insert(Draft::default());
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.all.get(&format!("{PREFIX}{name}"))?.text.as_deref()
    }

    pub fn is_saved(&self, name: &str) -> bool {
        let draft = self.all.get(&format!("{PREFIX}{name}"));
        draft.is_none_or(|draft| draft.writing == 0)
    }

    /// Empty text forgets it.
    pub fn typed(&mut self, ctx: &mut Ctx<'_>, name: &str, text: String) {
        let slot = format!("{PREFIX}{name}");
        let draft = self.all.entry(slot.clone()).or_default();
        if draft.text.as_ref() == Some(&text) {
            return;
        }
        self.changes += 1;
        draft.writing += 1;
        draft.text = Some(text.clone());
        // The list has a draft for at least as long as it is there.
        let gone = text.is_empty();
        if !gone && self.written.insert(slot.clone()) {
            ctx.step.jobs.push(self.list());
        }
        ctx.step.jobs.push(Job::write(slot.clone(), text));
        if gone && self.written.remove(&slot) {
            ctx.step.jobs.push(self.list());
        }
        ctx.changed(Part::Drafts);
    }

    pub fn came(&mut self, ctx: &mut Ctx<'_>, slot: &str, came: Came) {
        if slot == WRITTEN {
            if let Came::Found(text) = came {
                self.recall(ctx, &text);
            }
            return;
        }
        let Some(draft) = self.all.get_mut(slot) else {
            return;
        };
        match came {
            // Whoever typed before that has the newer text.
            Came::Found(text) if draft.text.is_none() => draft.text = Some(text),
            Came::Found(_) => {}
            Came::Kept => draft.writing = draft.writing.saturating_sub(1),
            Came::Lost => {
                draft.writing = draft.writing.saturating_sub(1);
                if !self.said {
                    self.said = true;
                    ctx.tell(UNKEPT);
                }
            }
        }
        ctx.changed(Part::Drafts);
    }

    /// Everything that was written goes, also what nobody has opened.
    pub fn forget(&mut self, ctx: &mut Ctx<'_>) {
        for slot in self.written.clone() {
            if let Some(name) = slot.strip_prefix(PREFIX) {
                self.typed(ctx, name, String::new());
            }
        }
    }

    /// What was written before this start. What somebody has typed since then counts more.
    fn recall(&mut self, ctx: &mut Ctx<'_>, text: &str) {
        let before = serde_json::from_str::<BTreeSet<String>>(text).unwrap_or_default();
        let empty = |slot: &String| {
            let draft = self.all.get(slot);
            draft.is_some_and(|draft| draft.text.as_deref() == Some(""))
        };
        let missing: Vec<_> = before.into_iter().filter(|slot| !empty(slot)).collect();
        let mine = !self.written.is_empty();
        self.written.extend(missing);
        self.known = true;
        self.changes += 1;
        if mine {
            ctx.step.jobs.push(self.list());
        }
        ctx.changed(Part::Drafts);
    }
}
