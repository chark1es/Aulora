//! What someone is writing in one place. It is stored with every change.
use crate::{
    Shell, Storage,
    rescue::{self, Rescued, clear_draft, clear_sent},
};
use aulora_api::Id;
use aulora_storage::{DraftSave, Error};
use aulora_web_client::Link;
use aulora_web_storage::Local;
use leptos::prelude::*;
use std::rc::Rc;

/// What somebody wrote in a view that is gone, and that couldn't be stored. It waits for the
/// store, or for that view.
pub(crate) struct Left {
    user: Id,
    stream: String,
    slot: String,
    text: String,
    revision: u64,
    unread: bool,
}

impl Left {
    /// # Errors
    ///
    /// The store can't take it. After [`Error::Denied`] it never will.
    fn store(&self, local: &Local) -> Result<(), Error> {
        let (stream, slot) = (self.stream.as_str(), self.slot.as_str());
        let (text, base) = if self.unread {
            let saved = local.with(|store| store.draft(stream, slot))?;
            (joined(saved.text, &self.text), saved.revision)
        } else {
            (self.text.clone(), self.revision)
        };
        write(local, stream, slot, base, &text).map(drop)
    }

    /// The words, for copying. Not those of a form, which nobody could read.
    fn rescue(self) -> Option<Rescued> {
        let is_form = !self.stream.starts_with("chat:") && self.text.starts_with('{');
        (!is_form && !self.text.trim().is_empty()).then_some(Rescued {
            place: String::new(),
            text: self.text,
        })
    }
}

/// What was typed while nobody could read the draft stands below it.
fn joined(saved: String, typed: &str) -> String {
    if typed.trim().is_empty() {
        saved
    } else if saved.is_empty() {
        typed.to_owned()
    } else {
        format!("{saved}\n\n{typed}")
    }
}

/// Stores a draft over the one with this revision, and says which it has then.
fn write(local: &Local, stream: &str, slot: &str, base: u64, text: &str) -> Result<u64, Error> {
    let write = |base| local.with(|store| store.save_draft(stream, slot, base, text));
    let saved = match write(base)? {
        // Another composer of the same place saved first. The one that is
        // being typed in wins.
        DraftSave::Conflict(other) => write(other.revision)?,
        saved => saved,
    };
    match saved {
        DraftSave::Saved(revision) => Ok(revision),
        DraftSave::Conflict(_) => Err(Error::Stale),
    }
}

/// Words that the server has now, and where they were a draft. Another view of the same place can
/// be open by then, with the same words in its field.
#[derive(Default)]
pub(crate) struct Arrived {
    /// Grows with each, so that a new view doesn't take an old one for its own.
    count: u32,
    stream: String,
    slot: String,
    text: String,
}

impl Arrived {
    pub(crate) fn clear(&mut self) {
        self.count += 1;
        self.text.clear();
    }
}

impl Shell {
    /// The server has these words, and the view that they were written in is gone.
    fn forget_sent(&self, stream: String, slot: String, text: String) {
        if let Some(local) = self.local() {
            local.with(|store| clear_sent(store, &stream, &slot, &text));
        }
        let is_it = |own: &Left| own.stream == stream && own.slot == slot && own.text == text;
        self.left.update_value(|all| all.retain(|own| !is_it(own)));
        self.arrived.update(|last| {
            *last = Arrived {
                count: last.count + 1,
                stream,
                slot,
                text,
            };
        });
    }

    fn keep_left(&self, left: Left) {
        // The views of whoever has signed out end after that.
        if self
            .user()
            .with_untracked(|user| user.as_ref() != Some(&left.user))
        {
            return;
        }
        self.left.update_value(|all| all.push(left));
        self.put_back();
    }

    /// Stores what can be stored by now.
    pub(crate) fn put_back(&self) {
        let Some(local) = self.local() else { return };
        let all = self.left.try_update_value(std::mem::take);
        let (mut waits, mut words) = (vec![], vec![]);
        for left in all.into_iter().flatten() {
            match left.store(&local) {
                Ok(()) => {}
                Err(Error::Denied) => words.extend(left.rescue()),
                Err(_) => waits.push(left),
            }
        }
        self.left.update_value(|all| all.append(&mut waits));
        self.show_rescued(words);
    }

