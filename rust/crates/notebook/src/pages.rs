//! Looking at a note and writing in it, while others may do the same. Each public function
//! says what happened, and `go` decides what comes next, whatever it was.

use aulora_api::{
    Code, Failure, Id,
    notes::{CreateNote, GetNote, Note, NoteHistory},
};
use aulora_client_chat::{
    document::{Tick, ticked},
    merge::joined,
    seen::{self, Seen},
};
use aulora_client_notes::{
    Editing, Next, Text,
    edit::{COMPOSING_MS, PAUSE_MS, applied},
};

use crate::{
    Doing, Notebook, Now, Out, Page, Saving, Say, Want,
    acts::Acting,
    keeper::Work,
    notebook::{Asked, pause},
    words,
};

/// So often a change goes on over somebody else's before a person has to try again.
pub(crate) const TRIES: u32 = 5;
/// Before the device keeps what is typed.
const WRITE_MS: u64 = 300;
/// Before the device tries again to keep what it couldn't.
const AGAIN_MS: u64 = 30_000;
/// For a question that asking again soon can't help.
const SELDOM_MS: u64 = 60_000;

/// A long text takes longer to keep, so that happens less often.
fn write_pause(editing: &Editing) -> u64 {
    WRITE_MS + (editing.base.body.len() + editing.text.body.len()) as u64 / 200
}

fn may_pass(code: Code) -> bool {
    matches!(
        code,
        Code::Unavailable | Code::RateLimited | Code::Expired | Code::SignInRequired
    )
}

impl Page {
    /// Whether what is typed can leave now.
    pub(crate) fn is_ready(&self) -> bool {
        self.is_unsaved()
            && self.note.is_some()
            && self.sending.is_none()
            && self.load_at.is_none()
            && !(self.loading || self.stale || self.gone || self.contested)
            && !self.is_unsure()
    }

    /// A save has begun, perhaps in an earlier start, and nobody knows how it ended. Or somebody
    /// began from another text than the one that this device has, which can be the older one. The
    /// note has to come from the server before anything else is decided.
    fn is_unsure(&self) -> bool {
        let is_other = |editing: &Editing| {
            let note = self.note.as_ref().filter(|_| self.recalled);
            note.is_some_and(|note| editing.base != Text::of(note))
        };
        let unsure = |editing: &Editing| editing.is_unsure() || is_other(editing);
        self.sending.is_none() && self.editing.as_ref().is_some_and(unsure)
    }

    /// The server has said what the note is now, so that is over.
    fn is_sure(&mut self) {
        if let (None, Some(editing)) = (&self.sending, &mut self.editing) {
            editing.refused();
        }
    }

    /// How long someone has to stop typing before it is saved.
    fn pause(&self) -> u64 {
        if self.composing {
            COMPOSING_MS
        } else {
            PAUSE_MS
        }
    }

    /// Something else is unsaved now than what the device has.
    fn write_soon(&mut self, now: Now) {
        let pause = self.editing.as_ref().map_or(0, write_pause);
        self.write_at.get_or_insert(now.ticks + pause);
    }

    fn write_now(&mut self, now: Now) {
        self.write_at = Some(now.ticks);
    }

    /// The person has chosen between their text and the one that an earlier start left. False if
    /// there was nothing to choose.
    fn choose(
        &mut self,
        now: Now,
        choose: impl FnOnce(&mut Editing, Option<&Note>) -> bool,
    ) -> bool {
        let note = self.note.as_ref();
        let editing = self.editing.as_mut();
        if !editing.is_some_and(|editing| choose(editing, note)) {
            return false;
        }
        self.version += 1;
        self.problem = None;
        self.save_at = Some(now.ticks);
        self.write_now(now);
        self.weigh();
        true
    }

    /// What is typed goes. An earlier text takes its place, if there is one.
    pub(crate) fn give_up(&mut self, now: Now) {
        if !self.choose(now, Editing::take_earlier) {
            self.drop_words(now);
        }
    }

    /// What is typed goes, and the note's own text shows again.
    fn drop_words(&mut self, now: Now) {
        self.editing = None;
        (self.finishing, self.quick, self.contested) = (false, false, false);
        self.composing = false;
        (self.save_at, self.problem) = (None, None);
        self.version += 1;
        self.write_now(now);
    }
}

