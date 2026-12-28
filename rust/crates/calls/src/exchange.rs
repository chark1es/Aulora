//! The calls of one account: what its server says about them, and what the engine asks.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Accounts, Do, Lists, Now, Told};
use aulora_api::{
    Code, Id,
    calls::{Call, CallChange, CallStatus, Calls, RING_MS},
};
use aulora_api_client::{News, Reader};
use aulora_client_calls::Service;
use aulora_media::control::{JoinTarget, ServerEvent};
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
    /// Until when each may ring, by our own clock.
    rings: BTreeMap<Id, u64>,
    /// The person has answered or declined these.
    quiet: BTreeSet<Id>,
    /// Changes that only the person waits for.
    own: BTreeSet<Id>,
    refused: Option<Code>,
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
            rings: BTreeMap::new(),
            quiet: BTreeSet::new(),
            own: BTreeSet::new(),
            refused: None,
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

    /// Those that ring for this person now.
    pub(crate) fn ringing(&self, user: &Id, now: Now) -> impl Iterator<Item = &Call> {
        self.calls.values().filter(move |call| {
            self.available != Some(false)
                && call.status == CallStatus::Ringing
                && call.ringing.contains(user)
                && !self.quiet.contains(&call.id)
                && self.rings.get(&call.id).is_some_and(|end| now.ticks < *end)
        })
    }

    pub(crate) fn hush(&mut self, call: &Id) {
        if self.calls.contains_key(call) {
            self.quiet.insert(call.clone());
        }
    }

    /// The person joins this, so it doesn't ring for them any more.
    pub(crate) fn answered(&mut self, target: &JoinTarget) {
        let reached = |call: &&Call| match target {
            JoinTarget::Call(id) => id.0 == call.id.as_str(),
            JoinTarget::Channel { channel, .. } => call
                .channel
                .as_ref()
                .is_some_and(|own| own.as_str() == channel.0),
        };
        let calls = self.calls.values().filter(reached);
        self.quiet.extend(calls.map(|call| call.id.clone()));
    }

    pub(crate) fn expect(&mut self, op: Id) {
        self.refused = None;
        self.own.insert(op);
    }

    pub(crate) fn take_refused(&mut self) -> Option<Code> {
        self.refused.take()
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
                    self.own.remove(op);
                    if let Some(finish) = self.waiting.remove(&Key::Change(op.clone())) {
                        finish(Ok(Answer::Value(output.clone())));
                    }
                }
                News::Failed { op, error } => {
                    if self.own.remove(op) {
                        self.refused = Some(error.code);
                    }
                    if let Some(finish) = self.waiting.remove(&Key::Change(op.clone())) {
                        finish(Err(error.clone()));
                    }
                }
                // The first connection asks for the first snapshot anyway.
                News::Welcome { .. } if self.available.is_some() => {
                    return self.follow(accounts, now);
                }
                News::Snapshot { stream, data, .. } if stream == STREAM => {
                    self.replace(data, now);
                }
                News::Event {
                    stream,
                    kind,
                    data: Some(data),
                    ..
                } if stream == STREAM => match kind.as_str() {
                    "calls" => self.replace(data, now),
                    "call" => self.change(data, now),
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
                self.forget(&id);
            }
        }
    }

    fn forget(&mut self, id: &Id) {
        self.calls.remove(id);
        self.rings.remove(id);
        self.quiet.remove(id);
        self.tell(ServerEvent::Gone(id.as_str().into()));
    }

    /// Takes the newest state of a call.
    fn know(&mut self, call: Call, now: Now) {
        let left = (call.started_at + RING_MS - call.server_now).max(0);
        let end = now.ticks + left.unsigned_abs();
        self.rings.insert(call.id.clone(), end);
        self.tell(ServerEvent::Call(snapshot(call.clone())));
        self.calls.insert(call.id.clone(), call);
    }

    fn replace(&mut self, data: &Value, now: Now) {
        let Ok(new) = serde_json::from_value::<Calls>(data.clone()) else {
            return;
        };
        self.available = Some(new.available);
        self.forget_all_but(&new.calls);
        self.tell(ServerEvent::Reset);
        for call in new.calls {
            self.know(call, now);
        }
    }

    fn change(&mut self, data: &Value, now: Now) {
        let Ok(CallChange { id, call }) = serde_json::from_value(data.clone()) else {
            return;
        };
        match call {
            Some(call) => {
                let known = self.calls.get(&id);
                if known.is_none_or(|known| known.version < call.version) {
                    self.know(call, now);
                }
            }
            None => self.forget(&id),
        }
    }
}
