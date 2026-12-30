//! Which groups of the list someone closed: the same in all tabs and windows, and after a
//! restart.
use aulora_feature::Access;
use aulora_storage::{Error, Store};
use gpui::{App, Context, Entity, Task};
use std::{collections::BTreeSet, time::Duration};

/// Where the account's store has them.
pub const SLOT: &str = "chat.closed";
/// How long after a try to read them that failed there is another one.
const AGAIN: Duration = Duration::from_secs(5);

pub struct Closed {
    access: Access,
    /// By their keys.
    keys: BTreeSet<String>,
    /// What someone opened or closed before the store said what was closed, and then nothing is
    /// written there. Nothing once it has.
    early: Option<BTreeSet<String>>,
    /// This person has left the workspace before that, so what the store has is over.
    is_over: bool,
    again: Option<Task<()>>,
}

fn read(store: &Store, stream: &str) -> aulora_storage::Result<(u64, String)> {
    let kept = store.draft(stream, SLOT)?;
    Ok((kept.revision, kept.text))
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
            early: Some(BTreeSet::new()),
            is_over: false,
            again: None,
        };
        this.open(cx);
        this
    }

    /// Asks the store what was closed.
    fn open(&self, cx: &mut Context<Self>) {
        let Some(stream) = self.stream(cx) else {
            return;
        };
        let look = move |store: &mut Store| match read(store, &stream) {
            Ok((_, text)) => Some(text),
            // Waiting doesn't help.
            Err(Error::Damaged(_)) => Some(String::new()),
            Err(_) => None,
        };
        let found = self.access.store(look, cx);
        cx.spawn(async move |this, cx| {
            // Without a store, all of this lasts until the app ends.
            let Some(found) = found.await else { return };
            let _ = this.update(cx, |this, cx| match found {
                Some(text) => this.opened(&text, cx),
                // It can't say so now. That isn't the same as nothing.
                None => {
                    this.again = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(AGAIN).await;
                        let _ = this.update(cx, |this, cx| this.open(cx));
                    }));
                }
            });
        })
        .detach();
    }

    /// This was closed before. What someone has turned since then stays as it is.
    fn opened(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(early) = self.early.take() else {
            return;
        };
        self.again = None;
        if !self.is_over
            && let Ok(mut keys) = serde_json::from_str::<BTreeSet<String>>(text)
        {
            for key in &early {
                if self.keys.contains(key) {
                    keys.insert(key.clone());
                } else {
                    keys.remove(key);
                }
            }
            self.keys = keys;
        }
        cx.notify();
        if !early.is_empty() {
            self.write(cx);
        } else if self.is_over {
            self.write_text(String::new(), cx);
        }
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
        cx.notify();
        if let Some(early) = &mut self.early {
            early.insert(key.to_owned());
        } else {
            self.write(cx);
        }
    }

    /// This person isn't in the workspace any more, so nothing about its groups stays.
    pub fn forget(&mut self, cx: &mut Context<Self>) {
        self.keys = at_first();
        cx.notify();
        if let Some(early) = &mut self.early {
            // If the store can't be read now, that is done once it can.
            early.clear();
            self.is_over = true;
        }
        self.write_text(String::new(), cx);
    }

    fn write(&self, cx: &mut Context<Self>) {
        if let Ok(text) = serde_json::to_string(&self.keys) {
            self.write_text(text, cx);
        }
    }

    fn write_text(&self, text: String, cx: &mut Context<Self>) {
        let Some(stream) = self.stream(cx) else {
            return;
        };
        let write = move |store: &mut Store| {
            // If the store can't take it, this lasts until the app ends.
            if let Ok((revision, kept)) = read(store, &stream)
                && kept != text
            {
                let _ = store.save_draft(&stream, SLOT, revision, &text);
            }
        };
        self.access.store(write, cx).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_feature::{
        account,
        fixtures::{Played, SERVER},
    };
    use gpui::TestAppContext;

    /// The computer was without a connection for so long that nothing on it may be read at the
    /// start.
    #[gpui::test]
    fn what_was_closed_before_stays_closed_if_it_is_read_late(cx: &mut TestAppContext) {
        let server = cx.update(Played::start);
        let lease = server.update(cx, |server, _| server.gets_a_lease());
        let access = cx.update(|cx| account(SERVER, cx).unwrap());
        cx.run_until_parked();
        let closed = cx.update(|cx| Closed::of(&access, cx));
        cx.run_until_parked();
        closed.update(cx, |closed, cx| closed.turn("channels", |_| true, cx));
        cx.run_until_parked();
        drop(closed);
        cx.run_until_parked();

        lease.runs_out();
        let closed = cx.update(|cx| Closed::of(&access, cx));
        cx.run_until_parked();
        closed.update(cx, |closed, cx| {
            assert!(!closed.has("channels"));
            closed.turn("category.c1", |_| true, cx);
            closed.turn("hidden", |_| true, cx);
        });
        cx.update(|cx| {
            access
                .store(|store| store.authorize().unwrap(), cx)
                .detach()
        });
        cx.executor().advance_clock(AGAIN);
        cx.run_until_parked();
        let has = |closed: &Entity<Closed>, cx: &mut TestAppContext| {
            let keys = ["channels", "category.c1", "hidden"];
            closed.read_with(cx, |closed, _| keys.map(|key| closed.has(key)))
        };
        assert_eq!(has(&closed, cx), [true, true, false]);
        // So it is in the store too.
        drop(closed);
        cx.run_until_parked();
        let closed = cx.update(|cx| Closed::of(&access, cx));
        cx.run_until_parked();
        assert_eq!(has(&closed, cx), [true, true, false]);
    }
}
