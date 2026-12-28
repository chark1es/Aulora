//! What someone is writing: a comment, or the form for an event or a meeting. All windows
//! share it, and it is still there after a restart.

use std::collections::BTreeMap;

use crate::{Ctx, Part, cabinet::Came, cabinet::Job};

const PREFIX: &str = "connections.draft.";
const UNKEPT: &str = "What you write here can’t be saved on this device. It’s gone when you quit.";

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
    /// It was said once that nothing can be saved.
    said: bool,
}

impl Drafts {
    /// Whether a slot in the store is one of these.
    pub fn is_own(slot: &str) -> bool {
        slot.starts_with(PREFIX)
    }

    pub fn open(&mut self, ctx: &mut Ctx<'_>, name: &str) {
        let slot = format!("{PREFIX}{name}");
        if !self.all.contains_key(&slot) {
            ctx.step.jobs.push(Job::read(slot.clone()));
            self.all.insert(slot, Draft::default());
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
        draft.writing += 1;
        draft.text = Some(text.clone());
        ctx.step.jobs.push(Job::write(slot, text));
        ctx.changed(Part::Drafts);
    }

    pub fn came(&mut self, ctx: &mut Ctx<'_>, slot: &str, came: Came) {
        let Some(draft) = self.all.get_mut(slot) else {
            return;
        };
        match came {
            // Whoever typed before that has the newer text.
            Came::Found(text) => {
                if draft.text.is_none() {
                    draft.text = Some(text);
                }
            }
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
}
