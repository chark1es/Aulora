//! What someone is writing in one place. It is stored with every change.
use crate::{
    Shell, Storage,
    rescue::{self, clear_draft, clear_sent},
};
use aulora_storage::DraftSave;
use aulora_web_client::Link;
use leptos::prelude::*;

/// How long something waits for the disk before it doesn't leave.
const SETTLE_MS: u32 = 5_000;
/// Beside a form that wasn't sent, because [`settled`] said no.
pub const UNSTORED: &str = "This browser can’t store this right now, so it wasn’t sent. What you \
                            wrote is still here. Try again in a moment.";

#[derive(Clone, Copy)]
pub struct Draft {
    shell: Shell,
    pub text: RwSignal<String>,
    stream: StoredValue<String>,
    /// Which place in the stream, such as one thread of a channel. It can be
    /// empty.
    slot: StoredValue<String>,
    revision: StoredValue<u64>,
    /// What is stored can't be read, because this browser was without the server for too
    /// long. Nothing may take its place until it was read.
    unread: StoredValue<bool>,
    /// What was typed is only here. It would be lost with its view.
    unkept: RwSignal<bool>,
}

impl Draft {
    pub fn new(shell: Shell, stream: String, slot: String) -> Self {
        let draft = Self {
            shell,
            text: RwSignal::new(String::new()),
            stream: StoredValue::new(stream),
            slot: StoredValue::new(slot),
            revision: StoredValue::new(0),
            unread: StoredValue::new(true),
            unkept: RwSignal::new(false),
        };
        shell.protect(draft.unkept.into());
        draft.read();
        Effect::new(move |_| {
            draft.save(&draft.text.get());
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

    /// Takes what is stored, once. What was typed meanwhile stays behind it.
    fn read(&self) {
        if !self.unread.get_value() {
            return;
        }
        let (stream, slot) = (self.stream.get_value(), self.slot.get_value());
        let saved = self
            .shell
            .local()
            .map(|local| local.with(|store| store.draft(&stream, &slot)));
        let Some(Ok(saved)) = saved else { return };
        self.unread.set_value(false);
        self.revision.set_value(saved.revision);
        if saved.text.is_empty() {
            return;
        }
        let typed = self.text.get_untracked();
        self.text.set(if typed.trim().is_empty() {
            saved.text
        } else {
            format!("{}\n\n{typed}", saved.text)
        });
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
        if self.unread.get_value() {
            return text.is_empty();
        }
        let (stream, slot) = (self.stream.get_value(), self.slot.get_value());
        let write = |base| local.with(|store| store.save_draft(&stream, &slot, base, text));
        let saved = match write(self.revision.get_value()) {
            // Another composer of the same place saved first. The one that is
            // being typed in wins.
            Ok(DraftSave::Conflict(other)) => write(other.revision),
            saved => saved,
        };
        let Ok(DraftSave::Saved(revision)) = saved else {
            return text.is_empty();
        };
        self.revision.set_value(revision);
        true
    }

    /// Stores the text as it is now, for words that somebody else gives up right after this. Says
    /// whether they may: not if the store can't be read yet. Without a store nobody keeps more.
    pub fn keep(&self) -> bool {
        self.save(&self.text.get_untracked());
        self.shell.local().is_none() || !self.unread.get_value()
    }

    /// Stores the text as it is now, and waits until this browser has it. Call it before
    /// something leaves that must not be sent twice after the page was closed, and don't send it if
    /// this is false: say [`UNSTORED`].
    pub async fn stored(self) -> bool {
        let is_kept = self.save(&self.text.get_untracked());
        let shell = self.shell;
        settled(shell).await && (is_kept || is_memory(shell))
    }

    /// Forgets the text as it is now, for a view that can be gone by then. Another text stays.
    pub fn forgets(&self) -> impl FnOnce() + use<> {
        let (shell, text) = (self.shell, self.text.get_untracked());
        let (stream, slot) = (self.stream.get_value(), self.slot.get_value());
        move || {
            if let Some(local) = shell.local() {
                local.with(|store| clear_sent(store, &stream, &slot, &text));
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

/// Waits until this browser has everything that was written. False if it can't store it now, as
/// with a full disk. A page without any store never has more than it has now, so it doesn't wait.
pub async fn settled(shell: Shell) -> bool {
    if is_memory(shell) {
        return true;
    }
    match shell.local() {
        Some(local) => local.settle(SETTLE_MS).await,
        None => false,
    }
}

/// Another text for something that was sent already. It is a draft for as long as it differs,
/// so it is still there after a reload.
#[derive(Clone, Copy)]
pub struct Rewrite {
    draft: Draft,
    pub text: RwSignal<String>,
    /// It is from an earlier time.
    pub is_restored: bool,
    /// Whether it is another text than the server has, or than it will have in a moment.
    pub is_changed: Memo<bool>,
    before: RwSignal<String>,
    /// What is on its way.
    sent: RwSignal<Option<String>>,
}

/// A [`Rewrite`] on its way to the server. If it isn't saved, drop this.
#[must_use]
pub struct Sending {
    rewrite: Rewrite,
    text: String,
    shell: Shell,
    stream: String,
    slot: String,
}

impl Rewrite {
    /// `before` is the text as it was sent. Call it once in a view.
    pub fn new(draft: Draft, before: String) -> Self {
        let left = draft.text.get_untracked();
        let is_restored = !left.is_empty() && left != before;
        let text = RwSignal::new(if is_restored { left } else { before.clone() });
        let (before, sent) = (RwSignal::new(before), RwSignal::new(None::<String>));
        let is_changed = Memo::new(move |_| {
            text.with(|text| {
                let is_other = |sent: &Option<String>| sent.as_ref().is_some_and(|it| it != text);
                before.with(|before| text != before) || sent.with(is_other)
            })
        });
        Effect::new(move |_| {
            let kept = if is_changed.get() {
                text.get()
            } else {
                String::new()
            };
            if draft.text.with_untracked(|text| *text != kept) {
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

    /// Back to what the server has.
    pub fn discard(self) {
        self.text.set(self.before.get_untracked());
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
        let text = self.text.get_untracked();
        self.sent.set(Some(text.clone()));
        Sending {
            rewrite: self,
            text,
            shell: self.draft.shell,
            stream: self.draft.stream.get_value(),
            slot: self.draft.slot.get_value(),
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
        let rewrite = self.rewrite;
        let Some(now) = rewrite.text.try_get_untracked() else {
            if let Some(local) = self.shell.local() {
                local.with(|store| clear_sent(store, &self.stream, &self.slot, &self.text));
            }
            return false;
        };
        rewrite.before.set(self.text.clone());
        let is_all = now == self.text;
        if is_all {
            rewrite.forget();
        }
        is_all
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.rewrite.sent.try_set(None);
    }
}
