//! Messages on their way. The store keeps their order, their IDs and when to
//! try again, also across a restart. This carries them to the server and
//! shows what became of them.
use crate::when;
use aulora_api::{
    Call, Code, Command, Failure, Id,
    chat::{SendMessage, Sent},
};
use aulora_storage::{Error, Operation, OperationState, Reply, Submission, Transmission};
use aulora_web_client::{Link, News, decode, new_id};
use aulora_web_shell::Shell;
use aulora_web_storage::Saving;
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cell::Cell, collections::BTreeMap, time::Duration};

/// How often to look for something to send again.
const TICK: Duration = Duration::from_millis(700);

/// What the store keeps of an operation.
#[derive(Serialize, Deserialize)]
struct Saved {
    name: String,
    args: Value,
}

/// The server's answer to one operation.
enum Verdict<'a> {
    Done(&'a Value),
    Failed(&'a Failure),
    Absent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unsent {
    pub id: Id,
    pub message: SendMessage,
    /// Why it wasn't sent. Only the reader can try it again.
    pub failed: Option<String>,
    stream: String,
}

#[derive(Clone, Copy)]
pub struct Outbox {
    shell: Shell,
    unsent: RwSignal<Vec<Unsent>>,
    /// What the server said to operations that failed since the start.
    reasons: StoredValue<BTreeMap<Id, String>>,
    /// The server asked for a pause until then.
    rest: StoredValue<i64>,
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
        unsent: RwSignal::new(vec![]),
        reasons: StoredValue::new(BTreeMap::new()),
        rest: StoredValue::new(0),
        ticking: StoredValue::new(false),
    };
    OUTBOX.set(Some(outbox));
    let (account, link, saving) = (shell.account(), shell.link(), shell.saving());
    let account = Memo::new(move |_| account.get());
    Effect::new(move |_| {
        if account.get().is_none() {
            outbox.unsent.set(vec![]);
            outbox.reasons.update_value(BTreeMap::clear);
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
        News::Done { op, output } => outbox.decide(op, Verdict::Done(output)),
        News::Failed { op, error } => outbox.decide(op, Verdict::Failed(error)),
        News::Absent { op } => outbox.decide(op, Verdict::Absent),
        _ => {}
    });
}

impl Outbox {
    /// In the order of sending. A message that has arrived isn't in it.
    pub fn unsent(&self) -> Signal<Vec<Unsent>> {
        self.unsent.into()
    }

    /// Saves the message and sends it as soon as it is stored. With the draft
    /// it came from, both change in one step, so that a crash leaves the
    /// draft or the message and never both or neither. An error means that
    /// nothing was saved.
    pub fn send(&self, message: SendMessage, draft: (&str, u64)) -> Result<(), String> {
        let stream = format!("chat:{}", message.channel);
        self.save(&message, &stream, Some(draft), None)
    }

    pub fn retry(&self, failed: &Unsent) {
        if let Err(problem) = self.save(&failed.message, &failed.stream, None, Some(&failed.id)) {
            self.shell.tell(problem);
        }
    }

    fn save(
        &self,
        message: &SendMessage,
        stream: &str,
        draft: Option<(&str, u64)>,
        replaces: Option<&Id>,
    ) -> Result<(), String> {
        const LOST: &str = "This message couldn't be saved. Try again.";
        let args = serde_json::to_value(message).map_err(|_| LOST)?;
        let id = new_id();
        let Some(local) = self.shell.local() else {
            // This tab has no store, which a notice says already.
            self.send_unsaved(id, message.clone(), args, stream);
            return Ok(());
        };
        let name = SendMessage::NAME.to_owned();
        let payload = serde_json::to_vec(&Saved { name, args }).map_err(|_| LOST)?;
        let submission = Submission {
            id: id.as_str(),
            stream,
            payload: &payload,
            replaces: replaces.map(Id::as_str),
            draft,
        };
        let saved = local.with(|store| store.enqueue(&submission));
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

    fn send_unsaved(&self, id: Id, message: SendMessage, args: Value, stream: &str) {
        let outbox = *self;
        let unsent = Unsent {
            id: id.clone(),
            message,
            failed: None,
            stream: stream.into(),
        };
        self.unsent.update(|list| list.push(unsent));
        spawn_local(async move {
            let live = outbox.shell.live();
            let answer = live.send(id.clone(), SendMessage::NAME, args).await;
            outbox.unsent.update(|list| match answer {
                Ok(_) => list.retain(|u| u.id != id),
                Err(failure) => {
                    if let Some(own) = list.iter_mut().find(|u| u.id == id) {
                        own.failed = Some(failure.message);
                    }
                }
            });
        });
    }

    /// Gives up a message that failed.
    pub fn discard(&self, id: &Id) {
        if let Some(local) = self.shell.local() {
            let _ = local.with(|store| store.discard(id.as_str()));
            self.list();
        } else {
            self.unsent.update(|list| list.retain(|u| u.id != *id));
        }
    }

    /// Shows what the store holds now.
    fn list(&self) {
        let Some(local) = self.shell.local() else {
            return;
        };
        let Ok(operations) = local.with(|store| store.operations()) else {
            return;
        };
        let now: Vec<Unsent> = operations
            .iter()
            .filter_map(|o| self.unsent_of(o))
            .collect();
        if self.unsent.with_untracked(|unsent| *unsent != now) {
            self.unsent.set(now);
        }
    }

    fn unsent_of(&self, operation: &Operation) -> Option<Unsent> {
        let saved: Saved = decode(&operation.payload)?;
        let id = Id::new(operation.id.clone())?;
        let reason = || {
            let known = self.reasons.with_value(|r| r.get(&id).cloned());
            known.unwrap_or_else(|| "This message wasn't sent.".into())
        };
        Some(Unsent {
            failed: (operation.state == OperationState::Failed).then(reason),
            message: SendMessage::deserialize(&saved.args).ok()?,
            stream: operation.stream.clone(),
            id,
        })
    }

    /// Sends everything that is due, in order.
    fn pump(&self) {
        let (Some(local), Some(epoch)) = (self.shell.local(), self.shell.live().epoch()) else {
            return;
        };
        if when::now() < self.rest.get_value() {
            self.tick_later();
            return;
        }
        let due = local.with(|store| {
            // Until this says so, a reload could lose what was just written.
            let _ = store.confirm_save();
            store.due(epoch)
        });
        // Something isn't stored yet. `Saved` calls this again.
        let due = due.ok().flatten().unwrap_or_default();
        for transmission in due {
            let check = matches!(transmission, Transmission::Check(_));
            let operation = transmission.operation();
            let saved = decode::<Saved>(&operation.payload);
            let (Some(saved), Some(op)) = (saved, Id::new(operation.id.clone())) else {
                continue;
            };
            let call = Call {
                op,
                epoch: operation.epoch,
                name: saved.name,
                args: saved.args,
            };
            // It goes on here after the next answer.
            if !self.shell.live().transmit(call, check) {
                break;
            }
            local.with(|store| store.sent(&operation.id));
        }
        self.tick_later();
    }

    /// While something waits for an answer, it may have to be sent again.
    fn tick_later(&self) {
        let waits = |list: &Vec<Unsent>| list.iter().any(|u| u.failed.is_none());
        if self.ticking.get_value() || !self.unsent.with_untracked(waits) {
            return;
        }
        self.ticking.set_value(true);
        let outbox = *self;
        set_timeout(
            move || {
                outbox.ticking.set_value(false);
                outbox.pump();
            },
            TICK,
        );
    }

    fn decide(&self, op: &Id, verdict: Verdict<'_>) {
        // Other commands of the page have answers too.
        let own = |list: &Vec<Unsent>| list.iter().any(|unsent| unsent.id == *op);
        if !self.unsent.with_untracked(own) {
            return;
        }
        let Some(local) = self.shell.local() else {
            return;
        };
        let reply = match verdict {
            Verdict::Done(output) => {
                // An older copy of the server's answer is as good.
                let seq = Sent::deserialize(output).map_or(0, |sent| sent.seq);
                Reply::Acknowledged(seq)
            }
            Verdict::Absent => Reply::Absent,
            Verdict::Failed(failure) => match failure.code {
                Code::Expired => Reply::Expired,
                // Not an answer to the message itself. The store's own timer
                // sends it again.
                Code::Unavailable | Code::SignInRequired => return,
                Code::RateLimited => {
                    let pause = failure.retry_after_ms.unwrap_or(1000);
                    let pause = i64::try_from(pause).unwrap_or(i64::MAX / 2);
                    self.rest.set_value(when::now().saturating_add(pause));
                    return;
                }
                _ => {
                    let reason = failure.message.clone();
                    self.reasons.update_value(|r| {
                        r.insert(op.clone(), reason);
                    });
                    Reply::Conflict
                }
            },
        };
        let _ = local.with(|store| store.resolve(op.as_str(), reply));
        self.list();
        self.pump();
    }
}
