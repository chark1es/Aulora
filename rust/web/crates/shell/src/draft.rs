//! What someone is writing in one place. It is stored with every change.
use crate::Shell;
use aulora_storage::DraftSave;
use aulora_web_client::Link;
use leptos::prelude::*;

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
        };
        draft.read();
        Effect::new(move |_| draft.save(&draft.text.get()));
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

    fn save(&self, text: &str) {
        let Some(local) = self.shell.local() else {
            return;
        };
        if self.unread.get_value() {
            return;
        }
        let (stream, slot) = (self.stream.get_value(), self.slot.get_value());
        let write = |base| local.with(|store| store.save_draft(&stream, &slot, base, text));
        let saved = match write(self.revision.get_value()) {
            // Another composer of the same place saved first. The one that is
            // being typed in wins.
            Ok(DraftSave::Conflict(other)) => write(other.revision),
            saved => saved,
        };
        if let Ok(DraftSave::Saved(revision)) = saved {
            self.revision.set_value(revision);
        }
    }

    /// Names the saved text for the outbox, which clears it when it takes over.
    pub fn with_source<T>(&self, work: impl FnOnce((&str, u64)) -> T) -> T {
        self.slot
            .with_value(|slot| work((slot.as_str(), self.revision.get_value())))
    }
}