    /// Takes the words of the places that are gone.
    pub(crate) fn rescue_left(&self, is_gone: impl Fn(&str, &str) -> bool) -> Vec<Rescued> {
        let gone = self.left.try_update_value(|all| {
            let (gone, others): (Vec<Left>, Vec<Left>) = std::mem::take(all)
                .into_iter()
                .partition(|left| is_gone(&left.stream, &left.slot));
            *all = others;
            gone
        });
        let gone = gone.into_iter().flatten();
        gone.filter_map(Left::rescue).collect()
    }

    fn take_left(&self, stream: &str, slot: &str) -> Option<Left> {
        let found = self.left.try_update_value(|all| {
            let own = |left: &Left| left.stream == stream && left.slot == slot;
            Some(all.remove(all.iter().position(own)?))
        });
        found.flatten()
    }
}

const DAMAGED: &str = "Something that you had written here and not sent is damaged in this browser. It \
                       can't be read any more, so it is lost.";
/// How long something waits for the disk before somebody hears of that.
const SETTLE_MS: u32 = 5_000;
/// Beside a form that wasn't sent, because the store didn't take it. So nothing of it is there after
/// the next start either.
pub const UNSTORED: &str = "This browser can’t store this right now, so it wasn’t sent. What you \
                             wrote is still here. Try again in a moment.";

/// While something waits for the disk. Nobody can say then whether the next start finds it, so nobody
/// says that it wasn't sent.
pub const UNSETTLED: &str = "This browser can’t store this right now, so it hasn’t left yet. It leaves by itself \
                             once that works. Keep this page open until then.";

/// Something that the store has taken, on its way to the disk. It must not leave for the server
/// before it is there, or a page that ends now sends it a second time.
pub struct Storing {
    /// Nothing for a page that keeps nothing.
    local: Option<Local>,
    change: u64,
}

impl Storing {
    /// Everything that was written up to now. Nothing if the store isn't open.
    pub fn now(shell: Shell) -> Option<Self> {
        let local = shell.local();
        (local.is_some() || is_memory(shell)).then(|| Self {
            change: local.as_ref().map_or(0, Local::latest),
            local,
        })
    }

    /// Whether it is stored within a few seconds. If not, say [`UNSETTLED`] and wait with
    /// [`Storing::ends`].
    pub async fn is_quick(&self) -> bool {
        match &self.local {
            Some(local) => local.stores(self.change, Some(SETTLE_MS)).await,
            None => true,
        }
    }

    /// Waits until it is stored, however long that takes.
    pub async fn ends(&self) {
        if let Some(local) = &self.local {
            local.stores(self.change, None).await;
        }
    }
}

#[derive(Clone, Copy)]
pub struct Draft {
    shell: Shell,
    /// Whose it is.
    user: StoredValue<Option<Id>>,
    pub text: RwSignal<String>,
    stream: StoredValue<String>,
    /// Which place in the stream, such as one thread of a channel. It can be
    /// empty.
    slot: StoredValue<String>,
    revision: StoredValue<u64>,
    /// What is stored can't be read, because this browser was without the server for too
    /// long. Nothing may take its place until it was read.
    unread: RwSignal<bool>,
    /// What was typed is only here, and isn't stored.
    unkept: RwSignal<bool>,
    /// The text that went elsewhere with [`Draft::moves`]. It isn't a draft any more, although it is
    /// still in the field.
    taken: StoredValue<Option<String>>,
    /// Brings this and the form of [`Draft::keeps`] together.
    form: StoredValue<Option<Rc<dyn Fn()>>, LocalStorage>,
}

