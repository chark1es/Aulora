//! What someone is writing: a comment, or the form for an event or a meeting. All windows
//! share it, and it is still there after a restart.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use aulora_api::Id;
use aulora_storage::{Result, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Ctx, Part,
    cabinet::{Came, Job, stream},
    letters::has_refused,
};

const PREFIX: &str = "connections.draft.";
/// These are plain text. Everything else is a form.
const TEXTS: [&str; 2] = [COMMENTS, "connections.draft.reply."];
/// Everybody sees who has written one of these, so the device keeps them as [`Signed`].
const COMMENTS: &str = "connections.draft.comment.";
/// The names of those that aren't empty, because the store finds a draft only by its name.
const WRITTEN: &str = "connections.drafts";
/// A new meeting on its way, with a copy of what its draft was. See [`FORMS`].
const ON_ITS_WAY: &str = "connections.draft.meeting.once";
/// Where this crate keeps something of its own among the drafts. Nobody has written that: the words
/// of a meeting on its way are in its draft too, and nobody has to hear of them twice.
pub const OWN_SLOTS: [&str; 2] = [WRITTEN, ON_ITS_WAY];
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
    has_refused(store)
}

/// A comment as the device keeps it. The account stands in the same draft, so no crash and no full disk
/// can keep the words and lose whose they are.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    /// The ID of the GitHub account that it was begun with. Nothing if nobody knows.
    account: Option<String>,
    text: String,
}

/// What the device gets for these words.
fn sealed(slot: &str, account: Option<&String>, text: &str) -> String {
    if text.is_empty() || !slot.starts_with(COMMENTS) {
        return text.to_owned();
    }
    let signed = Signed {
        account: account.cloned(),
        text: text.to_owned(),
    };
    serde_json::to_string(&signed).unwrap_or_default()
}

/// The account and the words in what the device has. Words that stand there alone are nobody's.
fn opened(slot: &str, kept: String) -> (Option<String>, String) {
    if slot.starts_with(COMMENTS)
        && let Ok(Signed { account, text }) = serde_json::from_str(&kept)
    {
        return (account, text);
    }
    (None, kept)
}

/// Words on their way into the outbox, which takes them out of the draft in the same step.
struct Sending {
    /// What the draft was.
    text: String,
    author: Option<String>,
    /// Its ID in the outbox.
    op: Option<Id>,
}

#[derive(Default)]
struct Draft {
    /// Nothing until the device has said what it has.
    text: Option<String>,
    /// Of a comment, see [`Signed`].
    author: Option<String>,
    /// Somebody typed before that.
    early: bool,
    /// The device has answered, and can't read it. Nothing may take its place.
    unknown: bool,
    /// How many writes are on their way.
    writing: usize,
    /// The last write didn't work, so nobody can say what the device has.
    lost: bool,
    /// Only one at a time. What is typed meanwhile is the next draft, and is stored like any other:
    /// the store does everything in its order, so the outbox has taken the words before that.
    sending: Option<Sending>,
}