impl Notebook {
    /// Nothing if no view has it open and everything in it is saved.
    pub fn page(&self, note: &Id) -> Option<&Page> {
        self.pages.get(note)
    }

    /// The notes with something that isn't on the server, open or not. Some can be from an
    /// earlier start.
    pub fn unsaved(&self) -> impl Iterator<Item = (&Id, &Page)> {
        self.pages.iter().filter(|(_, page)| page.is_unsaved())
    }

    /// Whether the device still has something that somebody took back. See
    /// [`Page::is_undeleted`].
    pub fn has_undeleted(&self) -> bool {
        self.pages.values().any(Page::is_undeleted)
    }

    /// Whether what someone wrote in a note is saved, and if not, why.
    pub fn saving(&self, note: &Id, now: Now) -> Saving {
        let Some(page) = self.pages.get(note) else {
            return Saving::Nothing;
        };
        match page.saving(self.online) {
            Saving::Waiting => match self.may(Doing::Edit, now) {
                Err(why) if self.rights.is_some() => Saving::Refused(why),
                _ => Saving::Waiting,
            },
            other => other,
        }
    }

    /// The library knows a newer version than the one that is here. Say so if that lasts,
    /// such as without a connection.
    pub fn is_behind(&self, note: &Id) -> bool {
        let page = self.pages.get(note).and_then(Page::note);
        let summary = self.summary(note);
        page.zip(summary)
            .is_some_and(|(note, summary)| summary.revision > note.summary.revision)
    }

    /// Lets a view use a page, and does what comes of that.
    pub(crate) fn with(
        &mut self,
        note: &Id,
        now: Now,
        call: impl FnOnce(&mut Page, &mut Out),
    ) -> Out {
        let mut out = Out::default();
        if let Some(page) = self.pages.get_mut(note) {
            call(page, &mut out);
            out.say(Say::Note(note.clone()));
            self.go(note, now, &mut out);
        }
        self.finish(out, now)
    }

    /// For each view that shows a note. They share the text.
    pub fn open(&mut self, note: &Id, now: Now) -> Out {
        let mut out = Out::default();
        let page = self.pages.entry(note.clone()).or_default();
        page.views += 1;
        if page.is_unsaved() {
            page.finishing = false;
        }
        if page.note.is_none() {
            page.recalling = true;
            out.keep(Work::Read(note.clone()));
        }
        // Its events say when somebody else changes it.
        self.want_library(&mut out);
        out.say(Say::Note(note.clone()));
        self.go(note, now, &mut out);
        self.finish(out, now)
    }

    /// A view of it is gone. What someone wrote is saved, or kept until it can be.
    pub fn close(&mut self, note: &Id, now: Now) -> Out {
        if let Some((views, _)) = self.left.get_mut(note) {
            *views -= 1;
            if *views == 0 {
                self.left.remove(note);
            }
            return self.finish(Out::default(), now);
        }
        if self.pages.get(note).is_some_and(|page| page.views <= 1) {
            self.drop_history(note);
        }
        self.with(note, now, |page, _| {
            page.views = page.views.saturating_sub(1);
            if page.views == 0 {
                page.leave(now);
            }
        })
    }

    /// Someone wants to write. Every view of the note then has the same field.
    pub fn begin_writing(&mut self, note: &Id, now: Now) -> Out {
        if let Err(why) = self.may(Doing::Edit, now) {
            return self.refuse(note, why, now);
        }
        let id = note.clone();
        self.with(note, now, |page, out| match (&page.editing, &page.note) {
            (Some(_), _) => page.finishing = false,
            // Its text is missing here, and saving would replace it with nothing.
            (None, Some(note)) if note.summary.damaged => {
                out.tell(id, words::DAMAGED);
            }
            (None, Some(note)) if !page.gone => page.editing = Some(Editing::new(note)),
            _ => out.tell(id, words::NOT_OPEN),
        })
    }

    /// The whole title, as it is now.
    pub fn typed_title(&mut self, note: &Id, title: String, now: Now) -> Out {
        let is_new = self.page(note).is_none_or(|page| page.title() != title);
        self.typed(note, is_new, now, |text| text.title = title)
    }

    /// The whole text, as it is now.
    pub fn typed_body(&mut self, note: &Id, body: String, now: Now) -> Out {
        let is_new = self.page(note).is_none_or(|page| page.body() != body);
        self.typed(note, is_new, now, |text| text.body = body)
    }

