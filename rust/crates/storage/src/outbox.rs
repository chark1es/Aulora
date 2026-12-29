//! The durable, ordered outbox. Its rules are the ones in
//! `rust/crates/sync/README.md`, over opaque operations.
use crate::{
    DraftSave, Error, Result, Store,
    backend::{CommitError, Write},
    cipher::jitter,
    codec::{Reader, Writer},
    store::OUTBOX,
};
use std::{collections::BTreeSet, time::Duration};

/// Automatic requeues after Absent. The next Absent fails the operation.
pub const MAX_RETRIES: u8 = 5;
/// Largest operation, in bytes. The server closes the connection on a larger
/// frame, so one would wait here for good and hold up all that come after it.
pub const MAX_PAYLOAD: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationState {
    /// Waiting to be sent or for its reply.
    Queued,
    /// Its epoch expired. The server's history decides what happened to it.
    Checking,
    /// Not sent. Only the user can try again, as a new operation.
    Failed,
}

/// A saved operation, in the order it was enqueued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    pub id: String,
    /// The stream it belongs to, so that revoking the stream removes it.
    pub stream: String,
    pub payload: Vec<u8>,
    /// Zero until the operation is bound to a server epoch.
    pub epoch: i64,
    pub state: OperationState,
    /// Why it failed, as the caller of [`Store::fail`] numbers its reasons. Zero is none.
    pub reason: u8,
}

#[derive(Clone, Debug)]
pub struct Submission<'a> {
    /// 1 to 64 letters, digits or hyphens, new for each submission.
    pub id: &'a str,
    pub stream: &'a str,
    pub payload: &'a [u8],
    /// The failed operation this one tries again, with the same payload.
    pub replaces: Option<&'a str>,
    /// The slot and revision of the draft that was submitted. It's cleared in
    /// the same transaction, unless another view changed it since.
    pub draft: Option<(&'a str, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    Durable,
    /// This session has no durable storage. A restart loses the operation.
    MemoryOnly,
    /// The operation may not survive a restart. Nothing is transmitted until
    /// `confirm_save` succeeds. A [`crate::DeferredBackend`] always starts here.
    Uncertain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transmission {
    Send(Operation),
    /// Ask the server's history about this operation. Its epoch is the one that it was sent
    /// under. Ask with that of the present connection, because the server takes no other.
    Check(Operation),
}

impl Transmission {
    pub fn operation(&self) -> &Operation {
        let (Self::Send(operation) | Self::Check(operation)) = self;
        operation
    }
}

/// The server's answer to one operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Committed, now or earlier, at this sequence.
    Acknowledged(i64),
    Conflict,
    Expired,
    Absent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Place the message at this sequence. This doesn't advance the cursor.
    Acknowledged(i64),
    Changed(OperationState),
}

#[derive(Clone)]
struct Entry {
    operation: Operation,
    ordinal: i64,
    retries: u8,
    retry_at: Option<Duration>,
    sent_here: bool,
}

impl Entry {
    fn new(submission: &Submission<'_>, ordinal: i64) -> Self {
        Self {
            operation: Operation {
                id: submission.id.into(),
                stream: submission.stream.into(),
                payload: submission.payload.into(),
                // Zero is local only. A server epoch is bound durably before
                // the first transmission.
                epoch: 0,
                state: OperationState::Queued,
                reason: 0,
            },
            ordinal,
            retries: 0,
            retry_at: None,
            sent_here: false,
        }
    }

    fn delay_retry(&mut self, now: Duration) {
        let base = 600_u64 << (self.retries - 1);
        self.retry_at = Some(now + Duration::from_millis(base + jitter(base / 3)));
    }

