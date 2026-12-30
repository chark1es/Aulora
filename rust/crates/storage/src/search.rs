//! On-device message search. Encrypted segments hold a small inverted index
//! each. They are decrypted into memory when a stream is first searched, so no
//! token, token hash or word count is visible at rest.
use crate::{
    Error, Result, Store, Unicode,
    backend::{Address, Write},
    cipher::jitter,
    codec::{Reader, Writer},
    projection::{Backfill, Stream},
    store::{META, SEGMENT},
    tokens::{self, Term},
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    time::Duration,
};

/// Most messages in one segment, and in one archive page.
pub const MAX_SEGMENT: usize = 1024;
/// Most index entries one search reads before it returns what it has.
pub const MAX_WORK: u64 = 4_000_000;
/// Most results in one page.
pub const MAX_HITS: usize = 200;
const MAX_BACKOFF: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchText {
    pub text: String,
    /// Ranks results across streams, newest first. Use the server's time.
    pub order: i64,
    /// The message this one replies to in a thread.
    pub thread: Option<String>,
}

/// A message from the archive. `text` is `None` for a deleted message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub id: String,
    pub revision: i64,
    pub text: Option<SearchText>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Hit {
    pub stream: String,
    /// Load it from the cache or the server, which checks access again.
    pub id: String,
    pub thread: Option<String>,
    pub order: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Results {
    pub hits: Vec<Hit>,
    /// The work limit ended this search early. Ask for a longer query.
    pub cut_short: bool,
    /// Index entries read, for tests and diagnostics.
    pub work: u64,
}

/// One archive page to request from the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackfillTask {
    pub stream: String,
    /// `None` starts at the newest message.
    pub cursor: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct ArchivePage {
    /// The server's sequence for this stream when it read the page.
    pub as_of: i64,
    pub documents: Vec<Document>,
    /// `None` after the last page.
    pub next: Option<Vec<u8>>,
    /// The server's count of messages in the stream, if it gave one.
    pub total: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub streams: usize,
    pub complete: usize,
    pub indexed: u64,
    /// Known once every stream reported its count.
    pub total: Option<u64>,
}

#[derive(Clone)]
struct Meta {
    id: String,
    revision: i64,
    order: i64,
    thread: Option<String>,
    /// Deleted messages stay without words, so that an older archive page
    /// can't bring them back.
    deleted: bool,
}

struct Entry {
    meta: Meta,
    words: Vec<String>,
}

/// Messages by ascending order, and for each word the messages that hold it.
#[derive(Default)]
struct Segment {
    metas: Vec<Meta>,
    /// All words in order, without separators.
    text: String,
    /// Where each word ends in `text` and its list ends in `postings`.
    word_ends: Vec<u32>,
    list_ends: Vec<u32>,
    postings: Vec<u32>,
}

fn small(count: usize) -> u32 {
    u32::try_from(count).expect("segments are bounded")
}

fn span(ends: &[u32], index: usize) -> std::ops::Range<usize> {
    let start = if index == 0 { 0 } else { ends[index - 1] };
    start as usize..ends[index] as usize
}

impl Segment {
    fn build(mut entries: Vec<Entry>) -> Self {
        entries.sort_by(|a, b| (a.meta.order, &a.meta.id).cmp(&(b.meta.order, &b.meta.id)));
        let mut lists: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        let mut segment = Self::default();
        for (index, entry) in entries.into_iter().enumerate() {
            for word in entry.words {
                lists.entry(word).or_default().push(small(index));
            }
            segment.metas.push(entry.meta);
        }
        for (word, list) in lists {
            segment.text.push_str(&word);
            segment.word_ends.push(small(segment.text.len()));
            segment.postings.extend(list);
            segment.list_ends.push(small(segment.postings.len()));
        }
        segment
    }

    fn word(&self, index: usize) -> &str {
        &self.text[span(&self.word_ends, index)]
    }

    fn list(&self, index: usize) -> &[u32] {
        &self.postings[span(&self.list_ends, index)]
    }

    /// The messages again, without those in `skip`.
    fn entries(&self, skip: &HashSet<String>) -> Vec<Entry> {
        let mut words = vec![vec![]; self.metas.len()];
        for index in 0..self.word_ends.len() {
            for message in self.list(index) {
                words[*message as usize].push(self.word(index).to_owned());
            }
        }
        self.metas
            .iter()
            .zip(words)
            .filter(|(meta, _)| !skip.contains(&meta.id))
            .map(|(meta, words)| Entry {
                meta: meta.clone(),
                words,
            })
            .collect()
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Writer::default();
        out.u32(small(self.metas.len()));
        for meta in &self.metas {
            out.str(&meta.id);
            out.i64(meta.revision);
            out.i64(meta.order);
            out.option(meta.thread.as_deref(), Writer::str);
            out.u8(u8::from(meta.deleted));
        }
        out.str(&self.text);
        out.u32s(&self.word_ends);
        out.u32s(&self.list_ends);
        out.u32s(&self.postings);
        out.finish()
    }

    fn decode(record: &[u8]) -> Result<Self> {
        const BAD: Error = Error::Damaged("search segment");
        let mut input = Reader::new(record);
        let count = input.u32()? as usize;
        if count > MAX_SEGMENT {
            return Err(BAD);
        }
        let mut metas = Vec::with_capacity(count);
        for _ in 0..count {
            metas.push(Meta {
                id: input.string()?,
                revision: input.i64()?,
                order: input.i64()?,
                thread: input.option(Reader::string)?,
                deleted: input.u8()? != 0,
            });
        }
        let segment = Self {
            metas,
            text: input.string()?,
            word_ends: input.u32s()?,
            list_ends: input.u32s()?,
            postings: input.u32s()?,
        };
        input.end()?;
        // Check every offset once here, so that lookups can index directly.
        let sound = segment.word_ends.len() == segment.list_ends.len()
            && segment.word_ends.is_sorted()
            && segment.list_ends.is_sorted()
            && segment.word_ends.last().copied().unwrap_or(0) as usize == segment.text.len()
            && segment.list_ends.last().copied().unwrap_or(0) as usize == segment.postings.len()
            && segment
                .word_ends
                .iter()
                .all(|end| segment.text.is_char_boundary(*end as usize))
            && segment.postings.iter().all(|m| (*m as usize) < count);
        if sound { Ok(segment) } else { Err(BAD) }
    }

    /// The words that `term` matches. The dictionary is sorted, so they're
    /// next to each other.
    fn matching(&self, term: &Term, work: &mut u64) -> std::ops::Range<usize> {
        let count = self.word_ends.len();
        let mut first = |after: &dyn Fn(&str) -> bool| {
            let (mut low, mut high) = (0, count);
            while low < high {
                *work += 1;
                let middle = low.midpoint(high);
                if after(self.word(middle)) {
                    high = middle;
                } else {
                    low = middle + 1;
                }
            }
            low
        };
        let sought = term.text.as_str();
        let start = first(&|word| word >= sought);
        let end = first(&|word| word > sought && !(term.prefix && word.starts_with(sought)));
        start..end
    }

    /// How many list entries these words have.
    fn reach(&self, words: &std::ops::Range<usize>) -> usize {
        if words.is_empty() {
            return 0;
        }
        span(&self.list_ends, words.end - 1).end - span(&self.list_ends, words.start).start
    }

    /// The messages that match every term, as one bit each.
    fn search(&self, terms: &BTreeSet<Term>, work: &mut u64) -> Vec<u64> {
        let mut ranges: Vec<_> = terms.iter().map(|t| self.matching(t, work)).collect();
        // The rarest term first, so that a miss costs nothing else.
        ranges.sort_by_key(|range| self.reach(range));
        let mut found = vec![u64::MAX; self.metas.len().div_ceil(64)];
        for range in ranges {
            let mut bits = vec![0; found.len()];
            for index in range {
                *work += 1;
                for message in self.list(index) {
                    *work += 1;
                    bits[*message as usize / 64] |= 1_u64 << (message % 64);
                }
            }
            for (all, one) in found.iter_mut().zip(&bits) {
                *all &= one;
            }
            if found.iter().all(|bits| *bits == 0) {
                break;
            }
        }
        found
    }

    fn oldest(&self) -> i64 {
        self.metas.first().map_or(i64::MAX, |meta| meta.order)
    }

    fn newest(&self) -> i64 {
        self.metas.last().map_or(i64::MIN, |meta| meta.order)
    }
}

/// Puts a number in its place, once. A stream has few segments, and the browser would have to load
/// the code of a set for them.
fn add(numbers: &mut Vec<i64>, number: i64) {
    if let Err(at) = numbers.binary_search(&number) {
        numbers.insert(at, number);
    }
}

/// One stream's index, fully in memory.
#[derive(Default)]
struct Channel {
    segments: BTreeMap<i64, Segment>,
    /// The segment and revision of every message.
    places: HashMap<String, (i64, i64)>,
    live: u64,
}

impl Channel {
    fn insert(&mut self, number: i64, segment: Segment) {
        for meta in &segment.metas {
            self.places.insert(meta.id.clone(), (number, meta.revision));
            self.live += u64::from(!meta.deleted);
        }
        self.segments.insert(number, segment);
    }

    fn remove(&mut self, number: i64) {
        if let Some(segment) = self.segments.remove(&number) {
            for meta in &segment.metas {
                self.places.remove(&meta.id);
                self.live -= u64::from(!meta.deleted);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Search {
    channels: HashMap<String, Channel>,
    /// The archive page being fetched.
    fetching: Option<BackfillTask>,
    not_before: Duration,
    failures: u32,
}

impl Search {
    pub fn forget(&mut self, stream: &str) {
        self.channels.remove(stream);
        if self.fetching.as_ref().is_some_and(|t| t.stream == stream) {
            self.fetching = None;
        }
    }

    /// Starts an empty index in memory.
    pub fn reset(&mut self, stream: &str) {
        self.forget(stream);
        self.channels.insert(stream.into(), Channel::default());
    }

    pub fn adopt(&mut self, stream: &str, update: IndexUpdate) {
        let channel = self.channels.entry(stream.into()).or_default();
        for number in update.removed {
            channel.remove(number);
        }
        for (number, segment) in update.added {
            channel.insert(number, segment);
        }
    }
}

/// A change to one stream's index that takes effect once it's committed.
pub(crate) struct IndexUpdate {
    pub writes: Vec<Write>,
    pub indexed: u64,
    removed: Vec<i64>,
    added: Vec<(i64, Segment)>,
}

fn entry(unicode: &dyn Unicode, document: Document) -> Entry {
    let (order, thread, words) = match document.text {
        Some(text) => (
            text.order,
            text.thread,
            Some(
                tokens::words(unicode, &text.text)
                    .into_iter()
                    .collect::<Vec<_>>(),
            ),
        ),
        None => (i64::MIN, None, None),
    };
    Entry {
        meta: Meta {
            id: document.id,
            revision: document.revision,
            order,
            thread,
            deleted: words.is_none(),
        },
        words: words.unwrap_or_default(),
    }
}

impl Store {
    /// What decides which words a text has.
    fn rules(&self) -> String {
        let (letters, own) = (self.unicode.version(), tokens::RULES);
        // Lowercase, and what a letter is, come from the standard library.
        format!("{own} {:?} {letters}", char::UNICODE_VERSION)
    }

    fn rules_at(&self) -> Result<Address> {
        self.address(META, self.scope("device", "")?, "search rules")
    }

    pub(crate) fn rules_write(&self) -> Result<Write> {
        self.put(self.rules_at()?, 0, self.rules().as_bytes())
    }

    /// Drops every index that was built under other rules. A search splits its
    /// text by the present ones, and would miss messages without saying so.
    /// The archives start again, so [`Store::search_progress`] says it.
    pub(crate) fn check_rules(&mut self) -> Result<()> {
        let stored = self.read(&self.rules_at()?);
        if matches!(stored, Ok(Some((_, rules))) if rules == self.rules().as_bytes()) {
            return Ok(());
        }
        let mut writes = vec![self.rules_write()?];
        let names: Vec<String> = self.streams.keys().cloned().collect();
        for name in names {
            let state = Stream {
                backfill: Backfill::default(),
                ..self.streams[&name].clone()
            };
            writes.push(Write::DeleteScope(self.scope("search", &name)?));
            writes.push(self.stream_write(&name, &state)?);
            // It is empty in memory from here on, so the old one isn't read,
            // even if this can't be stored. Then the next start tries again.
            self.search.reset(&name);
            self.streams.insert(name, state);
        }
        let _ = self.commit(writes);
        Ok(())
    }

    /// Decrypts the stream's index into memory. The first search does this
    /// too, so call it from a background task to avoid that delay.
    pub fn load_index(&mut self, stream: &str) -> Result<()> {
        self.readable()?;
        self.available(stream)?;
        if self.search.channels.contains_key(stream) {
            return Ok(());
        }
        match self.read_index(stream) {
            Ok(channel) => {
                self.search.channels.insert(stream.into(), channel);
                Ok(())
            }
            // The archive can rebuild an index, so damage only costs time.
            Err(Error::Damaged(_)) => self.drop_index(stream),
            Err(error) => Err(error),
        }
    }

    fn read_index(&self, stream: &str) -> Result<Channel> {
        let mut channel = Channel::default();
        for (number, record) in self.read_all(SEGMENT, self.scope("search", stream)?)? {
            channel.insert(number, Segment::decode(&record)?);
        }
        Ok(channel)
    }

    fn drop_index(&mut self, stream: &str) -> Result<()> {
        let mut writes = vec![Write::DeleteScope(self.scope("search", stream)?)];
        let known = self.streams.get(stream).map(|state| Stream {
            backfill: Backfill::default(),
            ..state.clone()
        });
        if let Some(state) = &known {
            writes.push(self.stream_write(stream, state)?);
        }
        self.commit(writes)?;
        if let Some(state) = known {
            self.streams.insert(stream.into(), state);
        }
        self.search.reset(stream);
        Ok(())
    }

    /// Works out how `documents` change the index. Messages that are already
    /// indexed at the same or a newer revision are skipped.
    ///
    /// Segments merge while the smallest is less than twice the new one. That
    /// keeps their number logarithmic in unmerged messages and rewrites each
    /// message about `log2(MAX_SEGMENT)` times.
    pub(crate) fn plan_index(
        &mut self,
        stream: &str,
        documents: Vec<Document>,
    ) -> Result<Option<IndexUpdate>> {
        if documents.is_empty() {
            return Ok(None);
        }
        self.load_index(stream)?;
        let channel = &self.search.channels[stream];
        let mut newest: HashMap<String, Document> = HashMap::new();
        for document in documents {
            let known = newest
                .get(&document.id)
                .map(|d| d.revision)
                .max(channel.places.get(&document.id).map(|place| place.1));
            if known.is_none_or(|known| document.revision > known) {
                newest.insert(document.id.clone(), document);
            }
        }
        if newest.is_empty() {
            return Ok(None);
        }
        let replaced: HashSet<String> = newest.keys().cloned().collect();
        let mut removed: Vec<i64> = vec![];
        for (number, _) in replaced.iter().filter_map(|id| channel.places.get(id)) {
            add(&mut removed, *number);
        }
        let mut groups = vec![];
        // Rewrite each segment that held an older revision, so that edited and
        // deleted words are gone from disk with this commit.
        for number in &removed {
            groups.push(channel.segments[number].entries(&replaced));
        }
        let mut fresh: Vec<Entry> = newest
            .into_values()
            .map(|document| entry(&*self.unicode, document))
            .collect();
        let mut others: Vec<_> = channel
            .segments
            .iter()
            .filter(|(number, _)| !removed.contains(number))
            .map(|(number, segment)| (segment.metas.len(), *number))
            .collect();
        others.sort_unstable();
        for (count, number) in others {
            if count >= 2 * fresh.len() || count + fresh.len() > MAX_SEGMENT {
                break;
            }
            fresh.extend(channel.segments[&number].entries(&replaced));
            add(&mut removed, number);
        }
        fresh.sort_by_key(|entry| entry.meta.order);
        while fresh.len() > MAX_SEGMENT {
            groups.push(fresh.split_off(fresh.len() - MAX_SEGMENT));
        }
        groups.push(fresh);

        let scope = self.scope("search", stream)?;
        let mut writes = vec![];
        for number in &removed {
            let at = self.address(SEGMENT, scope, &number.to_string())?;
            writes.push(Write::Delete(at));
        }
        let first = channel.segments.keys().last().map_or(1, |last| last + 1);
        let mut added = vec![];
        let groups = groups.into_iter().filter(|group| !group.is_empty());
        for (number, group) in (first..).zip(groups) {
            let segment = Segment::build(group);
            let at = self.address(SEGMENT, scope, &number.to_string())?;
            writes.push(self.put(at, number, &segment.encode())?);
            added.push((number, segment));
        }
        let live = |segment: &Segment| segment.metas.iter().filter(|m| !m.deleted).count() as u64;
        let gone: u64 = removed.iter().map(|n| live(&channel.segments[n])).sum();
        let new: u64 = added.iter().map(|(_, segment)| live(segment)).sum();
        Ok(Some(IndexUpdate {
            writes,
            indexed: channel.live - gone + new,
            removed,
            added,
        }))
    }

    /// Finds messages that contain every word of `text`, newest first. Each
    /// word also matches longer words that start with it. Only `streams` are
    /// searched, so pass the ones the user can read now. `before` continues
    /// after the last hit of the previous page.
    pub fn search(
        &mut self,
        text: &str,
        streams: &[&str],
        before: Option<&Hit>,
        limit: usize,
    ) -> Result<Results> {
        self.readable()?;
        let terms = tokens::query(&*self.unicode, text);
        let limit = limit.min(MAX_HITS);
        let mut results = Results::default();
        if terms.is_empty() || limit == 0 {
            return Ok(results);
        }
        // A stream whose purge isn't confirmed is on disk but never searched.
        let streams: BTreeSet<&str> = streams
            .iter()
            .copied()
            .filter(|stream| self.available(stream).is_ok())
            .collect();
        for stream in &streams {
            self.load_index(stream)?;
        }
        let mut segments: Vec<(&str, &Segment)> = streams
            .iter()
            .flat_map(|stream| {
                let channel = &self.search.channels[*stream];
                channel
                    .segments
                    .values()
                    .map(move |segment| (*stream, segment))
            })
            .collect();
        segments.sort_by_key(|(_, segment)| Reverse(segment.newest()));

        // A total order, so that pages neither repeat nor skip a message.
        type Rank<'a> = (i64, &'a str, &'a str);
        let before: Option<Rank<'_>> = before.map(|h| (h.order, h.stream.as_str(), h.id.as_str()));
        let mut best: BTreeMap<Rank<'_>, Option<&str>> = BTreeMap::new();
        for (stream, segment) in segments {
            // Every remaining segment is older than the results so far.
            if best.len() == limit
                && best
                    .first_key_value()
                    .is_some_and(|(worst, _)| worst.0 > segment.newest())
            {
                break;
            }
            if before.is_some_and(|before| segment.oldest() > before.0) {
                continue;
            }
            if results.work >= MAX_WORK {
                results.cut_short = true;
                break;
            }
            for (block, mut bits) in segment
                .search(&terms, &mut results.work)
                .into_iter()
                .enumerate()
            {
                while bits != 0 {
                    let index = block * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    // An empty query can't get here, so every set bit is real.
                    let meta = &segment.metas[index];
                    let rank = (meta.order, stream, meta.id.as_str());
                    if before.is_none_or(|before| rank < before) {
                        best.insert(rank, meta.thread.as_deref());
                        if best.len() > limit {
                            best.pop_first();
                        }
                    }
                }
            }
        }
        results.hits = best
            .into_iter()
            .rev()
            .map(|((order, stream, id), thread)| Hit {
                stream: stream.into(),
                id: id.into(),
                thread: thread.map(str::to_owned),
                order,
            })
            .collect();
        Ok(results)
    }

    /// The next archive page to fetch, or `None` while one is being fetched,
    /// during the pause between pages, or when `streams` are complete. Streams
    /// are filled in the given order, so start with the visible one. Answer
    /// every task with `save_archive` or `archive_failed`.
    pub fn next_archive(&mut self, streams: &[&str]) -> Result<Option<BackfillTask>> {
        self.readable()?;
        if self.search.fetching.is_some() || self.clock.monotonic() < self.search.not_before {
            return Ok(None);
        }
        let task = streams.iter().find_map(|name| {
            let state = self.streams.get(*name)?;
            // Without a snapshot there's nothing to compare a page with.
            (state.cursor.is_some() && !state.backfill.done).then(|| BackfillTask {
                stream: (*name).to_owned(),
                cursor: state.backfill.next.clone(),
            })
        });
        self.search.fetching.clone_from(&task);
        Ok(task)
    }

    /// Indexes a page and moves the archive cursor in one transaction. Fails
    /// with `Stale` if the stream was purged or replaced meanwhile. The page
    /// is then dropped and the next task starts from the right place.
    pub fn save_archive(&mut self, task: &BackfillTask, page: ArchivePage) -> Result<()> {
        self.readable()?;
        if self
            .search
            .fetching
            .take_if(|fetching| fetching == task)
            .is_none()
        {
            return Err(Error::Stale);
        }
        self.search.not_before = self.clock.monotonic() + self.options.backfill_interval;
        if page.documents.len() > MAX_SEGMENT {
            return Err(Error::Invalid("archive page"));
        }
        let stream = task.stream.as_str();
        // Loading can replace a damaged index and restart its archive.
        self.load_index(stream)?;
        let mut state = self.current(stream, page.as_of)?;
        if state.backfill.next != task.cursor {
            return Err(Error::Stale);
        }
        let update = self.plan_index(stream, page.documents)?;
        state.backfill.done = page.next.is_none();
        state.backfill.next = page.next;
        state.backfill.total = page.total.or(state.backfill.total);
        let mut writes = vec![];
        if let Some(update) = &update {
            state.backfill.indexed = update.indexed;
            writes.extend(update.writes.iter().cloned());
        }
        writes.push(self.stream_write(stream, &state)?);
        self.commit(writes)?;
        self.search.failures = 0;
        self.streams.insert(stream.into(), state);
        if let Some(update) = update {
            self.search.adopt(stream, update);
        }
        Ok(())
    }

    /// Call when a page couldn't be fetched. The pause doubles each time, up
    /// to five minutes, plus up to a quarter of jitter.
    pub fn archive_failed(&mut self, task: &BackfillTask) {
        if self
            .search
            .fetching
            .take_if(|fetching| fetching == task)
            .is_none()
        {
            return;
        }
        let pause = self
            .options
            .backfill_interval
            .saturating_mul(2 << self.search.failures.min(20))
            .min(MAX_BACKOFF);
        self.search.failures += 1;
        let extra = jitter(u64::try_from(pause.as_millis() / 4).unwrap_or(0));
        self.search.not_before = self.clock.monotonic() + pause + Duration::from_millis(extra);
    }

    pub fn search_progress(&self, streams: &[&str]) -> Result<Progress> {
        self.readable()?;
        let mut progress = Progress {
            total: Some(0),
            ..Progress::default()
        };
        for name in streams {
            progress.streams += 1;
            let backfill = self
                .streams
                .get(*name)
                .map(|state| state.backfill.clone())
                .unwrap_or_default();
            progress.complete += usize::from(backfill.done);
            progress.indexed += backfill.indexed;
            // A complete stream needs no estimate.
            let total = if backfill.done {
                Some(backfill.indexed)
            } else {
                backfill.total
            };
            progress.total = progress.total.zip(total).map(|(sum, one)| sum + one);
        }
        Ok(progress)
    }
}