    fn typed(&mut self, note: &Id, is_new: bool, now: Now, change: impl FnOnce(&mut Text)) -> Out {
        self.with(note, now, |page, _| {
            if page.editing.is_none() {
                page.editing = page.note.as_ref().map(Editing::new);
            }
            if page.editing.is_none() || !is_new {
                return;
            }
            page.takes(change);
            (page.finishing, page.quick) = (false, false);
            page.problem = None;
            page.save_at = Some(now.ticks + page.pause());
            page.write_soon(now);
        })
    }

    /// Someone has written `text` in a field that had `base`, and the page got another text
    /// meanwhile, such as while they composed a word. If the two exclude each other, this is a
    /// question for them, and nothing is saved before the answer.
    pub fn typed_apart(&mut self, note: &Id, base: Text, text: Text, now: Now) -> Out {
        self.with(note, now, |page, _| {
            let begun = || page.note.as_ref().map(Editing::new);
            let Some(own) = page.editing.take().or_else(begun) else {
                return;
            };
            page.editing = Some(own.with(Editing::over(base, text), joined));
            (page.finishing, page.quick) = (false, false);
            page.version += 1;
            page.problem = None;
            page.save_at = Some(now.ticks + page.pause());
            page.write_soon(now);
            page.weigh();
        })
    }

    /// Whether the keyboard is in the middle of a word that it composes. Until it is done with
    /// that, what is typed stays on this device, as a draft. Say it before the text, and also when
    /// that ends without another text.
    pub fn composes(&mut self, note: &Id, composing: bool, now: Now) -> Out {
        let page = self.pages.get(note);
        if page.is_none_or(|page| page.composing == composing) {
            return self.finish(Out::default(), now);
        }
        self.with(note, now, |page, _| {
            page.composing = composing;
            let at = now.ticks + page.pause();
            if let Some(save_at) = &mut page.save_at {
                // Whoever is done with the note doesn't wait.
                *save_at = if composing && !page.finishing {
                    at
                } else {
                    at.min(*save_at)
                };
            }
        })
    }

    /// Someone doesn't want to wait for the pause.
    pub fn save(&mut self, note: &Id, now: Now) -> Out {
        self.with(note, now, |page, _| {
            page.problem = None;
            page.save_at = Some(now.ticks);
        })
    }

    /// Someone is done with writing. It is saved now, and [`Page::is_writing`] ends.
    pub fn end_writing(&mut self, note: &Id, now: Now) -> Out {
        self.with(note, now, |page, _| page.leave(now))
    }

    /// Throws away what isn't saved, if it still is what the person has `seen` ([`Page::seen`]) when
    /// they were asked. If an earlier start left another text, that one is here then.
    pub fn discard(&mut self, note: &Id, seen: Seen, now: Now) -> Out {
        self.sure(note, seen, now, |page, now| page.give_up(now))
    }

    /// An earlier start left another text ([`Page::has_earlier`]), and the person has seen both and
    /// was asked. The one that is written here is saved, and the earlier one is gone.
    pub fn keep_this(&mut self, note: &Id, seen: Seen, now: Now) -> Out {
        self.sure(note, seen, now, |page, now| {
            page.choose(now, |editing, _| editing.keep_this());
        })
    }

    /// The same, but the earlier text goes on, and what is written here is gone.
    pub fn take_earlier(&mut self, note: &Id, seen: Seen, now: Now) -> Out {
        self.sure(note, seen, now, |page, now| {
            page.choose(now, Editing::take_earlier);
        })
    }

    /// Does something that can't be undone, after a yes. If the question was about other texts,
    /// because someone has written on since or has decided already, such as in another window,
    /// nothing happens but that they hear of it.
    fn sure(&mut self, note: &Id, seen: Seen, now: Now, does: impl FnOnce(&mut Page, Now)) -> Out {
        let id = note.clone();
        self.with(note, now, |page, out| {
            if page.seen() == seen {
                does(page, now);
            } else {
                out.tell(id, seen::CHANGED);
            }
        })
    }

    /// Somebody else changed the same part, and what is written here takes its place. Theirs
    /// stays in the history.
    pub fn keep_mine(&mut self, note: &Id, now: Now) -> Out {
        self.with(note, now, |page, _| {
            if let (Some(editing), Some(note)) = (&mut page.editing, &page.note) {
                editing.accept(note);
                page.weigh();
                page.problem = None;
                page.save_at = Some(now.ticks);
                page.write_now(now);
            }
        })
    }