impl Draft {
    pub fn new(shell: Shell, stream: String, slot: String) -> Self {
        // Of a view that was here before, and that nobody could store.
        let left = shell.take_left(&stream, &slot);
        let unread = left.as_ref().is_none_or(|left| left.unread);
        let revision = left.as_ref().map_or(0, |left| left.revision);
        let draft = Self {
            shell,
            user: StoredValue::new(shell.user().get_untracked()),
            text: RwSignal::new(left.map_or_else(String::new, |left| left.text)),
            stream: StoredValue::new(stream),
            slot: StoredValue::new(slot),
            revision: StoredValue::new(revision),
            unread: RwSignal::new(unread),
            unkept: RwSignal::new(false),
            taken: StoredValue::new(None),
            form: StoredValue::new_local(None),
        };
        on_cleanup(move || draft.leave());
        shell.protect(draft.unkept.into());
        draft.read();
        Effect::new(move |_| {
            draft.save(&draft.text.get());
        });
        let before = shell.arrived.with_untracked(|last| last.count);
        Effect::new(move |_| {
            let is_own = shell.arrived.with(|last| {
                last.count != before
                    && !last.text.is_empty()
                    && draft.stream.with_value(|own| *own == last.stream)
                    && draft.slot.with_value(|own| *own == last.slot)
                    && draft.text.with_untracked(|text| *text == last.text)
            });
            if is_own {
                draft.text.set(String::new());
            }
        });
        let link = shell.link();
        // The server has let this account in again, so the store opens too. What was
        // typed before that wasn't stored.
        Effect::new(move |before: Option<Link>| {
            let now = link.get();
            if now == Link::Online && before.is_some_and(|before| before != now) {
                draft.read();
                draft.save(&draft.text.get_untracked());
            }
            now
        });
        draft
    }

    /// Says where this is, for the time when nobody can open that place any more: see
    /// [`Shell::purge`]. Without it, only the words of a channel come back. `field` is the one
    /// with the words, if the text is JSON.
    #[must_use]
    pub fn named(self, place: Signal<Option<String>>, field: Option<&'static str>) -> Self {
        let is_written = Memo::new(move |_| self.text.with(|text| !text.is_empty()));
        Effect::new(move |_| {
            let place = place.get().map(|place| (place, field.map(str::to_owned)));
            // Without its place it is on its way out, and keeps the name that it has.
            if is_written.get() && place.is_none() {
                return;
            }
            let place = place.filter(|_| is_written.get());
            let Some(local) = self.shell.local() else {
                return;
            };
            let (stream, slot) = (self.stream.get_value(), self.slot.get_value());
            local.with(|store| rescue::name(store, &stream, &slot, place));
        });
        self
    }

    /// Keeps a form here, as JSON. `own` is what there is to keep of it, or nothing.
    ///
    /// This browser can say late what it has: not before the server has let this account in again,
    /// after a long time without it. So don't read the text once and write over it. `takes` gets
    /// whatever stands here and isn't from this form, also what there is at once. If those are
    /// several, the newest comes first, and each next one is older than what the form has by then.
    /// It has to put that together with the form, and from then on `own` counts. It gets an empty
    /// text once the server has what is here: see [`Draft::forgets`].
    pub fn keeps(self, own: impl Fn() -> String + 'static, takes: impl Fn(&str) + 'static) {
        let last = StoredValue::new(String::new());
        let keep = move || {
            let text = self.text.get();
            let before = last.get_value();
            if text != before {
                // `takes` can write the form down by itself, and has this already then.
                last.set_value(text.clone());
                let late = text.strip_suffix(before.as_str()).unwrap_or(&text);
                // What was typed while nobody could read the rest stands below it, after a gap that
                // no JSON has.
                let parts = late.rsplit("\n\n").filter(|part| !part.is_empty());
                untrack(|| match text.as_str() {
                    "" => takes(""),
                    _ => parts.for_each(&takes),
                });
            }
            let now = own();
            last.set_value(now.clone());
            if self.text.with_untracked(|text| *text != now) {
                self.text.set(now);
            }
        };
        let keep: Rc<dyn Fn()> = Rc::new(keep);
        self.form.set_value(Some(keep.clone()));
        self.keeps_now();
        Effect::new(move |_| keep());
    }

    /// Writes down at once what the form of [`Draft::keeps`] has, which happens a moment after a
    /// change otherwise. Call it before [`Draft::stores`].
    pub fn keeps_now(self) {
        if let Some(keep) = self.form.try_get_value().flatten() {
            untrack(|| keep());
        }
    }

