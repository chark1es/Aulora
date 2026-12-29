//! What someone is writing: a comment, or the form for an event or a meeting. All windows
//! share it, and it is still there after a restart.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use aulora_api::Id;
use aulora_storage::{Result, Store};

use crate::{
    Ctx, Part,
    cabinet::{Came, Job, stream},
    letters::{Wish, has_refused},
};

const PREFIX: &str = "connections.draft.";
/// These are plain text. Everything else is a form.
const TEXTS: [&str; 2] = ["connections.draft.comment.", "connections.draft.reply."];
/// The names of those that aren't empty, because the store finds a draft only by its name.
const WRITTEN: &str = "connections.drafts";
const UNKEPT: &str = "What you write here can’t be saved on this device. It’s gone when you quit.";
const AGAIN: &str = "What you began here before is back.";
/// What a view says while [`Services::is_draft_unknown`](crate::Services::is_draft_unknown).
pub const UNREADABLE: &str = "This device can’t read what you may have typed here before, so nothing can be changed yet. \
                              It tries again by itself.";
/// The form for an event, the one for a meeting, and a meeting on its way, which can be there without
/// being in the list.
const FORMS: [&str; 3] = ["event", "meeting.once", "meeting"];

/// Whether this device has a form or a comment that this person hasn't sent, or one that GitHub or
/// Google has refused, also if nobody has looked at any since the start. Ask before all of it is deleted. Can wait for the disk.
///
/// # Errors
///
/// The store can't be read. Then there can be some.
pub fn has_unsaved(store: &Store, me: &Id) -> Result<bool> {
    let stream = stream(me);
    let names = store.draft(&stream, WRITTEN)?.text;
    if !names.is_empty() {
        let Ok(names) = serde_json::from_str::<BTreeSet<String>>(&names) else {
            return Ok(true);
        };
        for slot in names {
            // The outbox can have taken it at the very end of the last run.
            if !store.draft(&stream, &slot)?.text.is_empty() {
                return Ok(true);
            }
        }
    }
    has_refused(store, &stream)
}

/// Words on their way into the outbox, which takes them out of the draft in the same step.
struct Sending {
    /// What the draft was.
    text: String,
    /// It waits until the device has all of the draft.
    wish: Option<Wish>,
    /// Its ID in the outbox.
    op: Option<Id>,
}

#[derive(Default)]
struct Draft {
    /// Nothing until the device has said what it has.
    text: Option<String>,
    /// Somebody typed before that.
    early: bool,
    /// The device has answered, and can't read it. Nothing may take its place.
    unknown: bool,
    /// Of what the device has, once all of it is written. Nothing if nobody knows.
    revision: Option<u64>,
    /// How many writes are on their way.
    writing: usize,
    /// What is typed meanwhile is written afterwards.
    sending: Option<Sending>,
}

/// A wish that can go to the outbox now, with the slot and revision that it takes with it.
pub(crate) struct Ready {
    pub wish: Wish,
    /// Of the draft, for [`Drafts::left`].
    pub slot: Option<String>,
    pub draft: Option<(String, u64)>,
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

fn is_text(slot: &str) -> bool {
    TEXTS.iter().any(|kind| slot.starts_with(kind))
}

/// Both of them, as nobody has seen them together.
fn join(slot: &str, before: &str, now: &str) -> String {
    if now.is_empty() || now == before {
        before.to_owned()
    } else if is_text(slot) {
        format!("{before}\n\n{now}")
    } else {
        // Two forms can't become one. What was typed in the first moment is less.
        before.to_owned()
    }
}

impl Drafts {
    /// Whether a slot in the store is one of these.
    pub fn is_own(slot: &str) -> bool {
        Self::is_words(slot) || slot == WRITTEN
    }

    /// Whether somebody wrote what is in it.
    pub fn is_words(slot: &str) -> bool {
        slot.starts_with(PREFIX)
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

    /// The list has a draft for at least as long as it is there. Nobody writes over one that
    /// wasn't read yet.
    fn keep_list(&self, ctx: &mut Ctx<'_>) {
        if !self.known {
            return;
        }
        let text = if self.written.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&self.written).unwrap_or_default()
        };
        ctx.step.jobs.push(Job::write(WRITTEN, text));
    }

    pub fn open(&mut self, ctx: &mut Ctx<'_>, name: &str) {
        self.look(ctx, format!("{PREFIX}{name}"));
    }

    fn look(&mut self, ctx: &mut Ctx<'_>, slot: String) {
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
        draft.is_none_or(|draft| draft.writing == 0 && draft.sending.is_none())
    }

