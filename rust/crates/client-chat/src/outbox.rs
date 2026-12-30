//! Messages on their way. The store keeps them, their IDs and when to try
//! again, also across a restart. The connection sends each one once. This
//! decides what goes from one to the other, and what an answer means.
//!
//! **Order.** Only the first unresolved message of each conversation is on its
//! way, and the next one leaves after its answer. The server can refuse a
//! message, for example because of its limit, and take one that comes right
//! after it. Nobody can call that one back.
//!
//! **Copies.** A reply that goes to the channel too is one operation, which names the message
//! for the channel. That one takes its place once the server has the reply, and not before: a
//! reply that is refused leaves nothing in the channel.
use crate::ById;
use aulora_api::{
    Call, Code, Command, EPOCH_MS, Failure, Id,
    chat::{SendMessage, Sent},
};
use aulora_storage::{
    Error, Operation, OperationState, Reply, Result, Store, Submission, Transmission,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};

/// How often to look for something to send again.
const LOOK: Duration = Duration::from_millis(700);
/// How long to wait if the server is busy and doesn't say how long.
const PAUSE: u64 = 1000;
/// The server forgets what became of an operation some days after this. A connection can be half
/// a day older than its last answer.
const REMEMBERED: i64 = 2 * EPOCH_MS;
const UNCERTAIN: &str =
    "Nobody knows any more whether this arrived. Look for it before you try again.";
const UNKNOWN: &str = "This message wasn't sent.";
const UNDONE: &str = "This change wasn't saved.";

/// Why something failed, as the store keeps it. The server's own words are only here until the
/// program ends. Never give a number to something else.
mod reason {
    pub const UNCERTAIN: u8 = 1;
    pub const INVALID: u8 = 2;
    pub const DENIED: u8 = 3;
    pub const GONE: u8 = 4;
    pub const CONFLICT: u8 = 5;
}

fn reason_of(code: Code) -> u8 {
    match code {
        Code::Invalid => reason::INVALID,
        Code::Denied => reason::DENIED,
        Code::NotFound => reason::GONE,
        Code::Conflict => reason::CONFLICT,
        _ => 0,
    }
}

/// Nothing for one without a reason, and for one from a newer version.
fn sentence(reason: u8) -> Option<&'static str> {
    match reason {
        reason::UNCERTAIN => Some(UNCERTAIN),
        reason::INVALID => Some("The server couldn't take this as it is."),
        reason::DENIED => Some("You weren't allowed to do this."),
        reason::GONE => Some("What this belongs to isn't here any more, or you can't see it."),
        reason::CONFLICT => Some("Someone changed the same thing first."),
        _ => None,
    }
}

/// A message without a final answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Unsent {
    pub id: Id,
    pub message: SendMessage,
    /// The ID that the same words get in the channel, once the server has this reply.
    pub copy: Option<Id>,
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
    /// The same with the words instead of the revision, for whoever can't wait until the draft is
    /// stored: it is by the time that this is, because the store does everything in its order. What
    /// was written there since then stays.
    pub words: Option<(String, String)>,
    /// The stream that keeps it once the server has it, because somebody else can still refuse it.
    /// The text is JSON with `op`, `name`, `args` and `output`, in the slot of the operation's ID.
    /// If there is no room in the outbox, the words are there too, without an `output`.
    pub keeps: Option<String>,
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

/// What the store holds of an operation, as JSON: `{"name", "args"}`, and `"copy"` with an ID if
/// a reply goes to the channel too, and `"keeps"` with a stream: see [`Posting::keeps`].
fn write(
    name: &str,
    args: &impl Serialize,
    copy: Option<&Id>,
    keeps: Option<&str>,
) -> Option<Vec<u8>> {
    let mut saved = json!({"name": name, "args": args});
    if let Some(stream) = keeps {
        saved["keeps"] = stream.into();
    }
    if let Some(copy) = copy {
        saved["copy"] = copy.as_str().into();
    }
    serde_json::to_vec(&saved).ok()
}

