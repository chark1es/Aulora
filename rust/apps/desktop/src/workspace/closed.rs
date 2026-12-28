//! Which groups of the list someone closed: the same in all tabs and windows, and after a
//! restart.
use aulora_feature::Access;
use aulora_storage::Store;
use gpui::{App, Context, Entity};
use std::collections::BTreeSet;

/// Where the account's store has them.
const SLOT: &str = "chat.closed";

pub struct Closed {
    access: Access,
    /// By their keys.
    keys: BTreeSet<String>,
    /// Someone was faster than the store, and then what they did counts.
    changed: bool,
}

fn read(store: &Store, stream: &str) -> Option<(u64, String)> {
    let kept = store.draft(stream, SLOT).ok()?;
    Some((kept.revision, kept.text))
}

/// What is closed until someone decides about it: someone put away what is in there.
pub fn at_first() -> BTreeSet<String> {
    BTreeSet::from(["hidden".to_owned()])
}

impl Closed {
    /// The one of this account.
    pub fn of(access: &Access, cx: &mut App) -> Entity<Self> {
        let own = access.clone();
        access.share("chat.closed", cx, move |cx| Self::new(own, cx))
    }

    fn new(access: Access, cx: &mut Context<Self>) -> Self {
        let this = Self {
            access,
            keys: at_first(),
            changed: false,
        };
        if let Some(stream) = this.stream(cx) {
            let found = this.access.store(move |store| read(store, &stream), cx);
            cx.spawn(async move |this, cx| {
                let kept = found.await.flatten();
                let keys = kept.and_then(|(_, text)| serde_json::from_str(&text).ok());
                let _ = this.update(cx, |this, cx| {
                    if let Some(keys) = keys.filter(|_| !this.changed) {
                        this.keys = keys;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        this
    }

    fn stream(&self, cx: &App) -> Option<String> {
        let account = self.access.workspace(cx)?;
        Some(format!("user:{}", account.kept.user))
    }

    pub fn has(&self, key: &str) -> bool {
        self.keys.contains(key)
    }

    /// Closes an open group, and opens a closed one. `is_there` says which keys still mean
    /// something.
    pub fn turn(&mut self, key: &str, is_there: impl Fn(&str) -> bool, cx: &mut Context<Self>) {
        if !self.keys.remove(key) {
            self.keys.insert(key.to_owned());
        }
        self.keys.retain(|key| is_there(key));
        self.changed = true;
        cx.notify();
        let text = serde_json::to_string(&self.keys).ok();
        let Some((stream, text)) = self.stream(cx).zip(text) else {
            return;
        };
        let write = move |store: &mut Store| {
            // Without the store, this lasts until the app ends.
            if let Some((revision, _)) = read(store, &stream) {
                let _ = store.save_draft(&stream, SLOT, revision, &text);
            }
        };
        self.access.store(write, cx).detach();
    }
}
