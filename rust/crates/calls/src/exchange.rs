//! The calls of one account: what its server says about them, and what the engine asks.

use std::collections::BTreeMap;

use aulora_account::{Accounts, Do, Lists, Now, Told};
use aulora_api::{
    Id,
    calls::{Call, CallChange, CallStatus, Calls},
};
use aulora_api_client::{News, Reader};
use aulora_client_calls::Service;
use aulora_media::control::ServerEvent;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    control::{Answer, Finish, Key, Order},
    convert::snapshot,
};

const STREAM: &str = "calls";

/// Whether this can be about calls. Most of what an account is told isn't.
#[must_use]
pub fn concerns(told: &Told) -> bool {
    match told {
        Told::Answer { .. } => true,
        Told::News { news, .. } => match news {
            News::Welcome { .. } | News::Done { .. } | News::Failed { .. } => true,
            News::Snapshot { stream, .. }
            | News::Event { stream, .. }
            | News::Closed { stream, .. } => stream == STREAM,
            _ => false,
        },
        _ => false,
    }
}

pub struct Exchange {
    number: u64,
    reader: Option<Reader>,
    available: Option<bool>,
    calls: BTreeMap<Id, Call>,
    /// Who waits for which answer.
    waiting: BTreeMap<Key, Finish>,
    engine: Option<UnboundedSender<ServerEvent>>,
}

impl Exchange {
    pub(crate) fn new(number: u64, accounts: &mut Accounts, now: Now) -> (Self, Vec<Do>) {
        let mut this = Self {
            number,
            reader: None,
            available: None,
            calls: BTreeMap::new(),
            waiting: BTreeMap::new(),
            engine: None,
        };
        let out = this.follow(accounts, now);
        (this, out)
    }

    /// Whether this server has calls now. Nothing until it has said so.
    #[must_use]
    pub fn available(&self) -> Option<bool> {
        self.available
    }

    /// Whether there can be calls, and what to say if not. `lists` are the same account's.
    #[must_use]
    pub fn service(&self, lists: &Lists) -> Service {
        let switched_on = lists.workspace().map(|about| about.voice_enabled);
        Service::of(self.available, switched_on)
    }

    /// Every live call that this person may see.
    pub fn live(&self) -> impl Iterator<Item = &Call> {
        let calls = self.calls.values();
        calls.filter(|call| call.status != CallStatus::Ended)
    }

    /// One call, also for a while after its end.
    #[must_use]
    pub fn find(&self, call: &Id) -> Option<&Call> {
        self.calls.get(call)
    }

    /// From a fresh snapshot.
    fn follow(&mut self, accounts: &mut Accounts, now: Now) -> Vec<Do> {
        let Some((reader, mut out)) = accounts.follow(self.number, STREAM, None, now) else {
            return vec![];
        };
        if let Some(old) = self.reader.replace(reader) {
            out.extend(accounts.unfollow(self.number, old, now));
        }
        out
    }

    pub(crate) fn carry_out(&mut self, order: Order, accounts: &mut Accounts, now: Now) -> Vec<Do> {
        match order {
            Order::Request { begin, finish } => {
                let Some((key, out)) = begin(accounts, self.number, now) else {
                    // The account is gone. Dropping `finish` says so.
                    return vec![];
                };
                self.waiting.insert(key, finish);
                out
            }
            Order::Listen(engine) => {
                self.engine = Some(engine);
                let calls: Vec<_> = self.calls.values().cloned().collect();
                for call in calls {
                    self.tell(ServerEvent::Call(snapshot(call)));
                }
                vec![]
            }
        }
    }

    /// What an account was told. Anything about others is ignored.
    pub(crate) fn told(&mut self, told: &Told, accounts: &mut Accounts, now: Now) -> Vec<Do> {
        match told {
            Told::Answer {
                number,
                ticket,
                answer,
            } if *number == self.number => {
                if let Some(finish) = self.waiting.remove(&Key::Question(*ticket)) {
                    finish(answer.clone().map(Answer::Text));
                }
            }
            Told::News { number, news } if *number == self.number => match news {
                News::Done { op, output } => {
                    if let Some(finish) = self.waiting.remove(&Key::Change(op.clone())) {
                        finish(Ok(Answer::Value(output.clone())));
                    }
                }
                News::Failed { op, error } => {
                    if let Some(finish) = self.waiting.remove(&Key::Change(op.clone())) {
                        finish(Err(error.clone()));
                    }
                }
                // The first connection asks for the first snapshot anyway.
                News::Welcome { .. } if self.available.is_some() => {
                    return self.follow(accounts, now);
                }
                News::Snapshot { stream, data, .. } if stream == STREAM => self.replace(data),
                News::Event {
                    stream,
                    kind,
                    data: Some(data),
                    ..
                } if stream == STREAM => match kind.as_str() {
                    "calls" => self.replace(data),
                    "call" => self.change(data),
                    _ => {}
                },
                News::Closed { stream, .. } if stream == STREAM => {
                    self.forget_all_but(&[]);
                    self.available = None;
                }
                _ => {}
            },
            _ => {}
        }
        vec![]
    }

    fn tell(&mut self, event: ServerEvent) {
        if let Some(engine) = &self.engine
            && engine.send(event).is_err()
        {
            self.engine = None;
        }
    }

    /// The engine ends a call only when it hears that this one is gone.
    fn forget_all_but(&mut self, kept: &[Call]) {
        let known: Vec<Id> = self.calls.keys().cloned().collect();
        for id in known {
            if !kept.iter().any(|call| call.id == id) {
                self.calls.remove(&id);
                self.tell(ServerEvent::Gone(id.as_str().into()));
            }
        }
    }

    fn replace(&mut self, data: &Value) {
        let Ok(new) = serde_json::from_value::<Calls>(data.clone()) else {
            return;
        };
        self.available = Some(new.available);
        self.forget_all_but(&new.calls);
        self.tell(ServerEvent::Reset);
        for call in new.calls {
            self.tell(ServerEvent::Call(snapshot(call.clone())));
            self.calls.insert(call.id.clone(), call);
        }
    }

    fn change(&mut self, data: &Value) {
        let Ok(CallChange { id, call }) = serde_json::from_value(data.clone()) else {
            return;
        };
        match call {
            Some(call) => {
                let known = self.calls.get(&id);
                if known.is_none_or(|known| known.version < call.version) {
                    self.tell(ServerEvent::Call(snapshot(call.clone())));
                    self.calls.insert(id, call);
                }
            }
            None => {
                self.calls.remove(&id);
                self.tell(ServerEvent::Gone(id.as_str().into()));
            }
        }
    }
}