    fn transition(&mut self, state: OperationState, now: Duration) {
        self.sent_here = false;
        self.retry_at = None;
        self.operation.state = state;
        if state == OperationState::Queued {
            if self.retries == MAX_RETRIES {
                self.operation.state = OperationState::Failed;
                return;
            }
            self.retries += 1;
            self.operation.epoch = 0;
            self.delay_retry(now);
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Writer::default();
        out.str(&self.operation.id);
        out.str(&self.operation.stream);
        out.bytes(&self.operation.payload);
        out.i64(self.operation.epoch);
        out.u8(match self.operation.state {
            OperationState::Queued => 0,
            OperationState::Checking => 1,
            OperationState::Failed => 2,
        });
        out.u8(self.retries);
        if self.operation.reason != 0 {
            out.u8(self.operation.reason);
        }
        out.finish()
    }

    fn decode(ordinal: i64, record: &[u8], now: Duration) -> Result<Self> {
        const BAD: Error = Error::Damaged("outbox entry");
        let mut input = Reader::new(record);
        let mut operation = Operation {
            id: input.string()?,
            stream: input.string()?,
            payload: input.bytes()?.to_vec(),
            epoch: input.i64()?,
            state: match input.u8()? {
                0 => OperationState::Queued,
                1 => OperationState::Checking,
                2 => OperationState::Failed,
                _ => return Err(BAD),
            },
            reason: 0,
        };
        let retries = input.u8()?;
        // Most have none, and so do all from before there were any.
        if !input.is_over() {
            operation.reason = input.u8()?;
        }
        input.end()?;
        let unbound = operation.epoch == 0;
        if retries > MAX_RETRIES
            || operation.epoch < 0
            || (unbound && operation.state == OperationState::Checking)
        {
            return Err(BAD);
        }
        let mut entry = Self {
            operation,
            ordinal,
            retries,
            retry_at: None,
            sent_here: false,
        };
        // A restart keeps the count and starts this delay again.
        if entry.operation.state == OperationState::Queued && retries > 0 {
            entry.delay_retry(now);
        }
        Ok(entry)
    }
}

#[derive(Default)]
pub(crate) struct Outbox {
    entries: Vec<Entry>,
    /// Entries whose stored record is behind this copy.
    unsaved: BTreeSet<String>,
    awaiting_save: bool,
    /// The latest change that has to be durable before the next send.
    change: u64,
}

impl Outbox {
    pub fn is_saved(&self) -> bool {
        self.unsaved.is_empty()
    }

    pub fn all(&self) -> impl Iterator<Item = &Operation> {
        self.entries.iter().map(|entry| &entry.operation)
    }

    pub fn depends_on(&mut self, change: u64) {
        self.change = change;
    }

    pub fn saved(&mut self) {
        self.unsaved.clear();
    }

    pub fn reconnected(&mut self) {
        for entry in &mut self.entries {
            entry.sent_here = false;
        }
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.operation.id == id)
    }

    fn remove(&mut self, index: usize) -> Entry {
        let entry = self.entries.remove(index);
        self.unsaved.insert(entry.operation.id.clone());
        entry
    }

    pub fn remove_stream(&mut self, stream: &str) -> Vec<String> {
        let mut removed = vec![];
        while let Some(index) = self
            .entries
            .iter()
            .position(|e| e.operation.stream == stream)
        {
            removed.push(self.remove(index).operation.id);
        }
        removed
    }