    /// The same, and theirs stays. What was written here is gone, so show it before, and ask.
    pub fn take_theirs(&mut self, note: &Id, seen: Seen, now: Now) -> Out {
        self.sure(note, seen, now, |page, now| {
            if !page.contested || page.has_earlier() {
                return;
            }
            let writing = page.is_writing();
            page.drop_words(now);
            if writing {
                page.editing = page.note.as_ref().map(Editing::new);
            }
        })
    }

    /// Ticks a box in the text that is shown, or clears it.
    pub fn tick_box(&mut self, note: &Id, tick: Tick, now: Now) -> Out {
        if let Err(why) = self.may(Doing::Edit, now) {
            return self.refuse(note, why, now);
        }
        let id = note.clone();
        self.with(note, now, |page, out| {
            let Some(body) = ticked(page.body(), tick) else {
                return out.tell(id, words::CHANGED);
            };
            if page.editing.is_none() {
                page.editing = page.note.as_ref().map(Editing::new);
                (page.finishing, page.quick) = (true, true);
            }
            if page.editing.is_some() {
                page.takes(|text| text.body = body);
                page.save_at = Some(now.ticks);
                page.write_soon(now);
            }
        })
    }

    /// Makes a new note of what someone wrote here, such as after somebody deleted this one.
    /// [`Say::Created`] says which. Here it is discarded then.
    pub fn as_new(&mut self, note: &Id, now: Now) -> Out {
        if let Err(why) = self.now_may(Doing::Create, now) {
            return self.refuse(note, why, now);
        }
        let mut out = Out::default();
        let twice = |acting: &Acting| matches!(acting, Acting::New(from, _) if from == note);
        let Some(page) = self.pages.get(note) else {
            return self.finish(out, now);
        };
        if page.is_unsaved() && !self.acts.values().any(twice) {
            if page.title().trim().is_empty() {
                return self.refuse(note, words::UNNAMED.into(), now);
            }
            let summary = page.note.as_ref().map(|note| &note.summary);
            let folder = summary.and_then(|summary| summary.folder.clone());
            let tags = summary.map(|summary| summary.tags.clone());
            let shelves = self.shelves.as_ref();
            let there = |id: &Id| shelves.is_some_and(|shelves| shelves.folder(id).is_some());
            let known = |id: &Id| self.places().tags.iter().any(|(tag, _)| tag.id == *id);
            let tags = tags.unwrap_or_default().into_iter().filter(known);
            let command = CreateNote {
                title: page.title().to_owned(),
                body: page.body().to_owned(),
                folder: folder.filter(there),
                tags: tags.collect(),
            };
            let text = Text {
                title: command.title.clone(),
                body: command.body.clone(),
            };
            self.start(Acting::New(note.clone(), text), command, &mut out);
        }
        self.finish(out, now)
    }

    pub(crate) fn go_all(&mut self, now: Now, out: &mut Out) {
        for note in self.pages.keys().cloned().collect::<Vec<_>>() {
            self.go(&note, now, out);
        }
    }

    /// Does whatever is due for a note. It can be called at any time.
    pub(crate) fn go(&mut self, note: &Id, now: Now, out: &mut Out) {
        self.write(note, now, out);
        self.load(note, now, out);
        self.send_words(note, now, out);
        let Some(page) = self.pages.get_mut(note) else {
            return;
        };
        if page.is_unsaved() || page.sending.is_some() {
            return;
        }
        if page.finishing {
            page.editing = None;
            (page.finishing, page.quick) = (false, false);
            out.say(Say::Note(note.clone()));
        }
        if page.views == 0 && page.is_written_down() {
            self.pages.remove(note);
        }
    }

    fn write(&mut self, note: &Id, now: Now, out: &mut Out) {
        let knows = self.taken.contains(note);
        let Some(page) = self.pages.get_mut(note) else {
            return;
        };
        if page.write_at.is_none_or(|at| at > now.ticks) {
            return;
        }
        page.write_at = None;
        page.mark += 1;
        page.kept = None;
        let text = page.editing.as_ref().map(Editing::stored);
        out.keep(Work::Draft {
            note: note.clone(),
            text: text.unwrap_or_default(),
            mark: page.mark,
            knows,
        });
    }

