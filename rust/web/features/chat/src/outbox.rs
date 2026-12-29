//! Messages on their way, on screen. What is stored, what leaves next and what
//! an answer means is decided in `aulora-client-chat`, for every client.
use aulora_api::{Id, chat::SendMessage};
use aulora_client_chat::outbox::{self as rules, Answer, Next, Unsent};
use aulora_storage::Error;
use aulora_web_client::{Link, News, Order, new_id};
use aulora_web_shell::{Shared, Shell};
use aulora_web_storage::Saving;
use leptos::{prelude::*, task::spawn_local};
use std::cell::Cell;

const LOST: &str = "This message couldn't be saved. Try again.";

/// Messages of a tab without a store, in the order of sending.
#[derive(Default)]
struct Unsaved {
    list: Vec<Unsent>,
    /// The one of each conversation that is on its way.
    leaving: Vec<Id>,
}

#[derive(Clone, Copy)]
pub struct Outbox {
    shell: Shell,
    unsent: Shared<Vec<Unsent>>,
    rules: StoredValue<rules::Outbox>,
    unsaved: StoredValue<Unsaved>,
    ticking: StoredValue<bool>,
}

thread_local! {
    static OUTBOX: Cell<Option<Outbox>> = const { Cell::new(None) };
}

pub fn outbox() -> Outbox {
    OUTBOX.get().expect("begin ran first")
}

pub(crate) fn begin(shell: Shell) {
    let outbox = Outbox {
        shell,
        unsent: Shared::new(vec![]),
        rules: StoredValue::new(rules::Outbox::default()),
        unsaved: StoredValue::new(Unsaved::default()),
        ticking: StoredValue::new(false),
    };
    OUTBOX.set(Some(outbox));
    let (account, link, saving) = (shell.account(), shell.link(), shell.saving());
    let account = Memo::new(move |_| account.get());
    Effect::new(move |_| {
        if account.get().is_none() {
            outbox.unsent.set(vec![]);
            outbox.rules.set_value(rules::Outbox::default());
            outbox.unsaved.set_value(Unsaved::default());
        }
    });
    Effect::new(move |_| {
        // Each of these can make something due.
        let ready = account.get().is_some();
        let (online, saved) = (link.get() == Link::Online, saving.get() == Saving::Saved);
        if ready {
            outbox.list();
        }
        if ready && online && saved {
            outbox.pump();
        }
    });
    shell.live().watch(move |news| match news {
        News::Closed { .. } => outbox.list(),
        News::Done { op, output } => outbox.answered(op, Answer::Done(output)),
        News::Failed { op, error } => outbox.answered(op, Answer::Failed(error)),
        News::Absent { op } => outbox.answered(op, Answer::Absent),
        _ => {}
    });
}

impl Outbox {
    /// In the order of sending. A message that has arrived isn't in it.
    pub fn unsent(&self) -> Signal<Vec<Unsent>> {
        self.unsent.signal()
    }

    /// Saves the message and sends it as soon as it is stored. The draft it
    /// came from goes in the same step. An error means that nothing was saved.
    ///
    /// With `copies`, a reply goes to the channel too, once the server has it.
    pub fn send(
        &self,
        message: SendMessage,
        copies: bool,
        draft: (&str, u64),
    ) -> Result<(), String> {
        let id = new_id();
        let copy = copies.then(new_id);
        let Some(local) = self.shell.local() else {
            // This tab has no store, which a notice says already.
            self.send_unsaved(id, message, copy);
            return Ok(());
        };
        let saved =
            local.with(|store| rules::save(store, &id, &message, copy.as_ref(), Some(draft)));
        self.saved(saved)
    }

    pub fn retry(&self, failed: &Unsent) {
        let id = new_id();
        let kept = self.shell.local().filter(|_| !self.is_unsaved(&failed.id));
        let Some(local) = kept else {
            self.discard(&failed.id);
            self.send_unsaved(id, failed.message.clone(), failed.copy.clone());
            return;
        };
        let saved = local.with(|store| rules::retry(store, &failed.id, &id));
        if let Err(problem) = self.saved(saved) {
            self.shell.tell(problem);
        }
    }

    fn saved(&self, saved: Result<(), Error>) -> Result<(), String> {
        saved.map_err(|error| match error {
            Error::Full => "Too many messages are waiting. Try again once they are sent.",
            Error::LeaseExpired => {
                "Connect to the server first. This browser was offline too long."
            }
            _ => LOST,
        })?;
        self.list();
        self.pump();
        Ok(())
    }

    // Without a store.

    fn is_unsaved(&self, id: &Id) -> bool {
        self.unsaved
            .with_value(|unsaved| unsaved.list.iter().any(|one| one.id == *id))
    }