    /// Whether the device was asked, and hasn't said yet what is there.
    pub fn is_unread(&self, name: &str) -> bool {
        let draft = self.all.get(&format!("{PREFIX}{name}"));
        draft.is_some_and(|draft| draft.text.is_none())
    }

    /// Whether the device can't read what is there. It tries again by itself.
    pub fn is_unknown(&self, name: &str) -> bool {
        let draft = self.all.get(&format!("{PREFIX}{name}"));
        draft.is_some_and(|draft| draft.unknown)
    }

    /// A form that this version of the app doesn't understand. It isn't nothing, so nothing takes
    /// its place either.
    pub fn odd(&mut self, ctx: &mut Ctx<'_>, name: &str) {
        let draft = self.all.get_mut(&format!("{PREFIX}{name}"));
        if let Some(draft) = draft.filter(|draft| draft.sending.is_none()) {
            (draft.text, draft.unknown) = (None, true);
            ctx.changed(Part::Drafts);
        }
    }

    /// Somebody goes on without what may be there.
    pub fn start_without(&mut self, ctx: &mut Ctx<'_>, name: &str) {
        if self.is_unknown(name) {
            ctx.step.jobs.push(Job::give_up(format!("{PREFIX}{name}")));
        }
    }

    /// Whether what was in it is just going into the outbox.
    pub fn is_sending(&self, name: &str) -> bool {
        let draft = self.all.get(&format!("{PREFIX}{name}"));
        draft.is_some_and(|draft| draft.sending.is_some())
    }

    /// Empty text forgets it.
    pub fn typed(&mut self, ctx: &mut Ctx<'_>, name: &str, text: String) {
        let slot = format!("{PREFIX}{name}");
        let draft = self.all.entry(slot.clone()).or_default();
        if draft.unknown || draft.text.as_ref() == Some(&text) {
            return;
        }
        self.changes += 1;
        draft.early |= draft.text.is_none();
        draft.text = Some(text);
        if draft.sending.is_none() {
            self.write(ctx, &slot);
        }
        ctx.changed(Part::Drafts);
    }

    /// Gives the device what the draft is now.
    fn write(&mut self, ctx: &mut Ctx<'_>, slot: &str) {
        let Some(draft) = self.all.get_mut(slot) else {
            return;
        };
        let text = draft.text.clone().unwrap_or_default();
        draft.writing += 1;
        let gone = text.is_empty();
        if !gone && self.written.insert(slot.to_owned()) {
            self.keep_list(ctx);
        }
        ctx.step.jobs.push(Job::write(slot, text));
        if gone && self.written.remove(slot) {
            self.keep_list(ctx);
        }
    }

    /// Takes the words out of a draft, for the outbox. Nothing if that has to wait until the device
    /// has all of them: then [`Drafts::came`] hands it out.
    pub fn send(&mut self, ctx: &mut Ctx<'_>, name: &str, wish: Wish) -> Option<Ready> {
        let slot = format!("{PREFIX}{name}");
        let draft = self.all.get_mut(&slot).filter(|draft| {
            let has_words = draft.text.as_ref().is_some_and(|text| !text.is_empty());
            has_words && draft.sending.is_none()
        });
        let Some(draft) = draft else {
            return Some(Ready {
                wish,
                slot: None,
                draft: None,
            });
        };
        self.changes += 1;
        ctx.changed(Part::Drafts);
        let waits = draft.writing > 0;
        let (now, later) = if waits {
            (None, Some(wish))
        } else {
            (Some(wish), None)
        };
        draft.sending = Some(Sending {
            text: draft.text.replace(String::new()).unwrap_or_default(),
            wish: later,
            op: None,
        });
        let revision = draft.revision;
        now.map(|wish| Ready {
            wish,
            draft: revision.map(|revision| (slot.clone(), revision)),
            slot: Some(slot),
        })
    }

    /// It is on its way under this ID. Without one the words come back.
    pub fn left(&mut self, ctx: &mut Ctx<'_>, slot: &str, op: Option<Id>) {
        if op.is_none() {
            self.end(ctx, slot, false);
        } else if let Some(sending) = self.sending(slot) {
            sending.op = op;
        }
    }

    fn sending(&mut self, slot: &str) -> Option<&mut Sending> {
        self.all.get_mut(slot)?.sending.as_mut()
    }

    /// Whether the outbox has it. Says whether the draft has the words again, or nothing if they
    /// were never in one.
    pub fn ended(&mut self, ctx: &mut Ctx<'_>, op: &Id, is_saved: bool) -> Option<bool> {
        let own = self.all.iter().find(|(_, draft)| {
            let sending = draft.sending.as_ref();
            sending.is_some_and(|sending| sending.op.as_ref() == Some(op))
        });
        let slot = own?.0.clone();
        Some(self.end(ctx, &slot, is_saved))
    }