    /// Asks for the note, or its history, if something newer than what is here can be there.
    fn load(&mut self, note: &Id, now: Now, out: &mut Out) {
        let newest = self.summary(note).map(|summary| summary.revision);
        let online = self.online;
        let Some(page) = self.pages.get_mut(note) else {
            return;
        };
        if page.load_at.is_some_and(|at| at <= now.ticks) {
            page.load_at = None;
        }
        let own = page.note.as_ref().map(|note| note.summary.revision);
        let doubts = page.stale || page.is_unsure();
        let behind = doubts || own.is_none_or(|own| newest.is_some_and(|new| new > own));
        let free = !page.loading && page.sending.is_none() && page.load_at.is_none();
        let needed = page.views > 0 || page.is_unsaved();
        let asks = online && needed && behind && free && !page.gone;
        if asks {
            page.loading = true;
        }
        let there = online && !page.gone;
        let history = page.history.as_mut().filter(|_| there);
        let looks = history.is_some_and(|history| history.leaves(own));
        if asks {
            let question = GetNote { note: note.clone() };
            self.ask(Asked::Note(note.clone()), question, out);
        }
        if looks {
            let question = NoteHistory { note: note.clone() };
            self.ask(Asked::History(note.clone()), question, out);
        }
    }

    /// Saves what was typed, once that is due and possible.
    fn send_words(&mut self, note: &Id, now: Now, out: &mut Out) {
        let allowed = self.online && self.may(Doing::Edit, now).is_ok();
        let Some(page) = self.pages.get_mut(note) else {
            return;
        };
        let due = page.save_at.is_some_and(|at| at <= now.ticks);
        if !(due && allowed && page.is_ready()) {
            return;
        }
        page.save_at = None;
        page.problem = None;
        out.say(Say::Note(note.clone()));
        match page.next() {
            Some(Next::Send(update)) if page.too_long().is_none() => {
                if let Some(editing) = &mut page.editing {
                    editing.sends(&update);
                }
                page.sending = Some((*update).clone());
                self.start(Acting::Save(note.clone()), *update, out);
            }
            Some(Next::Nothing) => {
                // Somebody else wrote the same.
                if let (Some(editing), Some(note)) = (&mut page.editing, &page.note) {
                    editing.accept(note);
                    editing.text = editing.base.clone();
                }
                page.write_now(now);
                self.write(note, now, out);
            }
            Some(Next::Contested) => page.contested = true,
            // The next letter tries again.
            Some(Next::Send(_) | Next::Unnamed) | None => {}
        }
    }

    /// The note, as the server has it now.
    pub(crate) fn arrived(
        &mut self,
        id: &Id,
        answer: Result<Note, Failure>,
        now: Now,
        out: &mut Out,
    ) {
        let newest = self.summary(id).map(|summary| summary.revision);
        let Some(page) = self.pages.get_mut(id) else {
            return;
        };
        page.loading = false;
        out.say(Say::Note(id.clone()));
        let note = match answer {
            Ok(note) => note,
            Err(error) if error.code == Code::NotFound => {
                (page.gone, page.stale) = (true, false);
                return;
            }
            Err(error) => {
                let again = pause(&error);
                let again = if may_pass(error.code) {
                    again
                } else {
                    again.max(SELDOM_MS)
                };
                page.load_at = Some(now.ticks + again);
                page.missing = Some(error.message);
                return;
            }
        };
        (page.stale, page.missing, page.recalled) = (false, None, false);
        if newest.is_some_and(|newest| newest > note.summary.revision) {
            // The library was faster. Another moment helps.
            page.load_at = Some(now.ticks + 1000);
        }
        // Something was saved while the answer was on its way.
        let older = |own: &Note| own.summary.revision > note.summary.revision;
        if page.note.as_ref().is_some_and(older) {
            page.is_sure();
            return;
        }
        let same = |own: &Note| Text::of(own) == Text::of(&note);
        let moved = match &mut page.editing {
            Some(editing) => editing.follow(&note),
            None => !page.note.as_ref().is_some_and(same),
        };
        page.version += u64::from(moved);
        if !note.summary.damaged {
            out.keep(Work::Body(Box::new(note.clone())));
        }
        page.note = Some(note);
        page.is_sure();
        page.weigh();
        if page.quick && page.contested {
            page.drop_words(now);
            out.tell(id.clone(), words::CHANGED);
        } else if page.is_unsaved() || page.kept.is_some() {
            // The draft says what it began from, and that can be something else now.
            page.write_soon(now);
        }
        page.compare_again();
    }