fn read(operation: &Operation) -> Option<(String, Value)> {
    let mut saved: Value = serde_json::from_slice(&operation.payload).ok()?;
    let name = saved.get("name")?.as_str()?.to_owned();
    Some((name, saved.get_mut("args")?.take()))
}

/// The ID of the message for the channel, if this is a reply that goes there too.
fn copied(operation: &Operation) -> Option<Id> {
    let saved: Value = serde_json::from_slice(&operation.payload).ok()?;
    Id::new(saved.get("copy")?.as_str()?)
}

/// A reply, as it goes to the channel. It answers nothing there.
pub fn copy_of(reply: &SendMessage) -> SendMessage {
    SendMessage {
        thread: None,
        reply_to: None,
        ..reply.clone()
    }
}

/// Stores a message under a new ID. If it is a reply, `copy` is another new one for
/// [`copy_of`] it, which leaves once the server has the reply. With the draft it came from, both change in
/// one step, so that a crash leaves the draft or the message and never both or
/// neither. An error means that nothing was saved.
pub fn save(
    store: &mut Store,
    id: &Id,
    message: &SendMessage,
    copy: Option<&Id>,
    draft: Option<(&str, u64)>,
) -> Result<()> {
    let copy = copy.filter(|_| message.thread.is_some());
    let payload =
        write(SendMessage::NAME, message, copy, None).ok_or(Error::Invalid("operation payload"))?;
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
/// means that it won't leave. Then its words are still in the draft, or where [`Posting::keeps`]
/// says, but never in neither: somebody can have typed the next ones already.
pub fn post(store: &mut Store, posting: &Posting) -> Result<()> {
    let payload = write(&posting.name, &posting.args, None, posting.keeps.as_deref());
    let payload = payload.ok_or(Error::Invalid("operation payload"))?;
    let source = match &posting.words {
        None => posting.draft.clone(),
        Some((slot, words)) => {
            let there = store.draft(&posting.stream, slot)?;
            let is_same = !words.is_empty() && there.text == *words;
            is_same.then(|| (slot.clone(), there.revision))
        }
    };
    let draft = source.as_ref();
    let submission = Submission {
        id: posting.id.as_str(),
        stream: &posting.stream,
        payload: &payload,
        replaces: None,
        draft: draft.map(|(slot, revision)| (slot.as_str(), *revision)),
    };
    let Err(error) = store.enqueue(&submission) else {
        return Ok(());
    };
    if let (Some(stream), Some((slot, revision))) = (&posting.keeps, draft) {
        let text = kept(&posting.id, &posting.name, &posting.args, None);
        let from = (posting.stream.as_str(), slot.as_str(), *revision);
        // If this doesn't work either, the draft still has them.
        let _ = store.set_aside(from, (stream.as_str(), posting.id.as_str()), &text);
    }
    Err(error)
}

/// What [`Posting::keeps`] keeps. Without an `output` the server has never had it.
fn kept(op: &Id, name: &str, args: &Value, output: Option<&Value>) -> String {
    let kept = json!({"op": op, "name": name, "args": args, "output": output});
    // `Value::to_string` can indent too. That is 1.3 kB of a web page's first download, which
    // `write` doesn't need.
    serde_json::to_string(&kept).unwrap_or_default()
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

/// The server has this operation. The copy of a reply takes its place, and what somebody else can
/// still refuse goes to where it is kept.
fn acknowledge(store: &mut Store, op: &Id, sequence: i64, output: &Value) -> bool {
    // Without them nobody knows what has to follow, such as the copy of a reply. The operation
    // stays, and the server is asked for its answer again.
    let Ok(operations) = store.operations() else {
        return false;
    };
    let own = operations.iter().find(|own| own.id == op.as_str());
    let keeps = own.and_then(|own| {
        let saved: Value = serde_json::from_slice(&own.payload).ok()?;
        let stream = saved.get("keeps")?.as_str()?.to_owned();
        let (name, args) = read(own)?;
        Some((stream, kept(op, &name, &args, Some(output))))
    });
    if let Some((stream, text)) = keeps {
        let place = (stream.as_str(), op.as_str());
        return store.settle(op.as_str(), sequence, place, &text).is_some();
    }
    let copy = own.and_then(|own| {
        let id = copied(own)?;
        let (_, args) = read(own)?;
        let message = copy_of(&aulora_api::read(&args)?);
        let payload = write(SendMessage::NAME, &message, None, None)?;
        Some((id, own.stream.clone(), payload))
    });
    let Some((id, stream, payload)) = copy else {
        let reply = Reply::Acknowledged(sequence);
        return store.resolve(op.as_str(), reply).is_some();
    };
    let next = Submission {
        id: id.as_str(),
        stream: &stream,
        payload: &payload,
        replaces: None,
        draft: None,
    };
    store.succeed(op.as_str(), sequence, &next).is_some()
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
            let reason = || self.why(&id, operation, UNKNOWN);
            Some(Unsent {
                failed: failed.then(reason),
                message: aulora_api::read(&args).filter(|_| name == SendMessage::NAME)?,
                copy: copied(operation),
                stream: operation.stream.clone(),
                id,
            })
        };
        Ok(store.operations()?.iter().filter_map(unsent).collect())
    }

    fn why(&self, id: &Id, operation: &Operation, otherwise: &str) -> String {
        let said = self.reasons.get(id).map(String::as_str);
        let said = said.or_else(|| sentence(operation.reason));
        said.unwrap_or(otherwise).to_owned()
    }

    /// The same for all other commands.
    pub fn posted(&self, store: &Store) -> Result<Vec<Posted>> {
        let posted = |operation: &Operation| {
            let (name, args) = read(operation)?;
            let id = Id::new(operation.id.clone())?;
            let failed = operation.state == OperationState::Failed;
            let reason = || self.why(&id, operation, UNDONE);
            (name != SendMessage::NAME).then(|| Posted {
                failed: failed.then(reason),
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
    ///
    /// A message can end here as failed, so look at [`Outbox::unsent`] again.
    pub fn due(&self, store: &mut Store, epoch: i64, now: u64) -> Vec<Next> {
        if now < self.rest {
            return vec![];
        }
        Self::give_up_old(store, epoch);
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
            let check = matches!(transmission, Transmission::Check(_));
            Some(Next {
                call: Call {
                    op: Id::new(operation.id.clone())?,
                    // The server answers no question under an epoch that has ended. After it
                    // has answered this one, no copy from an earlier epoch can arrive.
                    epoch: if check { epoch } else { operation.epoch },
                    name,
                    args,
                },
                check,
            })
        };
        due.iter()
            .filter(|t| first.contains(t.operation().id.as_str()))
            .filter_map(next)
            .collect()
    }

    /// What was sent so long ago that the server's answer says nothing any more. "Never heard of
    /// it" would only send it a second time.
    fn give_up_old(store: &mut Store, epoch: i64) {
        let operations = store.operations().unwrap_or_default();
        let old = operations.iter().filter(|operation| {
            operation.state != OperationState::Failed
                && operation.epoch > 0
                && epoch - operation.epoch >= REMEMBERED
        });
        for operation in old {
            store.fail(&operation.id, reason::UNCERTAIN);
        }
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
                Reply::Acknowledged(aulora_api::read::<Sent>(output).map_or(0, |sent| sent.seq))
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
        let changed = match reply {
            Reply::Acknowledged(sequence) => {
                let output = match answer {
                    Answer::Done(output) => output,
                    Answer::Failed(_) | Answer::Absent => &Value::Null,
                };
                acknowledge(store, op, sequence, output)
            }
            Reply::Conflict => {
                let reason = match answer {
                    Answer::Failed(failure) => reason_of(failure.code),
                    Answer::Done(_) | Answer::Absent => 0,
                };
                store.fail(op.as_str(), reason).is_some()
            }
            reply => store.resolve(op.as_str(), reply).is_some(),
        };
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
                save(
                    &mut store,
                    &id(name),
                    &message(&name[..1], name),
                    None,
                    None,
                )
                .unwrap();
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
        // The next start has forgotten the server's words, and not what they were about.
        let later = Outbox::default().unsent(&client.store).unwrap();
        assert_eq!(later[0].failed.as_deref(), sentence(reason::DENIED));
        assert_eq!((sentence(0), sentence(200)), (None, None));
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

    /// The server refuses everything under an epoch that has ended, also a question.
    #[test]
    fn a_question_about_an_old_message_goes_out_under_the_new_epoch() {
        let mut client = Client::with(&["a1", "a2"]);
        assert_eq!(client.pump(1, 8), ["a1"]);
        client.time.pass(800);
        let expired = failure(Code::Expired, None);
        let later = 1 + EPOCH_MS;
        assert!(client.answer("a1", Answer::Failed(&expired)));
        let next = client.outbox.due(&mut client.store, later, 800).remove(0);
        assert_eq!((next.call.epoch, next.check), (later, true));
        // It arrived after all.
        client.done("a1");
        // The next one was bound to the old epoch, and never sent.
        assert_eq!(client.pump(later, 8), ["a2"]);
    }

    #[test]
    fn what_the_server_has_forgotten_is_not_sent_again_by_itself() {
        let mut client = Client::with(&["a1", "a2", "a3"]);
        assert_eq!(client.pump(1, 8), ["a1"]);
        client.time.pass(800);
        let almost = REMEMBERED;
        assert_eq!(client.pump(almost, 8), ["a1"]);
        client.time.pass(800);
        // All of them had been given to that connection.
        assert!(client.pump(almost + 1, 8).is_empty());
        let unsent = client.unsent();
        let why = Some(UNCERTAIN.to_owned());
        assert!(
            unsent.iter().all(|(_, failed)| *failed == why),
            "{unsent:?}"
        );
        // The next start knows it too.
        client.outbox = Outbox::default();
        assert_eq!(client.unsent(), unsent);
        retry(&mut client.store, &id("a1"), &id("a4")).unwrap();
        assert_eq!(client.pump(almost + 1, 8), ["a4"]);
    }

    /// Everything that is stored, with the thread that it is in.
    fn stored(client: &Client) -> Vec<(String, bool)> {
        let unsent = client.outbox.unsent(&client.store).unwrap().into_iter();
        unsent
            .map(|one| (one.id.to_string(), one.message.thread.is_some()))
            .collect()
    }

    fn reply() -> SendMessage {
        let reply = json!({"channel": "a", "body": "both", "thread": "m1", "replyTo": "m2"});
        serde_json::from_value(reply).unwrap()
    }

    #[test]
    fn an_answer_that_finds_the_store_closed_costs_no_copy() {
        let mut client = Client::with(&[]);
        save(
            &mut client.store,
            &id("a1"),
            &reply(),
            Some(&id("a2")),
            None,
        )
        .unwrap();
        assert_eq!(client.pump(1, 8), ["a1"]);
        client.time.pass(15 * 24 * 60 * 60 * 1000);
        let sent = json!({"id": "m", "seq": 7, "at": 1});
        assert!(!client.answer("a1", Answer::Done(&sent)));
        client.store.authorize().unwrap();
        // The server is asked again, and says the same.
        client.done("a1");
        assert_eq!(client.unsent().len(), 1);
    }

    #[test]
    fn a_copy_for_the_channel_waits_for_its_reply() {
        let mut client = Client::with(&[]);
        let copy = id("a2");
        save(&mut client.store, &id("a1"), &reply(), Some(&copy), None).unwrap();
        save(
            &mut client.store,
            &id("a3"),
            &message("a", "a3"),
            None,
            None,
        )
        .unwrap();
        assert_eq!(client.pump(1, 8), ["a1"]);
        assert_eq!(stored(&client), [("a1".into(), true), ("a3".into(), false)]);
        client.done("a1");
        // It comes before what was written after it.
        assert_eq!(
            stored(&client),
            [("a2".into(), false), ("a3".into(), false)]
        );
        let next = client.outbox.due(&mut client.store, 1, 0).remove(0);
        let args = serde_json::to_value(copy_of(&reply())).unwrap();
        assert_eq!((next.call.op, next.call.args), (id("a2"), args));
        client.done("a2");
        assert_eq!(client.pump(1, 8), ["a3"]);
    }

    #[test]
    fn a_command_takes_its_words_and_leaves_them_where_they_are_kept() {
        let mut client = Client::with(&[]);
        let posting = |op: &str, words: &str| Posting {
            id: id(op),
            stream: "user:mira".into(),
            name: "github.comment".into(),
            args: json!({"body": words}),
            draft: None,
            words: Some(("comment".into(), words.into())),
            keeps: Some("letters".into()),
        };
        let draft = |client: &Client| client.store.draft("user:mira", "comment").unwrap();
        let _ = client.store.save_draft("user:mira", "comment", 0, "Fine.");
        post(&mut client.store, &posting("a1", "Fine.")).unwrap();
        assert_eq!(draft(&client).text, "");
        // Somebody has typed on since these left.
        let there = draft(&client).revision;
        let _ = client
            .store
            .save_draft("user:mira", "comment", there, "And more.");
        post(&mut client.store, &posting("a2", "And")).unwrap();
        assert_eq!(draft(&client).text, "And more.");

        assert!(client.answer("a1", Answer::Done(&json!("m1"))));
        assert_eq!(client.outbox.posted(&client.store).unwrap().len(), 1);
        let kept = client.store.draft("letters", "a1").unwrap().text;
        let kept: Value = serde_json::from_str(&kept).unwrap();
        let args = json!({"body": "Fine."});
        let wanted = json!({"op": "a1", "name": "github.comment", "args": args, "output": "m1"});
        assert_eq!(kept, wanted);
        // A refused one stays in the outbox, and only there.
        let refused = failure(Code::Denied, None);
        assert!(client.answer("a2", Answer::Failed(&refused)));
        assert_eq!(client.store.drafts("letters").unwrap().texts.len(), 1);
    }

    #[test]
    fn words_without_room_are_set_aside_before_the_next_ones() {
        let names: Vec<_> = (0..32).map(|number| format!("a{number}")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let mut client = Client::with(&names);
        let _ = client.store.save_draft("user:mira", "comment", 0, "Fine.");
        let posting = Posting {
            id: id("b1"),
            stream: "user:mira".into(),
            name: "github.comment".into(),
            args: json!({"body": "Fine."}),
            draft: None,
            words: Some(("comment".into(), "Fine.".into())),
            keeps: Some("letters".into()),
        };
        assert_eq!(post(&mut client.store, &posting), Err(Error::Full));
        let draft = client.store.draft("user:mira", "comment").unwrap();
        assert_eq!(draft.text, "");
        let kept = client.store.draft("letters", "b1").unwrap().text;
        let kept: Value = serde_json::from_str(&kept).unwrap();
        assert_eq!(kept["args"]["body"], "Fine.");
        assert!(kept["output"].is_null());
    }

    #[test]
    fn a_refused_reply_leaves_nothing_in_the_channel() {
        let mut client = Client::with(&[]);
        let copy = id("a2");
        save(&mut client.store, &id("a1"), &reply(), Some(&copy), None).unwrap();
        client.pump(1, 8);
        let gone = failure(Code::NotFound, None);
        assert!(client.answer("a1", Answer::Failed(&gone)));
        assert!(client.pump(1, 8).is_empty());
        // Whoever tries it again means both.
        retry(&mut client.store, &id("a1"), &id("a3")).unwrap();
        assert_eq!(client.pump(1, 8), ["a3"]);
        client.done("a3");
        assert_eq!(client.pump(1, 8), ["a2"]);
        // A copy that fails says so by itself, and the reply is there.
        assert!(client.answer("a2", Answer::Failed(&gone)));
        assert_eq!(stored(&client), [("a2".into(), false)]);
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
        let own = message("a", "a2");
        save(&mut client.store, &id("a2"), &own, None, None).unwrap();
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