/// What a draft gives to the outbox.
pub(crate) enum Release {
    /// There is no such draft, or nothing is in it.
    Nothing,
    /// Its slot, and what the device has there. Say with [`Drafts::left`] whether they left.
    Words(String, String),
    /// The words before these are still on their way.
    Busy,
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

/// What somebody has written in the form for an event or a meeting, for copying. Not its days, its
/// people and the like, and not what was there before they changed it.
fn written_in(rough: &Value) -> String {
    // What people call it, its name in the form, and that in an event as the server has it.
    const TYPED: [(&str, &str, &str); 3] = [
        ("Title", "title", "title"),
        ("Place", "place", "location"),
        ("Description", "description", "description"),
    ];
    let form = &rough["form"];
    let texts = TYPED.iter().filter_map(|(label, name, old)| {
        let text = form[*name].as_str()?;
        // An event has it in its form, and a meeting beside it.
        let was = form["was"][*old].as_str().or(rough["was"][*name].as_str());
        (!text.trim().is_empty() && was != Some(text)).then_some((label, text))
    });
    let texts: Vec<_> = texts.collect();
    if let [(_, text)] = texts[..] {
        return text.to_owned();
    }
    let lines = texts.iter().map(|(label, text)| format!("{label}: {text}"));
    lines.collect::<Vec<_>>().join("\n")
}

/// Whether nothing of what was there is left: somebody chose all of it, and wrote over it.
pub(crate) fn is_anew(before: &str, now: &str) -> bool {
    // A full stop or a blank at both ends says nothing.
    let counts = |c: char| !c.is_whitespace() && !c.is_ascii_punctuation();
    let begins = before.chars().zip(now.chars());
    let ends = before.chars().rev().zip(now.chars().rev());
    let stays = |(one, other): &(char, char)| one == other;
    let mut same = begins.take_while(stays).chain(ends.take_while(stays));
    !same.any(|(c, _)| counts(c))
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

    /// The words that the device hasn't confirmed, with their slots.
    pub fn unwritten(&self) -> impl Iterator<Item = (&str, &str)> {
        let all = self.all.iter().flat_map(|(slot, draft)| {
            let is_open = draft.writing > 0 || draft.lost || draft.early;
            let own = draft.text.as_deref().filter(|_| is_open);
            // The outbox hasn't said that it has these.
            let going = draft.sending.as_ref().map(|sending| sending.text.as_str());
            own.into_iter()
                .chain(going)
                .map(move |text| (slot.as_str(), text))
        });
        all.filter(|(_, text)| !text.is_empty())
    }

    /// The same for somebody to read and copy.
    pub fn unwritten_words(&self) -> Vec<String> {
        // The words of a meeting on its way are in its draft too.
        let all = self.unwritten().filter(|(slot, _)| *slot != ON_ITS_WAY);
        let all = all.map(|(slot, text)| {
            let name = slot.strip_prefix(PREFIX).unwrap_or(slot);
            // Everything else is plain text, whatever it looks like.
            let form = FORMS.contains(&name).then(|| serde_json::from_str(text));
            match form {
                Some(Ok(form)) => written_in(&form),
                _ => text.to_owned(),
            }
        });
        all.filter(|text| !text.trim().is_empty()).collect()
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

    /// Whether the device surely has it as it is now, so that it is there after any end of the app.
    pub fn is_stored(&self, name: &str) -> bool {
        let draft = self.all.get(&format!("{PREFIX}{name}"));
        self.is_saved(name) && draft.is_none_or(|draft| !draft.lost)
    }

    /// Writes it once more, if that didn't work the last time.
    pub fn retry(&mut self, ctx: &mut Ctx<'_>, name: &str) {
        let slot = format!("{PREFIX}{name}");
        let is_lost = |draft: &Draft| draft.lost && draft.writing == 0;
        if self.all.get(&slot).is_some_and(is_lost) {
            self.write(ctx, &slot);
        }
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

    /// The ID of the GitHub account that a comment was begun with. Nothing if nobody knows.
    pub fn author(&self, name: &str) -> Option<&str> {
        let draft = self.all.get(&format!("{PREFIX}{name}"))?;
        draft.author.as_deref()
    }

    /// Empty text forgets it.
    pub fn typed(&mut self, ctx: &mut Ctx<'_>, name: &str, text: String) {
        self.typed_as(ctx, name, text, None);
    }

    /// The same for a comment, with the account that is connected now. It only counts for words that
    /// are begun with this, also if they take the place of all that was there in one step.
    pub fn typed_as(&mut self, ctx: &mut Ctx<'_>, name: &str, text: String, account: Option<&str>) {
        let slot = format!("{PREFIX}{name}");
        let draft = self.all.entry(slot.clone()).or_default();
        if draft.unknown || draft.text.as_ref() == Some(&text) {
            return;
        }
        self.changes += 1;
        draft.early |= draft.text.is_none();
        if text.is_empty() {
            draft.author = None;
        } else if draft
            .text
            .as_ref()
            .is_none_or(|before| is_anew(before, &text))
        {
            draft.author = account.map(str::to_owned);
        }
        draft.text = Some(text);
        self.write(ctx, &slot);
        ctx.changed(Part::Drafts);
    }

    /// Gives the device what the draft is now.
    fn write(&mut self, ctx: &mut Ctx<'_>, slot: &str) {
        let Some(draft) = self.all.get_mut(slot) else {
            return;
        };
        let text = draft.text.clone().unwrap_or_default();
        let kept = sealed(slot, draft.author.as_ref(), &text);
        draft.writing += 1;
        let gone = text.is_empty();
        if !gone && self.written.insert(slot.to_owned()) {
            self.keep_list(ctx);
        }
        ctx.step.jobs.push(Job::write(slot, kept));
        if gone && self.written.remove(slot) {
            self.keep_list(ctx);
        }
    }

    /// Takes the words out of a draft, for the outbox.
    pub fn send(&mut self, ctx: &mut Ctx<'_>, name: &str) -> Release {
        let slot = format!("{PREFIX}{name}");
        let Some(draft) = self.all.get_mut(&slot) else {
            return Release::Nothing;
        };
        if draft.sending.is_some() {
            return Release::Busy;
        }
        let Some(text) = draft.text.clone().filter(|text| !text.is_empty()) else {
            return Release::Nothing;
        };
        let author = draft.author.take();
        // The outbox compares it with what is there.
        let kept = sealed(&slot, author.as_ref(), &text);
        draft.text = Some(String::new());
        draft.sending = Some(Sending {
            text,
            author,
            op: None,
        });
        self.changes += 1;
        ctx.changed(Part::Drafts);
        Release::Words(slot, kept)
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
            (draft.text, draft.author) = (Some(sending.text), sending.author);
            // The outbox can have set it aside, or somebody typed meanwhile and took that back.
            self.write(ctx, slot);
            return true;
        }
        if is_untouched && draft.early {
            // Nobody has read yet what the device has there.
            draft.text = None;
        } else if is_untouched {
            // The outbox has emptied it, and now the list hears of that.
            self.write(ctx, slot);
        }
        false
    }

    pub fn came(&mut self, ctx: &mut Ctx<'_>, slot: &str, came: Came) {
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
            return;
        }
        let Some(draft) = self.all.get_mut(slot) else {
            return;
        };
        ctx.changed(Part::Drafts);
        match came {
            Came::Found(kept) if draft.text.is_none() => {
                draft.unknown = false;
                let (author, text) = opened(slot, kept);
                let is_empty = text.is_empty();
                (draft.text, draft.author) = (Some(text), author);
                // The list can be older, or the outbox can have taken it.
                let differs = match is_empty {
                    true => self.written.remove(slot),
                    false => self.written.insert(slot.to_owned()),
                };
                if differs {
                    self.keep_list(ctx);
                }
            }
            Came::Found(kept) => {
                if std::mem::take(&mut draft.early) && !kept.is_empty() {
                    self.both(ctx, slot, kept);
                }
            }
            // It is read again.
            Came::Unread { .. } => draft.unknown = draft.text.is_none(),
            Came::Kept => {
                draft.writing = draft.writing.saturating_sub(1);
                (draft.early, draft.lost) = (false, false);
            }
            Came::Other(kept) => {
                draft.writing = draft.writing.saturating_sub(1);
                (draft.early, draft.lost) = (false, false);
                self.both(ctx, slot, kept);
            }
            Came::Lost => {
                draft.writing = draft.writing.saturating_sub(1);
                draft.lost = true;
                if !self.said {
                    self.said = true;
                    ctx.tell(UNKEPT);
                }
            }
            // Those are letters.
            Came::All(..) => {}
        }
    }

    /// The device has had other words there all along.
    fn both(&mut self, ctx: &mut Ctx<'_>, slot: &str, kept: String) {
        let Some(draft) = self.all.get_mut(slot) else {
            return;
        };
        let now = draft.text.clone().unwrap_or_default();
        // Somebody wanted it gone, without having to read it.
        if now.is_empty() && draft.sending.is_none() {
            return;
        }
        let (author, before) = opened(slot, kept);
        let both = join(slot, &before, &now);
        // Of words from two accounts nobody can say whose they are. Somebody has to.
        let is_one = now.is_empty() || draft.author == author;
        let author = author.filter(|_| is_one);
        if both == now && draft.author == author {
            return;
        }
        self.changes += 1;
        (draft.text, draft.author) = (Some(both), author);
        self.write(ctx, slot);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_that_take_the_place_of_all_others_are_begun_anew() {
        for (before, now, anew) in [
            ("", "N", true),
            ("Fine.", "", true),
            ("Fine.", "N", true),
            // Both only end like a sentence.
            ("Fine.", "No way.", true),
            ("Fine.", "Fine, and more.", false),
            ("Fine.", "F", false),
            ("Fine.", "All fine", true),
            ("fine.", "All fine.", false),
            ("👍", "👍👍", false),
        ] {
            assert_eq!(is_anew(before, now), anew, "{before:?} to {now:?}");
        }
    }
}
