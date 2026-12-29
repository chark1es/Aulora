//! Cached server state. Each stream's records, search entries and cursor
//! commit together.
use crate::{
    Error, Result, Store,
    backend::{Range, Table, Write},
    codec::{Reader, Writer},
    search::{Document, SearchText},
    store::{FIRST_COLLECTION, MARKER, STREAM},
};
use std::collections::{BTreeSet, HashMap};

/// A kind of cached record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Collection(u8);

impl Collection {
    /// The only searchable collection. A key is a message ID.
    pub const MESSAGES: Self = Self(0);
    /// Names, sizes and types of attachments, not their content.
    pub const ATTACHMENTS: Self = Self(1);
    /// Channels, members and other workspace state.
    pub const ENTITIES: Self = Self(2);

    /// For a feature's own records. Numbers below 16 are reserved. Never
    /// reuse a number for a different format.
    pub const fn custom(number: u8) -> Option<Self> {
        if number >= 16 && number < 200 {
            Some(Self(number))
        } else {
            None
        }
    }

    fn table(self) -> Table {
        Table(FIRST_COLLECTION + self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub key: String,
    /// Grows with every change to this record. An older or equal revision
    /// never replaces a newer one, so use the stream sequence of the change.
    pub revision: i64,
    /// Sort order in its collection. It's visible at rest, so use a sequence
    /// or another number that says nothing about the content.
    pub position: i64,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Put {
        collection: Collection,
        record: Record,
        /// Text to search for, in [`Collection::MESSAGES`] only. `None`
        /// removes the message from the index.
        search: Option<SearchText>,
    },
    /// Leaves a marker, so that an older page can't bring the record back.
    Delete {
        collection: Collection,
        key: String,
        revision: i64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Sequence in its stream, without gaps.
    pub seq: i64,
    pub changes: Vec<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use = "a gap needs a new snapshot"]
pub struct Applied {
    /// The stored cursor after this call.
    pub cursor: Option<i64>,
    /// An event is missing. Everything before it was applied. Request a
    /// snapshot for the rest.
    pub gap: bool,
}

/// Where a page of records starts.
#[derive(Clone, Copy, Debug)]
pub enum Edge<'a> {
    Oldest,
    Newest,
    After(&'a Record),
    Before(&'a Record),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use = "an unconfirmed purge has to be repeated"]
pub struct Purged {
    /// The user's own unsent operations that went with the streams. Say so.
    pub operations: Vec<String>,
    /// False when the deletion may not be durable. The streams stay hidden.
    /// Show [`crate::CLEAR_FAILED`] and call `purge` again. With a
    /// [`crate::DeferredBackend`], first store the pending writes.
    pub confirmed: bool,
}

/// What a stream needs besides its records.
#[derive(Clone, Default)]
pub(crate) struct Stream {
    pub cursor: Option<i64>,
    /// Head of the latest snapshot. Pages read before it can hold records
    /// that were deleted unseen.
    pub base: i64,
    pub backfill: Backfill,
    /// Access was revoked. The entry stays until everything else is deleted.
    pub revoked: bool,
    /// Whether the store holds an entry for it, so that `retain` finds it.
    pub stored: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Backfill {
    /// Opaque server cursor of the next archive page.
    pub next: Option<Vec<u8>>,
    pub done: bool,
    pub indexed: u64,
    pub total: Option<u64>,
}

/// Changes collected for one commit.
#[derive(Default)]
struct Batch {
    writes: Vec<Write>,
    documents: Vec<Document>,
    revisions: HashMap<(Collection, String), i64>,
}

fn valid_name(name: &str) -> bool {
    (1..=256).contains(&name.len()) && !name.contains('\0')
}

impl Store {
    pub(crate) fn load_streams(&mut self) -> Result<()> {
        for (_, record) in self.read_all(STREAM, self.scope("device", "streams")?)? {
            let mut input = Reader::new(&record);
            let name = input.string()?;
            let stream = Stream {
                cursor: input.option(Reader::i64)?,
                base: input.i64()?,
                backfill: Backfill {
                    next: input.option(|r| r.bytes().map(<[u8]>::to_vec))?,
                    done: input.u8()? != 0,
                    indexed: input.u64()?,
                    total: input.option(Reader::u64)?,
                },
                revoked: input.u8()? != 0,
                stored: true,
            };
            input.end()?;
            if stream.revoked {
                self.unpurged.insert(name);
            } else {
                self.streams.insert(name, stream);
            }
        }
        Ok(())
    }

    pub(crate) fn stream_write(&self, name: &str, stream: &Stream) -> Result<Write> {
        let at = self.address(STREAM, self.scope("device", "streams")?, name)?;
        let mut out = Writer::default();
        out.str(name);
        out.option(stream.cursor, Writer::i64);
        out.i64(stream.base);
        out.option(stream.backfill.next.as_deref(), Writer::bytes);
        out.u8(u8::from(stream.backfill.done));
        out.u64(stream.backfill.indexed);
        out.option(stream.backfill.total, Writer::u64);
        out.u8(u8::from(stream.revoked));
        self.put(at, 0, &out.finish())
    }

    /// Fails for a stream whose purge isn't confirmed.
    pub(crate) fn available(&self, stream: &str) -> Result<()> {
        if !valid_name(stream) {
            return Err(Error::Invalid("stream"));
        }
        if self.unpurged.contains(stream) {
            return Err(Error::Denied);
        }
        Ok(())
    }

    /// Lists the stream in the store with the next commit.
    pub(crate) fn known_stream(&mut self, stream: &str) -> Result<()> {
        self.available(stream)?;
        if !self.streams.contains_key(stream) {
            self.streams.insert(stream.into(), Stream::default());
        }
        Ok(())
    }

    /// Resume the stream after this sequence. `None` needs a snapshot.
    pub fn cursor(&self, stream: &str) -> Result<Option<i64>> {
        self.readable()?;
        self.available(stream)?;
        Ok(self.streams.get(stream).and_then(|s| s.cursor))
    }

    /// Applies events in order and moves the cursor in one transaction.
    /// Events at or before the cursor are skipped, so a repeated delivery
    /// changes nothing. If this returns an error, deliver them again. If the
    /// error is `Damaged`, request a snapshot instead.
    pub fn apply(&mut self, stream: &str, events: &[Event]) -> Result<Applied> {
        self.readable()?;
        self.available(stream)?;
        let missing = Applied {
            cursor: None,
            gap: true,
        };
        // This can restart the archive of a damaged index, so load it before
        // copying the stream's state.
        self.load_index(stream)?;
        let Some(state) = self.streams.get(stream) else {
            return Ok(missing);
        };
        let Some(start) = state.cursor else {
            return Ok(missing);
        };
        let mut state = state.clone();
        let mut cursor = start;
        let mut gap = false;
        let mut batch = Batch::default();
        for event in events {
            if event.seq <= cursor {
                continue;
            }
            if event.seq - 1 != cursor {
                gap = true;
                break;
            }
            for change in &event.changes {
                self.add(stream, &mut batch, change, false)?;
            }
            cursor = event.seq;
        }
        if cursor != start {
            state.cursor = Some(cursor);
            self.finish_batch(stream, batch, state)?;
        }
        Ok(Applied {
            cursor: Some(cursor),
            gap,
        })
    }

    /// Replaces everything cached for the stream with the server's state at
    /// `head`. The search index starts again too, because the deletions
    /// between the old cursor and `head` are unknown.
    pub fn snapshot(&mut self, stream: &str, head: i64, changes: &[Change]) -> Result<()> {
        self.readable()?;
        // The server grants access again. The old content still has to go.
        if self.unpurged.contains(stream) {
            let _ = self.purge(&[]);
            if self.unpurged.contains(stream) {
                return Err(Error::ClearFailed);
            }
        }
        self.available(stream)?;
        if head < 0 {
            return Err(Error::Invalid("snapshot head"));
        }
        let mut batch = Batch::default();
        for kind in ["records", "search"] {
            let scope = self.scope(kind, stream)?;
            batch.writes.push(Write::DeleteScope(scope));
        }
        for change in changes {
            self.add(stream, &mut batch, change, true)?;
        }
        let state = Stream {
            cursor: Some(head),
            base: head,
            ..Stream::default()
        };
        // Index into an empty channel. If the commit fails, the next use
        // loads the old one from disk again.
        self.search.reset(stream);
        let result = self.finish_batch(stream, batch, state);
        if result.is_err() {
            self.search.forget(stream);
        }
        result
    }

    /// Caches a page of older records that the server read at sequence
    /// `as_of`. Newer cached records and deletion markers win.
    pub fn history(&mut self, stream: &str, as_of: i64, changes: &[Change]) -> Result<()> {
        self.readable()?;
        self.load_index(stream)?;
        let state = self.current(stream, as_of)?;
        let mut batch = Batch::default();
        for change in changes {
            self.add(stream, &mut batch, change, false)?;
        }
        self.finish_batch(stream, batch, state)
    }

    /// The stream's state, unless a page is older than its snapshot.
    pub(crate) fn current(&self, stream: &str, as_of: i64) -> Result<Stream> {
        self.streams
            .get(stream)
            .filter(|s| s.cursor.is_some() && as_of >= s.base)
            .cloned()
            .ok_or(Error::Stale)
    }

    fn finish_batch(&mut self, stream: &str, batch: Batch, mut state: Stream) -> Result<()> {
        let mut writes = batch.writes;
        let update = self.plan_index(stream, batch.documents)?;
        if let Some(update) = &update {
            writes.extend(update.writes.iter().cloned());
            state.backfill.indexed = update.indexed;
        }
        writes.push(self.stream_write(stream, &state)?);
        self.commit(writes)?;
        state.stored = true;
        self.streams.insert(stream.into(), state);
        if let Some(update) = update {
            self.search.adopt(stream, update);
        }
        Ok(())
    }

    fn revision(&self, stream: &str, collection: Collection, key: &str) -> Result<i64> {
        let scope = self.scope("records", stream)?;
        let record = self.address(collection.table(), scope, key)?;
        let marker = self.marker(stream, collection, key)?;
        let mut newest = i64::MIN;
        for at in [record, marker] {
            if let Some((_, text)) = self.read(&at)? {
                newest = newest.max(Reader::new(&text).i64()?);
            }
        }
        Ok(newest)
    }

    fn marker(
        &self,
        stream: &str,
        collection: Collection,
        key: &str,
    ) -> Result<crate::backend::Address> {
        let key = format!("{}/{key}", collection.0);
        self.address(MARKER, self.scope("records", stream)?, &key)
    }

    fn add(&self, stream: &str, batch: &mut Batch, change: &Change, empty: bool) -> Result<()> {
        let (collection, key, revision) = match change {
            Change::Put {
                collection, record, ..
            } => (*collection, &record.key, record.revision),
            Change::Delete {
                collection,
                key,
                revision,
            } => (*collection, key, *revision),
        };
        if !valid_name(key) {
            return Err(Error::Invalid("record key"));
        }
        let known = match batch.revisions.get(&(collection, key.clone())) {
            Some(known) => *known,
            None if empty => i64::MIN,
            None => self.revision(stream, collection, key)?,
        };
        if revision <= known {
            return Ok(());
        }
        batch.revisions.insert((collection, key.clone()), revision);

        let scope = self.scope("records", stream)?;
        let at = self.address(collection.table(), scope, key)?;
        let marker = self.marker(stream, collection, key)?;
        let mut out = Writer::default();
        out.i64(revision);
        let text = match change {
            Change::Put { record, search, .. } => {
                if search.is_some() && collection != Collection::MESSAGES {
                    return Err(Error::Invalid("searchable collection"));
                }
                out.str(key);
                out.bytes(&record.body);
                let write = self.put(at, record.position, &out.finish())?;
                batch.writes.extend([write, Write::Delete(marker)]);
                search.clone()
            }
            Change::Delete { .. } => {
                let write = self.put(marker, 0, &out.finish())?;
                batch.writes.extend([write, Write::Delete(at)]);
                None
            }
        };
        if collection == Collection::MESSAGES {
            batch.documents.push(Document {
                id: key.clone(),
                revision,
                text,
            });
        }
        Ok(())
    }

    fn decode_record(position: i64, text: &[u8]) -> Result<Record> {
        let mut input = Reader::new(text);
        let revision = input.i64()?;
        let record = Record {
            key: input.string()?,
            revision,
            position,
            body: input.bytes()?.to_vec(),
        };
        input.end()?;
        Ok(record)
    }

    pub fn record(
        &self,
        stream: &str,
        collection: Collection,
        key: &str,
    ) -> Result<Option<Record>> {
        self.readable()?;
        self.available(stream)?;
        let scope = self.scope("records", stream)?;
        let at = self.address(collection.table(), scope, key)?;
        self.read(&at)?
            .map(|(position, text)| Self::decode_record(position, &text))
            .transpose()
    }

    /// Up to `limit` records next to `edge`, always in ascending order.
    pub fn records(
        &self,
        stream: &str,
        collection: Collection,
        edge: Edge<'_>,
        limit: usize,
    ) -> Result<Vec<Record>> {
        self.readable()?;
        self.available(stream)?;
        let table = collection.table();
        let scope = self.scope("records", stream)?;
        let from = match edge {
            Edge::Oldest | Edge::Newest => None,
            Edge::After(record) | Edge::Before(record) => Some((
                record.position,
                self.address(table, scope, &record.key)?.key,
            )),
        };
        let descending = matches!(edge, Edge::Newest | Edge::Before(_));
        let range = Range {
            from,
            descending,
            limit,
        };
        let mut records = self
            .backend
            .list(table, &scope, range)?
            .iter()
            .map(|cell| Self::decode_record(cell.position, &self.open_cell(table, scope, cell)?))
            .collect::<Result<Vec<_>>>()?;
        if descending {
            records.reverse();
        }
        Ok(records)
    }

    /// Call when access to these streams was revoked. First stores that they
    /// are revoked, then deletes their records, search entries, drafts and
    /// unsent operations. The streams are hidden at once. If only the deletion
    /// fails, they also stay hidden after a restart, which tries again. An
    /// empty list repeats earlier purges that weren't confirmed.
    pub fn purge(&mut self, streams: &[&str]) -> Purged {
        if self.denied() {
            // Denial already hid and erased everything.
            return Purged {
                operations: vec![],
                confirmed: true,
            };
        }
        let mut operations = vec![];
        for stream in streams {
            self.unpurged.insert((*stream).to_owned());
            // Whoever wrote there hears of it from the app that purges this.
            self.refused.retain(|(of, _)| of != stream);
            self.streams.remove(*stream);
            self.search.forget(stream);
            operations.extend(self.outbox.remove_stream(stream));
        }
        // A separate, small commit can succeed where deleting everything
        // fails, and it covers a crash in between.
        let _ = self.store_revoked(streams);
        let purged = self.purge_stored().is_ok();
        if purged {
            self.unpurged.clear();
        }
        Purged {
            operations,
            // A store that waits for its key can still hold the streams.
            confirmed: purged && self.settled() && !self.waiting(),
        }
    }

    fn store_revoked(&mut self, streams: &[&str]) -> Result<()> {
        let revoked = Stream {
            revoked: true,
            ..Stream::default()
        };
        let writes = streams
            .iter()
            .map(|name| self.stream_write(name, &revoked))
            .collect::<Result<_>>()?;
        Ok(self.commit(writes)?)
    }

    fn purge_stored(&mut self) -> Result<()> {
        if self.unpurged.is_empty() {
            return Ok(());
        }
        let mut writes = vec![];
        let streams = self.scope("device", "streams")?;
        for stream in &self.unpurged {
            for kind in ["records", "search", "drafts"] {
                writes.push(Write::DeleteScope(self.scope(kind, stream)?));
            }
            writes.push(Write::Delete(self.address(STREAM, streams, stream)?));
        }
        self.commit(writes)?;
        self.backend.scrub()
    }

    /// Purges every stream whose name begins with `kind`, such as `chat:`, and
    /// that isn't in `authorized`. Nothing decides about the others, because
    /// each kind has a list of its own. Call after each
    /// reconnect with the server's current list. This also finds a stream
    /// whose revocation an earlier process couldn't store at all.
    pub fn retain(&mut self, kind: &str, authorized: &BTreeSet<&str>) -> Purged {
        let revoked = self.unauthorized(kind, authorized);
        let revoked: Vec<_> = revoked.iter().map(String::as_str).collect();
        self.purge(&revoked)
    }

    /// What [`Store::retain`] would purge. Someone can still miss their drafts and unsent
    /// operations in there.
    pub fn unauthorized(&self, kind: &str, authorized: &BTreeSet<&str>) -> BTreeSet<String> {
        let all = self.streams.keys().map(String::as_str);
        all.chain(self.outbox.streams())
            .filter(|stream| stream.starts_with(kind) && !authorized.contains(stream))
            .map(str::to_owned)
            .collect()
    }
}