    /// Nothing is kept here any more, for a view that closes now.
    pub fn clear(self) {
        self.text.set(String::new());
        self.keep();
    }

    /// Takes what is stored, once. What was typed meanwhile stays behind it.
    fn read(&self) {
        if !self.unread.get_untracked() {
            return;
        }
        let (stream, slot) = (self.stream.get_value(), self.slot.get_value());
        let Some(local) = self.shell.local() else {
            return;
        };
        let read = || local.with(|store| store.draft(&stream, &slot));
        let mut saved = read();
        if matches!(saved, Err(Error::Damaged(_)))
            && local
                .with(|store| store.give_up_draft(&stream, &slot))
                .is_ok()
        {
            // Nothing new could be stored in its place before.
            self.shell.tell(DAMAGED);
            saved = read();
        }
        let Ok(saved) = saved else { return };
        self.revision.set_value(saved.revision);
        if !saved.text.is_empty() {
            self.text
                .set(joined(saved.text, &self.text.get_untracked()));
            // Let a form take what was stored before anything sees the store as read.
            self.keeps_now();
        }
        self.unread.set(false);
    }

    /// Its view goes. What is only in there stays with the shell.
    fn leave(&self) {
        if self.unkept.try_get_untracked() != Some(true) {
            return;
        }
        let user = self.user.try_get_value().flatten();
        let text = self.text.try_get_untracked();
        let text = text.filter(|text| !text.is_empty());
        if let (Some(user), Some(text)) = (user, text) {
            self.shell.keep_left(Left {
                user,
                stream: self.stream.get_value(),
                slot: self.slot.get_value(),
                text,
                revision: self.revision.get_value(),
                unread: self.unread.get_untracked(),
            });
        }
    }

    /// Whether nothing is lost when this goes.
    fn save(&self, text: &str) -> bool {
        let is_kept = self.store(text);
        if self.unkept.try_get_untracked() == Some(is_kept) {
            self.unkept.set(!is_kept);
        }
        is_kept
    }

    fn store(&self, text: &str) -> bool {
        let Some(local) = self.shell.local() else {
            return text.is_empty();
        };
        if self
            .taken
            .with_value(|taken| taken.as_deref() == Some(text))
        {
            return true;
        }
        self.taken.set_value(None);
        if self.unread.get_untracked() {
            return text.is_empty();
        }
        let (stream, slot) = (self.stream.get_value(), self.slot.get_value());
        let Ok(revision) = write(&local, &stream, &slot, self.revision.get_value(), text) else {
            return text.is_empty();
        };
        self.revision.set_value(revision);
        true
    }

    /// Stores the text as it is now, for words that somebody else gives up right after this. Says
    /// whether they may: not if the store can't be read yet. Without a store nobody keeps more.
    pub fn keep(&self) -> bool {
        self.save(&self.text.get_untracked());
        self.shell.local().is_none() || !self.unread.get_untracked()
    }

    /// Whether this browser's store may still hold an earlier draft that hasn't been read yet.
    /// Tracks it.
    pub fn is_unread(&self) -> bool {
        self.shell.local().is_some() && self.unread.get()
    }

    /// Whether this browser has everything that was typed, so that [`Shell::purge`] can give it back.
    pub fn is_kept(&self) -> bool {
        self.unkept.try_get_untracked() != Some(true)
    }

    /// Stores the text as it is now. Call it before something leaves that must not be sent twice
    /// after the page was closed, and wait for what it returns. If the store doesn't take it, this
    /// is nothing: say [`UNSTORED`].
    pub fn stores(&self) -> Option<Storing> {
        let is_kept = self.save(&self.text.get_untracked());
        Storing::now(self.shell).filter(|_| is_kept || is_memory(self.shell))
    }

    /// Takes the text as it is now out of here, and writes `text` into another slot of the same
    /// stream, in one step. So a page that ends at any moment leaves it in one of the two, and never
    /// in both. The field still shows it. False if nothing changed.
    pub fn moves(&self, to: &str, text: &str) -> bool {
        let own = self.text.get_untracked();
        let Some(local) = self.shell.local().filter(|_| self.save(&own)) else {
            return false;
        };
        let (stream, slot) = (self.stream.get_value(), self.slot.get_value());
        let from = (stream.as_str(), slot.as_str(), self.revision.get_value());
        let moved = local.with(|store| store.set_aside(from, (stream.as_str(), to), text));
        if moved.is_ok() {
            self.taken.set_value(Some(own));
        }
        moved.is_ok()
    }