    /// The server's answer to what was typed.
    pub(crate) fn saved(&mut self, id: &Id, result: Result<i64, Failure>, now: Now, out: &mut Out) {
        let me = self.me.clone();
        let Some(page) = self.pages.get_mut(id) else {
            return;
        };
        let Some(sent) = page.sending.take() else {
            return;
        };
        out.say(Say::Note(id.clone()));
        let error = match result {
            Ok(revision) => {
                page.tries = 0;
                if let Some(editing) = &mut page.editing {
                    editing.saved(&sent);
                }
                if let Some(note) = &mut page.note {
                    let mut next = applied(note, &sent, revision);
                    let summary = &mut next.summary;
                    summary.title = summary.title.trim().to_owned();
                    (summary.last_editor, summary.updated_at) = (me, now.server);
                    out.keep(Work::Body(Box::new(next.clone())));
                    *note = next;
                }
                if page.is_unsaved() {
                    // It was typed since, and has its own pause.
                    let at = now.ticks + page.pause();
                    page.save_at.get_or_insert(at);
                }
                page.write_now(now);
                page.weigh();
                page.compare_again();
                return;
            }
            Err(error) => error,
        };
        if let Some(editing) = &mut page.editing {
            if error.code == Code::Unavailable && editing.is_newer() {
                // It can have got there all the same. The note is asked for.
                page.load_at = None;
            } else if error.code != Code::Conflict {
                editing.refused();
            }
        }
        match error.code {
            Code::Conflict if page.tries < TRIES => {
                page.tries += 1;
                (page.stale, page.load_at) = (true, None);
                page.save_at.get_or_insert(now.ticks);
            }
            Code::Conflict => {
                (page.tries, page.stale) = (0, true);
                page.problem = Some(words::TOO_BUSY.into());
            }
            // Asking for it says for certain.
            Code::NotFound => {
                (page.stale, page.load_at) = (true, None);
                page.problem = Some(error.message);
            }
            code => {
                if may_pass(code) {
                    page.save_at = Some(now.ticks + pause(&error));
                }
                page.problem = Some(error.message);
            }
        }
    }

    pub(crate) fn drafted(&mut self, note: &Id, mark: u64, kept: bool, now: Now, out: &mut Out) {
        if let Some(page) = self.pages.get_mut(note).filter(|page| page.mark == mark) {
            page.kept = Some(kept);
            let is_new = !std::mem::replace(&mut page.failed, !kept);
            if !kept {
                page.write_at.get_or_insert(now.ticks + AGAIN_MS);
            }
            out.say(Say::Note(note.clone()));
            // A view of it says so by itself.
            if is_new && page.is_undeleted() && page.views == 0 {
                out.tell(note.clone(), words::UNDELETED);
            }
        }
    }

    fn refuse(&mut self, note: &Id, why: String, now: Now) -> Out {
        let mut out = Out::default();
        let note = note.clone();
        out.say(Say::Tell { note, why });
        self.finish(out, now)
    }

    /// Something was changed that the page doesn't show yet.
    pub(crate) fn outdated(&mut self, note: &Id) {
        if let Some(page) = self.pages.get_mut(note) {
            (page.stale, page.load_at) = (true, None);
        }
    }

    /// Sends a change, and remembers what it is for.
    pub(crate) fn start(
        &mut self,
        acting: Acting,
        command: impl Into<crate::Act>,
        out: &mut Out,
    ) -> u64 {
        let act = self.number();
        self.resume(act, acting, command, out);
        act
    }

    pub(crate) fn resume(
        &mut self,
        act: u64,
        acting: Acting,
        command: impl Into<crate::Act>,
        out: &mut Out,
    ) {
        self.acts.insert(act, acting);
        let act_on = Box::new(command.into());
        out.wants.push(Want::Change { act, act_on });
    }
}

impl Page {
    /// Nobody writes in it any more, so nothing has to wait.
    fn leave(&mut self, now: Now) {
        if self.editing.is_none() {
            return;
        }
        self.finishing = true;
        self.composing = false;
        if self.is_unsaved() {
            self.save_at = Some(now.ticks);
        }
        // Also what they took back: the device can still have it.
        if self.write_at.is_some() {
            self.write_now(now);
        }
    }
}
