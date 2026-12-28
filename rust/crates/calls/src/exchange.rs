//! The calls of one account: what its server says about them, and what the engine asks.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use aulora_account::{Accounts, Do, Lists, Now, Told};
use aulora_api::{
    Failure, Id, Query,
    calls::{Call, CallChange, CallStatus, Calls, RING_MS},
    notifications::{Effective, GetPreferences, Preferences, Reason},
    people::{Choice, GetStatus, OwnPresence},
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
/// It says what the workspace allows in a call.
const WORKSPACE: &str = "workspace";
/// How long the ringtone waits to learn whether the person wants to hear it.
const PATIENCE_MS: u64 = 3_000;

/// Whether this can be about calls. Most of what an account is told isn't.
#[must_use]
pub fn concerns(told: &Told) -> bool {
    match told {
        Told::Answer { .. } => true,
        Told::News { news, .. } => match news {
            News::Welcome { .. } | News::Done { .. } | News::Failed { .. } => true,
            News::Snapshot { stream, .. }
            | News::Event { stream, .. }
            | News::Closed { stream, .. } => stream == STREAM || stream == WORKSPACE,
            _ => false,
        },
        _ => false,
    }
}

/// How this person wants to be called. Asked again for each call, because it can have changed
/// on another device.
#[derive(Default)]
struct Wishes {
    choice: Option<Choice>,
    preferences: Option<Preferences>,
    /// More of them are to come after this.
    next: Option<Id>,
    /// Questions without an answer.
    open: usize,
    /// The server couldn't answer one of them.
    failed: bool,
}

impl Wishes {
    fn is_complete(&self) -> bool {
        self.open == 0 && self.next.is_none() && !self.failed
    }
}

fn lock(wishes: &Mutex<Wishes>) -> MutexGuard<'_, Wishes> {
    wishes.lock().unwrap_or_else(PoisonError::into_inner)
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
    /// For these the wishes were asked, the last time at `asked_at`.
    asked: BTreeSet<Id>,
    asked_at: u64,
    has_asked: bool,
    wishes: Arc<Mutex<Wishes>>,
    /// What the server said before, for when it doesn't answer.
    before: Arc<Mutex<Wishes>>,
    /// Changes that only the person waits for.
    own: BTreeSet<Id>,
    refused: Option<Failure>,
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
            asked: BTreeSet::new(),
            asked_at: 0,
            has_asked: false,
            wishes: Arc::default(),
            before: Arc::default(),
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

    /// Whether a call that rings may be heard, by the same rule as the server's for waking
    /// phones: levels, mutes and Do Not Disturb. Without an answer, what the server said
    /// before counts, and a call is heard if it never said anything.
    pub(crate) fn is_loud(&self, call: &Id, now: Now) -> bool {
        let Some(call) = self
            .calls
            .get(call)
            .filter(|it| self.asked.contains(&it.id))
        else {
            return false;
        };
        let wishes = lock(&self.wishes);
        let waits = wishes.open > 0 || wishes.next.is_some();
        if waits && now.ticks < self.asked_at + PATIENCE_MS {
            return false;
        }
        // Each part by itself, because only one of the answers can be missing.
        let before = lock(&self.before);
        let choice = wishes.choice.or(before.choice);
        let known = wishes.preferences.as_ref();
        let Some(own) = known.or(before.preferences.as_ref()) else {
            return true;
        };
        let older = before.preferences.iter();
        let older = older.filter(|_| !wishes.is_complete());
        let mut places = [own].into_iter().chain(older).flat_map(|all| &all.channels);
        let place = places.find(|one| Some(&one.channel) == call.channel.as_ref());
        let place = place.map(|one| &one.preference);
        let is_disturbed = choice == Some(Choice::Dnd) && own.dnd.silences(Reason::Call);
        Effective::of(&own.workspace, place, now.unix).wants(Reason::Call) && !is_disturbed
    }

    /// Asks how the person wants to be called, once for each call that rings.
    pub(crate) fn ask_wishes(&mut self, user: &Id, accounts: &mut Accounts, now: Now) -> Vec<Do> {
        let new = self
            .ringing(user, now)
            .map(|call| call.id.clone())
            .find(|id| !self.asked.contains(id));
        // Once without a call too, so that there is something to go by.
        let is_first = self.available.is_some() && !self.has_asked;
        if new.is_none() && !is_first {
            return self.ask_for_more(accounts);
        }
        self.has_asked = true;
        self.asked.extend(new);
        self.asked_at = now.ticks;
        self.remember();
        let mut out = self.ask(&GetStatus {}, accounts, |wishes, own: OwnPresence| {
            wishes.choice = Some(own.choice);
        });
        out.extend(self.ask_page(None, accounts));
        out
    }

    /// Begins anew, and keeps what the last answers said.
    fn remember(&mut self) {
        let last = std::mem::take(&mut self.wishes);
        let mut last = lock(&last);
        let mut before = lock(&self.before);
        before.choice = last.choice.take().or(before.choice);
        if last.is_complete() || before.preferences.is_none() {
            before.preferences = last.preferences.take().or(before.preferences.take());
        }
    }

    fn ask_for_more(&mut self, accounts: &mut Accounts) -> Vec<Do> {
        let next = lock(&self.wishes).next.take();
        next.map_or(vec![], |after| self.ask_page(Some(after), accounts))
    }

    fn ask_page(&mut self, after: Option<Id>, accounts: &mut Accounts) -> Vec<Do> {
        let question = GetPreferences { after };
        self.ask(&question, accounts, |wishes, page: Preferences| {
            wishes.next = page.next.clone();
            match &mut wishes.preferences {
                Some(all) => all.channels.extend(page.channels),
                none => *none = Some(page),
            }
        })
    }

    fn ask<Q: Query>(
        &mut self,
        question: &Q,
        accounts: &mut Accounts,
        take: impl FnOnce(&mut Wishes, Q::Output) + Send + 'static,
    ) -> Vec<Do> {
        let Some((ticket, out)) = accounts.ask(self.number, question) else {
            return vec![];
        };
        lock(&self.wishes).open += 1;
        let wishes = Arc::clone(&self.wishes);
        let finish: Finish = Box::new(move |answer| {
            let mut wishes = lock(&wishes);
            wishes.open -= 1;
            if let Ok(Answer::Text(text)) = answer
                && let Ok(answer) = serde_json::from_str(&text)
            {
                take(&mut wishes, answer);
            } else {
                wishes.failed = true;
            }
        });
        self.waiting.insert(Key::Question(ticket), finish);
        out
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
            JoinTarget::Meeting { call: known, .. } => known
                .as_ref()
                .is_some_and(|known| known.0 == call.id.as_str()),
        };
        let calls = self.calls.values().filter(reached);
        self.quiet.extend(calls.map(|call| call.id.clone()));
    }

    pub(crate) fn expect(&mut self, op: Id) {
        self.refused = None;
        self.own.insert(op);
    }

    pub(crate) fn take_refused(&mut self) -> Option<Failure> {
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
                        self.refused = Some(error.clone());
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
        self.asked.remove(id);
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