    /// Forgets the text as it is now, for a view that can be gone by then. Another text stays.
    pub fn forgets(&self) -> impl FnOnce() + use<> {
        let (shell, text) = (self.shell, self.text.get_untracked());
        let (stream, slot) = (self.stream.get_value(), self.slot.get_value());
        move || shell.forget_sent(stream, slot, text)
    }

    /// The same for a form. `is_sent` says of what is kept there by then whether the server has
    /// just that.
    pub fn forgets_form<F>(&self, is_sent: F) -> impl FnOnce() + use<F>
    where
        F: Fn(&str) -> bool,
    {
        let shell = self.shell;
        let (stream, slot) = (self.stream.get_value(), self.slot.get_value());
        move || {
            let there = shell
                .local()
                .and_then(|local| local.with(|store| store.draft(&stream, &slot)).ok());
            if let Some(there) = there.filter(|there| is_sent(&there.text)) {
                shell.forget_sent(stream, slot, there.text);
            }
        }
    }

    /// Names the saved text for the outbox, which clears it when it takes over.
    pub fn with_source<T>(&self, work: impl FnOnce((&str, u64)) -> T) -> T {
        self.slot
            .with_value(|slot| work((slot.as_str(), self.revision.get_value())))
    }
}

/// The page says already that nothing here outlives it.
fn is_memory(shell: Shell) -> bool {
    shell.storage().get_untracked() == Storage::MemoryOnly
}

/// Another text for something that was sent already. It is a draft for as long as it differs,
/// so it is still there after a reload.
///
/// Its view can close before the server answers, and another one of the same place can be open by
/// then. That one goes on with the same draft, and knows what is on its way.
#[derive(Clone, Copy)]
pub struct Rewrite {
    draft: Draft,
    pub text: RwSignal<String>,
    /// It is from an earlier time.
    pub is_restored: RwSignal<bool>,
    /// Whether it is another text than the server has, or than it will have in a moment.
    pub is_changed: Memo<bool>,
    /// What the server has, as far as this view knows. It is another one after each save.
    pub before: RwSignal<String>,
    /// What is on its way, also from a view of this place that is closed.
    pub sent: RwSignal<Option<String>>,
}

/// The part of a [`Rewrite`] that hears what becomes of a text from another view.
#[derive(Clone)]
pub(crate) struct Editor {
    id: u64,
    stream: String,
    slot: String,
    text: RwSignal<String>,
    is_restored: RwSignal<bool>,
    before: RwSignal<String>,
    sent: RwSignal<Option<String>>,
}

/// A [`Rewrite`] on its way to the server. If it isn't saved, drop this.
#[must_use]
pub struct Sending {
    rewrite: Rewrite,
    number: u32,
    text: String,
    shell: Shell,
    stream: String,
    slot: String,
}

