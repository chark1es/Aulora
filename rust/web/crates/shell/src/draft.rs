//! What someone is writing in one place. It is stored with every change.
use crate::Shell;
use aulora_storage::DraftSave;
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
}

impl Draft {
    pub fn new(shell: Shell, stream: String, slot: String) -> Self {
        let saved = shell
            .local()
            .and_then(|local| local.with(|store| store.draft(&stream, &slot)).ok())
            .unwrap_or_default();
        let draft = Self {
            shell,
            text: RwSignal::new(saved.text),
            stream: StoredValue::new(stream),
            slot: StoredValue::new(slot),
            revision: StoredValue::new(saved.revision),
        };
        Effect::new(move |_| draft.save(&draft.text.get()));
        draft
    }

    fn save(&self, text: &str) {
        let Some(local) = self.shell.local() else {
            return;
        };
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