    fn end(&mut self, ctx: &mut Ctx<'_>, slot: &str, is_saved: bool) -> bool {
        let Some(draft) = self.all.get_mut(slot) else {
            return false;
        };
        let Some(sending) = draft.sending.take() else {
            return false;
        };
        let is_untouched = draft.text.as_deref() == Some("");
        self.changes += 1;
        ctx.changed(Part::Drafts);
        if !is_saved && is_untouched {
            // The device still has it.
            draft.text = Some(sending.text);
            return true;
        }
        if is_untouched && draft.early {
            // Nobody has read yet what the device has there.
            draft.text = None;
            return false;
        }
        self.write(ctx, slot);
        false
    }

    /// Hands out a wish that waited for this.
    pub fn came(
        &mut self,
        ctx: &mut Ctx<'_>,
        slot: &str,
        came: Came,
        revision: u64,
    ) -> Option<Ready> {
        if slot == WRITTEN {
            match came {
                Came::Found(text) => self.recall(ctx, &text),
                // It only has names. Whatever is opened comes back into it.
                Came::Unread { damaged: true } if !self.known => {
                    ctx.step.jobs.push(Job::give_up(WRITTEN));
                    for name in FORMS {
                        self.open(ctx, name);
                    }
                }
                _ => {}
            }
            return None;
        }
        let draft = self.all.get_mut(slot)?;
        ctx.changed(Part::Drafts);
        match came {
            Came::Found(text) if draft.text.is_none() => {
                draft.revision = Some(revision);
                draft.unknown = false;
                let is_empty = text.is_empty();
                draft.text = Some(text);
                // The list can be older, or the outbox can have taken it.
                let differs = match is_empty {
                    true => self.written.remove(slot),
                    false => self.written.insert(slot.to_owned()),
                };
                if differs {
                    self.keep_list(ctx);
                }
                return None;
            }
            Came::Found(text) => {
                if std::mem::take(&mut draft.early) && !text.is_empty() {
                    self.both(ctx, slot, &text);
                }
                return None;
            }
            // It is read again.
            Came::Unread { .. } => {
                draft.unknown = draft.text.is_none();
                return None;
            }
            Came::Kept => {
                draft.writing = draft.writing.saturating_sub(1);
                draft.revision = Some(revision);
                draft.early = false;
            }
            Came::Other(text) => {
                draft.writing = draft.writing.saturating_sub(1);
                // What is there isn't what is sent.
                draft.revision = None;
                draft.early = false;
                self.both(ctx, slot, &text);
            }
            Came::Lost => {
                draft.writing = draft.writing.saturating_sub(1);
                draft.revision = None;
                if !self.said {
                    self.said = true;
                    ctx.tell(UNKEPT);
                }
            }
        }
        let draft = self.all.get_mut(slot)?;
        if draft.writing > 0 {
            return None;
        }
        let wish = draft.sending.as_mut()?.wish.take()?;
        Some(Ready {
            wish,
            slot: Some(slot.to_owned()),
            draft: draft.revision.map(|revision| (slot.to_owned(), revision)),
        })
    }

    /// The device has had other words there all along.
    fn both(&mut self, ctx: &mut Ctx<'_>, slot: &str, before: &str) {
        let Some(draft) = self.all.get_mut(slot) else {
            return;
        };
        let now = draft.text.clone().unwrap_or_default();
        // Somebody wanted it gone, without having to read it.
        if now.is_empty() && draft.sending.is_none() {
            return;
        }
        let both = join(slot, before, &now);
        if both == now {
            return;
        }
        self.changes += 1;
        draft.text = Some(both);
        if draft.sending.is_none() {
            self.write(ctx, slot);
        }
        if !is_text(slot) {
            ctx.tell(AGAIN);
        }
    }

    /// Everything that was written goes, also what nobody has opened.
    pub fn forget(&mut self, ctx: &mut Ctx<'_>) {
        for slot in self.written.clone() {
            if let Some(draft) = self.all.get_mut(&slot)
                && draft.sending.take().is_some()
            {
                // Its text is empty already, and the device can still have the words.
                draft.text = None;
            }
            if let Some(name) = slot.strip_prefix(PREFIX) {
                self.start_without(ctx, name);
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
        self.written.extend(missing.iter().cloned());
        self.known = true;
        self.changes += 1;
        if mine {
            self.keep_list(ctx);
        }
        for slot in missing {
            if Self::is_words(&slot) {
                self.look(ctx, slot);
            }
        }
        ctx.changed(Part::Drafts);
    }
}