impl Rewrite {
    /// `now` is the text as it was sent. Call it once in a view.
    pub fn new(draft: Draft, now: String) -> Self {
        let shell = draft.shell;
        let (stream, slot) = (draft.stream.get_value(), draft.slot.get_value());
        let left = draft.text.get_untracked();
        let begun = shell
            .rewrites
            .try_update_value(|all| all.begin(&stream, &slot, &left, &now))
            .expect("the shell lives as long as the page");
        let text = RwSignal::new(begun.text);
        let is_restored = RwSignal::new(begun.is_restored);
        let (before, sent) = (RwSignal::new(begun.before), RwSignal::new(begun.going));
        let id = shell.number();
        let editor = Editor {
            id,
            stream,
            slot,
            text,
            is_restored,
            before,
            sent,
        };
        shell.editors.update_value(|all| all.push(editor));
        on_cleanup(move || {
            shell
                .editors
                .try_update_value(|all| all.retain(|own| own.id != id));
        });
        let is_changed = Memo::new(move |_| {
            text.with(|text| {
                let is_other = |sent: &Option<String>| sent.as_ref().is_some_and(|it| it != text);
                before.with(|before| text != before) || sent.with(is_other)
            })
        });
        let last = StoredValue::new(draft.text.get_untracked());
        Effect::new(move |_| {
            let kept = if is_changed.get() {
                text.get()
            } else {
                String::new()
            };
            let there = draft.text.get();
            if there != last.get_value() && there != kept {
                last.set_value(there.clone());
                // Nothing stands there any more once the server has it.
                if !there.is_empty() {
                    // This browser says only now what it has, and what was typed since is below that.
                    is_restored.set(true);
                    text.set(there);
                }
                return;
            }
            last.set_value(kept.clone());
            if there != kept {
                draft.text.set(kept);
            }
        });
        // Without a store it is gone with the page.
        let storage = draft.shell.storage();
        let is_at_risk = move || is_changed.get() && storage.get() == Storage::MemoryOnly;
        draft.shell.protect(Signal::derive(is_at_risk));
        Self {
            draft,
            text,
            is_restored,
            is_changed,
            before,
            sent,
        }
    }

    /// Back to what the server has, or will have in a moment.
    pub fn discard(self) {
        let coming = self.sent.get_untracked();
        self.text
            .set(coming.unwrap_or_else(|| self.before.get_untracked()));
    }

    /// Gives it up for good, for a view that closes now.
    pub fn forget(self) {
        let Draft {
            shell,
            text,
            stream,
            slot,
            ..
        } = self.draft;
        if let Some(local) = shell.local() {
            let (stream, slot) = (stream.get_value(), slot.get_value());
            local.with(|store| clear_draft(store, &stream, &slot));
        }
        text.try_set(String::new());
    }

    /// The text as it is now leaves for the server. Call [`Sending::done`] once it has that.
    pub fn sends(self) -> Sending {
        let (shell, text) = (self.draft.shell, self.text.get_untracked());
        let (stream, slot) = (self.draft.stream.get_value(), self.draft.slot.get_value());
        let before = self.before.get_untracked();
        let number = shell
            .rewrites
            .try_update_value(|all| all.leaves(&stream, &slot, before, text.clone()));
        shell.tell_editors(&stream, &slot, None);
        Sending {
            rewrite: self,
            number: number.unwrap_or_default(),
            text,
            shell,
            stream,
            slot,
        }
    }
}

impl Shell {
    /// Something else is on its way for this place now, and perhaps the server has `saved`.
    fn tell_editors(&self, stream: &str, slot: &str, saved: Option<&str>) {
        let going = self.rewrites.with_value(|all| all.going(stream, slot));
        for editor in self.editors.with_value(Clone::clone) {
            if editor.stream != stream || editor.slot != slot {
                continue;
            }
            if let Some(saved) = saved {
                editor.before.try_set(saved.to_owned());
                // Nothing of an earlier view is left then.
                if editor.text.try_with_untracked(|text| text == saved) == Some(true) {
                    editor.is_restored.try_set(false);
                }
            }
            editor.sent.try_set(going.clone());
        }
    }
}

impl Sending {
    /// The server has it. Whatever was typed since stays, in its field and as a draft, and is a
    /// change of what was just saved.
    ///
    /// True if there is nothing like that, so that the view can close. It is false, too, if the
    /// view is gone by then: another one can be open in its place.
    pub fn done(self) -> bool {
        self.ends(true);
        let rewrite = self.rewrite;
        let Some(now) = rewrite.text.try_get_untracked() else {
            let (stream, slot) = (self.stream.clone(), self.slot.clone());
            self.shell.forget_sent(stream, slot, self.text.clone());
            return false;
        };
        let is_all = now == self.text;
        if is_all {
            rewrite.forget();
        }
        is_all
    }

    /// Only the first time.
    fn ends(&self, is_saved: bool) {
        let (number, rewrites) = (self.number, self.shell.rewrites);
        if rewrites.try_update_value(|all| all.ends(number, is_saved)) == Some(true) {
            let saved = is_saved.then_some(self.text.as_str());
            self.shell.tell_editors(&self.stream, &self.slot, saved);
        }
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.ends(false);
    }
}
