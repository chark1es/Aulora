//! Messages on their way. The store keeps them, their IDs and when to try
//! again, also across a restart. The connection sends each one once. This
//! decides what goes from one to the other, and what an answer means.
//!
//! **Order.** Only the first unresolved message of each conversation is on its
//! way, and the next one leaves after its answer. The server can refuse a
//! message, for example because of its limit, and take one that comes right
//! after it. Nobody can call that one back.
use crate::ById;
use aulora_api::{
    Call, Code, Command, Failure, Id,
    chat::{SendMessage, Sent},
};
use aulora_storage::{
    Error, Operation, OperationState, Reply, Result, Store, Submission, Transmission,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};

/// How often to look for something to send again.
const LOOK: Duration = Duration::from_millis(700);
/// How long to wait if the server is busy and doesn't say how long.
const PAUSE: u64 = 1000;
const UNKNOWN: &str = "This message wasn't sent.";
const UNDONE: &str = "This change wasn't saved.";

/// A message without a final answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Unsent {
    pub id: Id,
    pub message: SendMessage,
    pub stream: String,
    /// Why it wasn't sent. Only the reader can try it again.
    pub failed: Option<String>,
}

/// Any other command without a final answer, such as a change of a card. It goes the same way
/// as a message.
#[derive(Clone, Debug, PartialEq)]
pub struct Posted {
    pub id: Id,
    pub stream: String,
    /// The command, by its [`Command::NAME`].
    pub name: String,
    pub args: Value,
    /// Why it wasn't done. Only the person can try it again.
    pub failed: Option<String>,
}

/// A command to store, for [`post`].
#[derive(Clone, Debug, PartialEq)]
pub struct Posting {
    /// A new one.
    pub id: Id,
    /// Commands of one stream leave in their order, one at a time. They are deleted when the
    /// person loses access to it.
    pub stream: String,
    pub name: String,
    pub args: Value,
    /// The slot and the revision of the draft that it came from.
    pub draft: Option<(String, u64)>,
}

/// An operation that has to leave now.
#[derive(Clone, Debug, PartialEq)]
pub struct Next {
    pub call: Call,
    /// Ask what became of it, instead of sending it.
    pub check: bool,
}