    fn send_unsaved(&self, id: Id, message: SendMessage, copy: Option<Id>) {
        let stream = format!("chat:{}", message.channel);
        self.unsaved.update_value(|unsaved| {
            unsaved.list.push(Unsent {
                id,
                copy: copy.filter(|_| message.thread.is_some()),
                message,
                stream: stream.clone(),
                failed: None,
            });
        });
        self.list();
        self.send_next_unsaved(stream);
    }

    /// One message of a conversation at a time, as with a store.
    fn send_next_unsaved(&self, stream: String) {
        let next = self.unsaved.try_update_value(|unsaved| {
            let waits = |one: &&Unsent| one.stream == stream && one.failed.is_none();
            let next = unsaved.list.iter().find(waits)?.clone();
            if unsaved.leaving.contains(&next.id) {
                return None;
            }
            unsaved.leaving.push(next.id.clone());
            Some(next)
        });
        let Some(next) = next.flatten() else { return };
        let outbox = *self;
        spawn_local(async move {
            let live = outbox.shell.live();
            let args = serde_json::to_value(&next.message).unwrap_or_default();
            let answer = live
                .send(next.id.clone(), Order::of::<SendMessage>(), args)
                .await;
            outbox.unsaved.update_value(|unsaved| {
                unsaved.leaving.retain(|id| *id != next.id);
                match answer {
                    Ok(_) => {
                        let at = unsaved.list.iter().position(|one| one.id == next.id);
                        let Some(at) = at else { return };
                        // As with a store, the copy for the channel takes its place.
                        let copy = next.copy.clone().map(|id| Unsent {
                            id,
                            message: rules::copy_of(&next.message),
                            copy: None,
                            stream: next.stream.clone(),
                            failed: None,
                        });
                        unsaved.list.remove(at);
                        if let Some(copy) = copy {
                            unsaved.list.insert(at, copy);
                        }
                    }
                    Err(failure) => {
                        if let Some(own) = unsaved.list.iter_mut().find(|one| one.id == next.id) {
                            own.failed = Some(failure.message);
                        }
                    }
                }
            });
            outbox.list();
            outbox.send_next_unsaved(stream);
        });
    }

    /// Gives up a message that failed.
    pub fn discard(&self, id: &Id) {
        if self.is_unsaved(id) {
            self.unsaved
                .update_value(|unsaved| unsaved.list.retain(|one| one.id != *id));
        } else if let Some(local) = self.shell.local() {
            let _ = local.with(|store| store.discard(id.as_str()));
        }
        self.list();
    }

    /// Shows what waits now.
    fn list(&self) {
        let stored = self
            .shell
            .local()
            .map(|local| local.with(|store| self.rules.with_value(|rules| rules.unsent(store))));
        let mut now = match stored {
            None => vec![],
            Some(Ok(stored)) => stored,
            Some(Err(_)) => return,
        };
        self.unsaved
            .with_value(|unsaved| now.extend(unsaved.list.iter().cloned()));
        if self.unsent.with_untracked(|unsent| *unsent != now) {
            self.unsent.set(now);
        }
    }

    /// Sends everything that is due, in order.
    fn pump(&self) {
        let live = self.shell.live();
        let (Some(local), Some(epoch)) = (self.shell.local(), live.epoch()) else {
            return;
        };
        // If something isn't stored yet, `Saved` calls this again.
        let due = local.with(|store| {
            self.rules
                .try_update_value(|rules| rules.due(store, epoch, live.clock()))
        });
        let due = due.unwrap_or_default();
        // One can have failed there.
        self.list();
        let leave = |Next { call, check }: Next| live.transmit(call, check);
        rules::send(due, leave, |id| {
            local.with(|store| store.sent(id.as_str()));
        });
        self.pump_later();
    }

    /// While something waits for an answer, it may have to be sent again.
    fn pump_later(&self) {
        let waits = |list: &Vec<Unsent>| list.iter().any(|u| u.failed.is_none());
        if self.ticking.get_value() || !self.unsent.with_untracked(waits) {
            return;
        }
        self.ticking.set_value(true);
        let outbox = *self;
        let now = self.shell.live().clock();
        set_timeout(
            move || {
                outbox.ticking.set_value(false);
                outbox.pump();
            },
            self.rules.with_value(|rules| rules.again(now)),
        );
    }

    fn answered(&self, op: &Id, answer: Answer<'_>) {
        // Other commands of the page have answers too, and most have no use for
        // the store.
        let own = |list: &Vec<Unsent>| list.iter().any(|unsent| unsent.id == *op);
        if !self.unsent.with_untracked(own) || self.is_unsaved(op) {
            return;
        }
        let Some(local) = self.shell.local() else {
            return;
        };
        let now = self.shell.live().clock();
        let changed = local.with(|store| {
            self.rules
                .try_update_value(|rules| rules.answered(store, op, answer, now))
        });
        if changed == Some(true) {
            self.list();
        }
        self.pump();
    }
}