    pub fn streams(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.operation.stream.as_str())
    }

    /// Current-epoch operations pipeline on one ordered connection. After a
    /// reconnect the unresolved prefix goes first, whatever its retry timer.
    fn batch(&self, epoch: i64, now: Duration) -> Vec<Transmission> {
        let mut ready = vec![];
        for entry in &self.entries {
            let operation = &entry.operation;
            if operation.state == OperationState::Failed {
                continue;
            }
            let barrier = operation.state != OperationState::Queued || operation.epoch != epoch;
            if entry.retry_at.is_none_or(|at| now >= at) {
                ready.push(if operation.state == OperationState::Queued {
                    Transmission::Send(operation.clone())
                } else {
                    Transmission::Check(operation.clone())
                });
            } else if !entry.sent_here {
                break;
            }
            if barrier {
                break;
            }
        }
        ready
    }
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl Store {
    pub(crate) fn load_outbox(&mut self) -> Result<()> {
        let now = self.clock.monotonic();
        let mut entries: Vec<Entry> = vec![];
        for (ordinal, record) in self.read_all(OUTBOX, self.scope("device", "outbox")?)? {
            entries.push(Entry::decode(ordinal, &record, now)?);
        }
        self.outbox = Outbox {
            entries,
            ..Outbox::default()
        };
        Ok(())
    }

    pub(crate) fn outbox_writes(&self) -> Result<Vec<Write>> {
        if self.outbox.unsaved.is_empty() {
            return Ok(vec![]);
        }
        let scope = self.scope("device", "outbox")?;
        self.outbox
            .unsaved
            .iter()
            .map(|id| {
                let at = self.address(OUTBOX, scope, id)?;
                match self.outbox.find(id) {
                    Some(index) => {
                        let entry = &self.outbox.entries[index];
                        self.put(at, entry.ordinal, &entry.encode())
                    }
                    None => Ok(Write::Delete(at)),
                }
            })
            .collect()
    }

    /// Unresolved operations in order. Show them as pending or failed.
    pub fn operations(&self) -> Result<Vec<Operation>> {
        self.readable()?;
        Ok(self
            .outbox
            .entries
            .iter()
            .map(|e| e.operation.clone())
            .collect())
    }

    /// Saves an operation at the tail. An error means that it isn't saved and
    /// won't be sent.
    pub fn enqueue(&mut self, submission: &Submission<'_>) -> Result<Saved> {
        self.readable()?;
        let Submission {
            id,
            stream,
            payload,
            replaces,
            draft,
        } = *submission;
        if !valid_id(id) || self.outbox.find(id).is_some() {
            return Err(Error::Invalid("operation ID"));
        }
        if payload.is_empty() || payload.len() > MAX_PAYLOAD {
            return Err(Error::Invalid("operation payload"));
        }
        self.known_stream(stream)?;
        let replaced = match replaces {
            None => None,
            Some(old) => Some(
                self.outbox
                    .entries
                    .iter()
                    .position(|e| {
                        let operation = &e.operation;
                        operation.id == old
                            && operation.stream == stream
                            && operation.payload == payload
                            && operation.state == OperationState::Failed
                    })
                    .ok_or(Error::Invalid("retry"))?,
            ),
        };
        let kept = self.outbox.entries.len() - usize::from(replaced.is_some());
        if kept >= self.options.outbox {
            return Err(Error::Full);
        }
        let cleared = match draft {
            Some((slot, revision)) => self.submitted_draft(stream, slot, revision)?,
            None => None,
        };

        let before = (self.outbox.entries.clone(), self.outbox.unsaved.clone());
        if let Some(index) = replaced {
            self.outbox.remove(index);
        }
        let ordinal = self.outbox.entries.last().map_or(1, |e| e.ordinal + 1);
        self.outbox.unsaved.insert(id.into());
        self.outbox.entries.push(Entry::new(submission, ordinal));
        let writes: Vec<_> = cleared.into_iter().collect();
        let takes = draft.filter(|_| !writes.is_empty());
        let result = self.commit(writes.clone());
        if let Some((slot, _)) = takes
            && !matches!(result, Err(CommitError::Rejected(_)))
        {
            // The operation has its words now.
            self.forget_risk(stream, slot);
        }
        match result {
            Ok(()) if !self.backend.durable() => Ok(Saved::MemoryOnly),
            Ok(()) if self.outbox_durable() => Ok(Saved::Durable),
            Ok(()) => {
                self.outbox.awaiting_save = true;
                Ok(Saved::Uncertain)
            }
            Err(CommitError::Rejected(error)) => {
                (self.outbox.entries, self.outbox.unsaved) = before;
                Err(error)
            }
            Err(CommitError::Uncertain(_)) => {
                self.carried.extend(writes);
                self.outbox.awaiting_save = true;
                Ok(Saved::Uncertain)
            }
        }
    }

    fn outbox_durable(&self) -> bool {
        self.backend.confirmed() >= self.outbox.change
    }

    /// Retries an uncertain save, or fails with `Unconfirmed` until `written`
    /// covers it. `false` means that denial superseded it. Tell the user that
    /// the operation is saved before the next `due`.
    pub fn confirm_save(&mut self) -> Result<bool> {
        if self.denied() {
            return Ok(false);
        }
        self.commit(vec![])?;
        if !self.outbox_durable() {
            return Err(Error::Unconfirmed);
        }
        self.outbox.awaiting_save = false;
        Ok(true)
    }

    /// What to transmit now, in order, on a connection that `authorize`
    /// accepted. Every new operation is durably bound to `epoch` first. `None`
    /// means that something isn't durable yet: a save to confirm, or pending
    /// writes to store. After an error, back off and call this again.
    pub fn due(&mut self, epoch: i64) -> Result<Option<Vec<Transmission>>> {
        if self.denied() {
            return Err(Error::Denied);
        }
        if epoch <= 0 {
            return Err(Error::Invalid("retry epoch"));
        }
        if self.outbox.awaiting_save {
            return Ok(None);
        }
        // An unsaved decision must be durable before anything depends on it.
        self.commit(vec![])?;
        let mut bound = vec![];
        for entry in &mut self.outbox.entries {
            if entry.operation.epoch == 0 {
                entry.operation.epoch = epoch;
                bound.push(entry.operation.id.clone());
            }
        }
        if !bound.is_empty() {
            self.outbox.unsaved.extend(bound.iter().cloned());
            if let Err(error) = self.commit(vec![]) {
                // Nothing was sent, so a later epoch can still be bound.
                for entry in &mut self.outbox.entries {
                    if bound.contains(&entry.operation.id) {
                        entry.operation.epoch = 0;
                    }
                }
                return Err(error.into());
            }
        }
        if !self.outbox_durable() {
            return Ok(None);
        }
        Ok(Some(self.outbox.batch(epoch, self.clock.monotonic())))
    }

    /// Call when a transmission was completely written. This starts its own
    /// 600 to 800 ms retry timer.
    pub fn sent(&mut self, id: &str) {
        let retry_at = self.clock.monotonic() + Duration::from_millis(600 + jitter(200));
        if let Some(index) = self.outbox.find(id) {
            let entry = &mut self.outbox.entries[index];
            entry.sent_here = true;
            entry.retry_at = Some(retry_at);
        }
    }

    /// Applies the server's answer. Returns `None` for an unknown operation or
    /// an answer that doesn't fit its state. If the decision can't be stored,
    /// it holds in memory and `due` stores it before the next transmission.
    pub fn resolve(&mut self, id: &str, reply: Reply) -> Option<Outcome> {
        use OperationState::{Checking, Failed, Queued};
        let index = self.outbox.find(id)?;
        let state = match reply {
            Reply::Acknowledged(sequence) => {
                self.outbox.remove(index);
                let _ = self.commit(vec![]);
                return Some(Outcome::Acknowledged(sequence));
            }
            Reply::Conflict => Failed,
            Reply::Expired => Checking,
            Reply::Absent => Queued,
        };
        let now = self.clock.monotonic();
        let entry = &mut self.outbox.entries[index];
        if !matches!(
            (entry.operation.state, state),
            (Queued, Checking | Failed) | (Checking, Queued | Failed)
        ) {
            return None;
        }
        // An unbound operation wasn't sent, so its epoch can't have expired.
        if state == Checking && entry.operation.epoch == 0 {
            return None;
        }
        entry.transition(state, now);
        let state = entry.operation.state;
        self.outbox.unsaved.insert(id.into());
        let _ = self.commit(vec![]);
        Some(Outcome::Changed(state))
    }

    /// Like [`Self::resolve`] with `Conflict`, and keeps why, also for the next start.
    pub fn fail(&mut self, id: &str, reason: u8) -> Option<Outcome> {
        let index = self.outbox.find(id)?;
        let before = std::mem::replace(&mut self.outbox.entries[index].operation.reason, reason);
        let failed = self.resolve(id, Reply::Conflict);
        if failed.is_none() {
            // It had failed already.
            self.outbox.entries[index].operation.reason = before;
        }
        failed
    }

    /// Like [`Self::resolve`] with `Acknowledged`, and puts `next` in its place in the same
    /// step, so that a restart finds one of the two. An operation that can't be one is left out.
    pub fn succeed(&mut self, id: &str, sequence: i64, next: &Submission<'_>) -> Option<Outcome> {
        let index = self.outbox.find(id)?;
        let new = !self
            .outbox
            .entries
            .iter()
            .any(|e| e.operation.id == next.id);
        let sized = (1..=MAX_PAYLOAD).contains(&next.payload.len());
        let old = self.outbox.remove(index);
        if valid_id(next.id) && new && sized && next.stream == old.operation.stream {
            self.outbox.unsaved.insert(next.id.into());
            self.outbox
                .entries
                .insert(index, Entry::new(next, old.ordinal));
        }
        let _ = self.commit(vec![]);
        Some(Outcome::Acknowledged(sequence))
    }

    /// Like [`Self::resolve`] with `Acknowledged`, and writes a text into a draft slot in the same
    /// step. For work that the server has taken and somebody else can still refuse: a restart finds
    /// it here or there, and never in neither.
    pub fn settle(
        &mut self,
        id: &str,
        sequence: i64,
        (stream, slot): (&str, &str),
        text: &str,
    ) -> Option<Outcome> {
        let index = self.outbox.find(id)?;
        let kept = self.kept_write(stream, slot, text);
        self.outbox.remove(index);
        let is_kept = kept.is_some();
        let writes: Vec<_> = kept.into_iter().collect();
        if self.commit(writes.clone()).is_err() {
            // The two still go together, with whatever is stored next. Until then the disk has the
            // operation, so nothing is lost.
            self.carried.extend(writes);
        } else if is_kept {
            self.note_draft(stream, slot, text, &Ok(DraftSave::Saved(0)));
        }
        Some(Outcome::Acknowledged(sequence))
    }

    /// Removes a failed operation that the user gave up on.
    pub fn discard(&mut self, id: &str) -> Result<()> {
        self.readable()?;
        let index = self
            .outbox
            .find(id)
            .filter(|i| self.outbox.entries[*i].operation.state == OperationState::Failed)
            .ok_or(Error::Invalid("discard"))?;
        self.outbox.remove(index);
        Ok(self.commit(vec![])?)
    }
}