/// What the connection told about an operation.
#[derive(Clone, Copy, Debug)]
pub enum Answer<'a> {
    Done(&'a Value),
    Failed(&'a Failure),
    Absent,
}

/// What the store holds of an operation, as JSON: `{"name", "args"}`.
fn write(name: &str, args: &impl Serialize) -> Option<Vec<u8>> {
    serde_json::to_vec(&json!({"name": name, "args": args})).ok()
}

fn read(operation: &Operation) -> Option<(String, Value)> {
    let mut saved: Value = serde_json::from_slice(&operation.payload).ok()?;
    let name = saved.get("name")?.as_str()?.to_owned();
    Some((name, saved.get_mut("args")?.take()))
}

/// Stores a message under a new ID. With the draft it came from, both change in
/// one step, so that a crash leaves the draft or the message and never both or
/// neither. An error means that nothing was saved.
pub fn save(
    store: &mut Store,
    id: &Id,
    message: &SendMessage,
    draft: Option<(&str, u64)>,
) -> Result<()> {
    let payload = write(SendMessage::NAME, message).ok_or(Error::Invalid("operation payload"))?;
    let submission = Submission {
        id: id.as_str(),
        stream: &format!("chat:{}", message.channel),
        payload: &payload,
        replaces: None,
        draft,
    };
    store.enqueue(&submission)?;
    Ok(())
}

/// Stores any other command, with the draft that it came from, as [`save`] does. An error
/// means that nothing was saved.
pub fn post(store: &mut Store, posting: &Posting) -> Result<()> {
    let payload = write(&posting.name, &posting.args);
    let payload = payload.ok_or(Error::Invalid("operation payload"))?;
    let draft = posting.draft.as_ref();
    let submission = Submission {
        id: posting.id.as_str(),
        stream: &posting.stream,
        payload: &payload,
        replaces: None,
        draft: draft.map(|(slot, revision)| (slot.as_str(), *revision)),
    };
    store.enqueue(&submission)?;
    Ok(())
}

/// Tries a failed message or command again, as a new one at the end.
pub fn retry(store: &mut Store, failed: &Id, id: &Id) -> Result<()> {
    let old = store.operations()?;
    let old = old.iter().find(|old| old.id == failed.as_str());
    let old = old.ok_or(Error::Invalid("retry"))?;
    let submission = Submission {
        id: id.as_str(),
        stream: &old.stream,
        payload: &old.payload,
        replaces: Some(failed.as_str()),
        draft: None,
    };
    store.enqueue(&submission)?;
    Ok(())
}

/// Hands over what [`Outbox::due`] found. `leave` gives an operation to the
/// connection and says whether it left. `left` is [`Store::sent`]. The store
/// isn't needed while `leave` runs, so that an answer can use it.
pub fn send(due: Vec<Next>, mut leave: impl FnMut(Next) -> bool, mut left: impl FnMut(&Id)) {
    for next in due {
        let id = next.call.op.clone();
        // Too many are on their way. The rest leaves after the next answer.
        if !leave(next) {
            return;
        }
        left(&id);
    }
}

/// What is only known until the program ends. Each account has its own.
#[derive(Default)]
pub struct Outbox {
    /// What the server said to messages that failed.
    reasons: ById<String>,
    /// The server asked for a pause until then.
    rest: u64,
}

impl Outbox {
    /// In the order of sending. A message that has arrived isn't in it.
    pub fn unsent(&self, store: &Store) -> Result<Vec<Unsent>> {
        let unsent = |operation: &Operation| {
            let (name, args) = read(operation)?;
            let id = Id::new(operation.id.clone())?;
            let failed = operation.state == OperationState::Failed;
            let reason = || {
                self.reasons
                    .get(&id)
                    .map_or(UNKNOWN, String::as_str)
                    .to_owned()
            };
            Some(Unsent {
                failed: failed.then(reason),
                message: SendMessage::deserialize(&args)
                    .ok()
                    .filter(|_| name == SendMessage::NAME)?,
                stream: operation.stream.clone(),
                id,
            })
        };
        Ok(store.operations()?.iter().filter_map(unsent).collect())
    }

    /// The same for all other commands.
    pub fn posted(&self, store: &Store) -> Result<Vec<Posted>> {
        let posted = |operation: &Operation| {
            let (name, args) = read(operation)?;
            let id = Id::new(operation.id.clone())?;
            let failed = operation.state == OperationState::Failed;
            let reason = || self.reasons.get(&id).map_or(UNDONE, String::as_str);
            (name != SendMessage::NAME).then(|| Posted {
                failed: failed.then(|| reason().to_owned()),
                stream: operation.stream.clone(),
                name,
                args,
                id: id.clone(),
            })
        };
        Ok(store.operations()?.iter().filter_map(posted).collect())
    }

    /// What has to leave now, in order. Give it to [`send`]. `epoch` is that of
    /// the present connection, and `now` is in milliseconds from any fixed
    /// start and never goes back. Call it once online, after each answer, after
    /// something was stored, and after [`Outbox::again`].
    pub fn due(&self, store: &mut Store, epoch: i64, now: u64) -> Vec<Next> {
        if now < self.rest {
            return vec![];
        }
        // Until this says so, a restart could lose what was just written. Then
        // nothing is due either.
        let _ = store.confirm_save();
        let due = store.due(epoch).ok().flatten().unwrap_or_default();
        let operations = store.operations().unwrap_or_default();
        let mut begun = BTreeSet::new();
        let first: BTreeSet<&str> = operations
            .iter()
            .filter(|o| {
                o.state != OperationState::Failed
                    && !begun.contains(&o.stream)
                    // It is never sent, so nothing waits for it.
                    && read(o).is_some()
                    && begun.insert(&o.stream)
            })
            .map(|o| o.id.as_str())
            .collect();
        let next = |transmission: &Transmission| {
            let operation = transmission.operation();
            let (name, args) = read(operation)?;
            Some(Next {
                call: Call {
                    op: Id::new(operation.id.clone())?,
                    epoch: operation.epoch,
                    name,
                    args,
                },
                check: matches!(transmission, Transmission::Check(_)),
            })
        };
        due.iter()
            .filter(|t| first.contains(t.operation().id.as_str()))
            .filter_map(next)
            .collect()
    }

    /// When to call [`Outbox::due`] again, if anything waits. An answer can get
    /// lost, and a pause ends without anyone saying so.
    pub fn again(&self, now: u64) -> Duration {
        match self.rest.saturating_sub(now) {
            0 => LOOK,
            rest => Duration::from_millis(rest),
        }
    }

    /// Takes an answer. False if it changes nothing, because it belongs to
    /// another command or says nothing about the message itself.
    pub fn answered(&mut self, store: &mut Store, op: &Id, answer: Answer<'_>, now: u64) -> bool {
        let reply = match answer {
            Answer::Done(output) => {
                // An older copy of the server's answer is as good.
                Reply::Acknowledged(Sent::deserialize(output).map_or(0, |sent| sent.seq))
            }
            Answer::Absent => Reply::Absent,
            Answer::Failed(failure) => match failure.code {
                Code::Expired => Reply::Expired,
                // The store's own timer sends it again.
                Code::Unavailable | Code::SignInRequired => return false,
                Code::RateLimited => {
                    let own = |o: &Operation| o.id == op.as_str();
                    if store.operations().is_ok_and(|o| o.iter().any(own)) {
                        let pause = failure.retry_after_ms.unwrap_or(PAUSE);
                        self.rest = now.saturating_add(pause);
                    }
                    return false;
                }
                _ => Reply::Conflict,
            },
        };
        let changed = store.resolve(op.as_str(), reply).is_some();
        if let (true, Reply::Conflict, Answer::Failed(failure)) = (changed, reply, answer) {
            self.reasons.insert(op.clone(), failure.message.clone());
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_storage::{
        Account, Clock, KeyError, MemoryBackend, Options, SecretVault, VaultKeys,
    };
    use std::{
        collections::BTreeMap,
        sync::{
            Arc, Mutex,
            atomic::{AtomicU64, Ordering},
        },
    };
    use zeroize::Zeroizing;

    #[derive(Clone, Default)]
    struct Time(Arc<AtomicU64>);
    impl Time {
        fn now(&self) -> u64 {
            self.0.load(Ordering::Relaxed)
        }
        fn pass(&self, milliseconds: u64) {
            self.0.fetch_add(milliseconds, Ordering::Relaxed);
        }
    }
    impl Clock for Time {
        fn unix_ms(&self) -> u64 {
            1_800_000_000_000 + self.now()
        }
        fn monotonic(&self) -> Duration {
            Duration::from_millis(self.now())
        }
    }

    #[derive(Default)]
    struct Vault(Mutex<BTreeMap<String, Vec<u8>>>);
    impl SecretVault for Vault {
        fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .get(name)
                .cloned()
                .map(Zeroizing::new))
        }
        fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
            self.0.lock().unwrap().insert(name.into(), secret.into());
            Ok(())
        }
        fn delete(&self, name: &str) -> Result<(), KeyError> {
            self.0.lock().unwrap().remove(name);
            Ok(())
        }
    }

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    fn message(channel: &str, body: &str) -> SendMessage {
        serde_json::from_value(json!({"channel": channel, "body": body})).unwrap()
    }

    fn failure(code: Code, retry_after_ms: Option<u64>) -> Failure {
        Failure {
            code,
            message: "Not here.".into(),
            retry_after_ms,
        }
    }

    fn waits(body: &str) -> (String, Option<String>) {
        (body.into(), None)
    }

    struct Client {
        store: Store,
        outbox: Outbox,
        time: Time,
    }

    impl Client {
        /// With messages named like `a1`, whose first letter is the channel.
        fn with(names: &[&str]) -> Self {
            let time = Time::default();
            let mut store = Store::open_with_clock(
                MemoryBackend::default(),
                VaultKeys(Vault::default()),
                Account::new("https://fixture.test", "mira").unwrap(),
                Options::default(),
                time.clone(),
            )
            .unwrap();
            store.authorize().unwrap();
            for name in names {
                save(&mut store, &id(name), &message(&name[..1], name), None).unwrap();
            }
            Self {
                store,
                outbox: Outbox::default(),
                time,
            }
        }

        /// Sends what is due while there is `room`. A check begins with `?`.
        fn pump(&mut self, epoch: i64, room: usize) -> Vec<String> {
            let mut sent = vec![];
            let due = self.outbox.due(&mut self.store, epoch, self.time.now());
            let leave = |next: Next| {
                let fits = sent.len() < room;
                if fits {
                    let mark = if next.check { "?" } else { "" };
                    sent.push(format!("{mark}{}", next.call.op));
                }
                fits
            };
            send(due, leave, |id| self.store.sent(id.as_str()));
            sent
        }

        fn answer(&mut self, op: &str, answer: Answer<'_>) -> bool {
            let now = self.time.now();
            self.outbox.answered(&mut self.store, &id(op), answer, now)
        }

        fn done(&mut self, op: &str) {
            let sent = json!({"id": "m", "seq": 7, "at": 1});
            assert!(self.answer(op, Answer::Done(&sent)));
        }

        fn unsent(&self) -> Vec<(String, Option<String>)> {
            let unsent = self.outbox.unsent(&self.store).unwrap();
            unsent
                .into_iter()
                .map(|one| (one.message.body, one.failed))
                .collect()
        }
    }

    #[test]
    fn one_message_of_each_conversation_is_on_its_way() {
        let mut client = Client::with(&["a1", "a2", "b1", "a3", "b2"]);
        assert_eq!(client.pump(1, 8), ["a1", "b1"]);
        assert!(client.pump(1, 8).is_empty());
        client.done("b1");
        assert_eq!(client.pump(1, 8), ["b2"]);
        client.done("a1");
        assert_eq!(client.pump(1, 8), ["a2"]);
        client.done("a2");
        client.done("b2");
        assert_eq!(client.pump(1, 8), ["a3"]);
        client.done("a3");
        assert!(client.unsent().is_empty());
    }

    #[test]
    fn a_message_refused_for_the_limit_holds_the_later_ones() {
        let mut client = Client::with(&["a1", "a2", "b1"]);
        assert_eq!(client.pump(1, 8), ["a1", "b1"]);
        let limit = failure(Code::RateLimited, Some(3000));
        assert!(!client.answer("a1", Answer::Failed(&limit)));
        client.done("b1");
        // It is still waiting, and hasn't failed.
        assert_eq!(client.unsent(), [waits("a1"), waits("a2")]);
        let again = client.outbox.again(client.time.now());
        assert_eq!(again, Duration::from_millis(3000));
        client.time.pass(2999);
        assert!(client.pump(1, 8).is_empty());
        client.time.pass(1);
        assert_eq!(client.pump(1, 8), ["a1"]);
        assert_eq!(client.outbox.again(client.time.now()), LOOK);
        // An answer that never came is the same.
        client.time.pass(800);
        assert_eq!(client.pump(1, 8), ["a1"]);
        client.done("a1");
        assert_eq!(client.pump(1, 8), ["a2"]);
    }

    #[test]
    fn a_busy_server_changes_nothing() {
        let mut client = Client::with(&["a1", "a2"]);
        assert_eq!(client.pump(1, 8), ["a1"]);
        let busy = failure(Code::Unavailable, None);
        assert!(!client.answer("a1", Answer::Failed(&busy)));
        assert!(client.pump(1, 8).is_empty());
        client.time.pass(800);
        assert_eq!(client.pump(1, 8), ["a1"]);
    }

    #[test]
    fn what_finds_no_room_is_still_due() {
        let mut client = Client::with(&["a1", "b1", "c1"]);
        assert!(client.pump(1, 0).is_empty());
        assert_eq!(client.pump(1, 1), ["a1"]);
        // Not after a pause, but as soon as there is room.
        assert_eq!(client.pump(1, 8), ["b1", "c1"]);
    }

    #[test]
    fn a_failed_message_says_why_and_can_be_tried_again() {
        let mut client = Client::with(&["a1", "a2"]);
        client.pump(1, 8);
        let refused = failure(Code::Denied, None);
        assert!(client.answer("a1", Answer::Failed(&refused)));
        assert_eq!(
            client.unsent(),
            [("a1".to_owned(), Some("Not here.".to_owned())), waits("a2")]
        );
        // It holds nobody up.
        assert_eq!(client.pump(1, 8), ["a2"]);
        retry(&mut client.store, &id("a1"), &id("a3")).unwrap();
        assert_eq!(client.unsent(), [waits("a2"), waits("a1")]);
        assert!(client.pump(1, 8).is_empty());
        client.done("a2");
        assert_eq!(client.pump(1, 8), ["a3"]);
        // Only what failed can be tried again, and only once.
        assert!(retry(&mut client.store, &id("a1"), &id("a4")).is_err());
        assert!(retry(&mut client.store, &id("a3"), &id("a4")).is_err());
    }

    #[test]
    fn an_expired_message_is_asked_about_before_the_next_one_leaves() {
        let mut client = Client::with(&["a1", "a2"]);
        assert_eq!(client.pump(1, 8), ["a1"]);
        client.time.pass(800);
        let expired = failure(Code::Expired, None);
        assert!(client.answer("a1", Answer::Failed(&expired)));
        assert_eq!(client.pump(2, 8), ["?a1"]);
        assert!(client.answer("a1", Answer::Absent));
        assert!(client.pump(2, 8).is_empty());
        client.time.pass(800);
        assert_eq!(client.pump(2, 8), ["a1"]);
    }

    #[test]
    fn answers_to_other_commands_change_nothing() {
        let mut client = Client::with(&["a1"]);
        let limit = failure(Code::RateLimited, Some(60_000));
        for answer in [
            Answer::Done(&Value::Null),
            Answer::Failed(&limit),
            Answer::Absent,
        ] {
            assert!(!client.answer("other", answer));
        }
        assert_eq!(client.pump(1, 8), ["a1"]);
    }

    #[test]
    fn an_unreadable_operation_holds_nothing_up() {
        let mut client = Client::with(&[]);
        let broken = Submission {
            id: "a1",
            stream: "chat:a",
            payload: b"{}",
            replaces: None,
            draft: None,
        };
        client.store.enqueue(&broken).unwrap();
        save(&mut client.store, &id("a2"), &message("a", "a2"), None).unwrap();
        assert_eq!(client.pump(1, 8), ["a2"]);
        assert_eq!(client.unsent(), [waits("a2")]);
    }

    #[test]
    fn a_message_is_stored_as_the_command_that_it_is() {
        let mut client = Client::with(&["a1"]);
        let stored = client.store.operations().unwrap().remove(0);
        assert_eq!(stored.stream, "chat:a");
        let saved: Value = serde_json::from_slice(&stored.payload).unwrap();
        let args = serde_json::to_value(message("a", "a1")).unwrap();
        assert_eq!(saved, json!({"name": "chat.send", "args": args}));
        let next = client.outbox.due(&mut client.store, 5, 0).remove(0);
        assert_eq!(next.call.args, args);
        assert_eq!((next.call.epoch, next.check), (5, false));
    }
}
