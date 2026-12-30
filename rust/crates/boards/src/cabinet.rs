//! What a device keeps of boards, and everything that works on its store, for an app that
//! keeps the store in a thread of its own.
//!
//! All of a board is under the board's own stream, also what is kept of its cards and what
//! someone wrote there. So it goes at once when access to the board ends.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Id,
    board::{
        Activity, Board, BoardChange, BoardSnapshot, BoardSummary, Card, CardChange, CardSnapshot,
        CardSummary, ColumnOrder, Comment, CommentPage,
    },
};
use aulora_storage::{Change, Collection, DraftSave, Edge, Error, Event, Record, Result, Store};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{LIST, board_stream, card::FileInfo};

/// Boards, columns and summaries of cards, as [`Piece`]. Chat has 16.
const PIECES: Collection = custom(17);
/// Whole cards that someone opened, as [`KeptCard`]. Its time is its revision.
const CARDS: Collection = custom(18);
/// When the server last said that a stream is current.
const SEEN: Collection = custom(19);

/// More than the server allows on one board, or boards in a workspace.
const ALL: usize = 2000;
/// How many whole cards of a board are kept. The oldest go first.
const KEPT_CARDS: usize = 40;

/// The draft in the stream of the list that says where texts are.
const PLACES: &str = "places";
/// Where this crate keeps something of its own among the drafts. Nobody has written that.
pub const OWN_SLOTS: [&str; 1] = [PLACES];

const fn custom(number: u8) -> Collection {
    match Collection::custom(number) {
        Some(collection) => collection,
        None => panic!("a number from 16 to 199"),
    }
}

/// One record of [`PIECES`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Piece {
    /// Of the list.
    Listed(BoardSummary),
    Board(Box<Board>),
    Card(Box<CardSummary>),
    Order(ColumnOrder),
}

impl Piece {
    fn key(&self) -> String {
        match self {
            Self::Listed(board) => board.id.to_string(),
            Self::Board(_) => "board".to_owned(),
            Self::Card(card) => card_key(&card.id),
            Self::Order(order) => format!("column/{}", order.column),
        }
    }
}

fn card_key(card: &Id) -> String {
    format!("card/{card}")
}

/// What an event does to the store. An event that this version doesn't know still counts.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Edit {
    Nothing,
    Put(Piece),
    /// Of the list.
    Unlist(Id),
    DropCard(Id),
}

impl From<&BoardChange> for Edit {
    fn from(change: &BoardChange) -> Self {
        match &change.board {
            Some(board) => Self::Put(Piece::Listed(board.clone())),
            None => Self::Unlist(change.id.clone()),
        }
    }
}

impl From<&CardChange> for Edit {
    fn from(change: &CardChange) -> Self {
        match &change.card {
            Some(card) => Self::Put(Piece::Card(Box::new(card.clone()))),
            None => Self::DropCard(change.id.clone()),
        }
    }
}

/// A whole card, as it was when someone last had it open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct KeptCard {
    pub card: Card,
    pub comments: Vec<Comment>,
    /// There are older comments that aren't kept.
    pub older: bool,
    pub activity: Vec<Activity>,
    pub files: Vec<FileInfo>,
    /// When that was, at the server.
    pub at: i64,
}

impl KeptCard {
    pub(crate) fn snapshot(self) -> CardSnapshot {
        CardSnapshot {
            card: self.card,
            comments: CommentPage {
                comments: self.comments,
                next: None,
            },
            activity: self.activity,
        }
    }
}

/// What the store has of a stream, as of `at`, up to the event `cursor`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Kept<T> {
    pub cursor: i64,
    pub at: i64,
    pub what: T,
}

/// Where words are kept.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum Words {
    Board,
    Card(Id),
    /// New cards and comments that were sent and that the outbox doesn't have yet.
    Mail,
}

impl Words {
    fn slot(&self) -> String {
        match self {
            Self::Board => "texts".to_owned(),
            Self::Card(card) => format!("{card}/texts"),
            Self::Mail => "mail".to_owned(),
        }
    }
}

/// Work for [`Cabinet::run`]. Do it in the order in which it was handed out.
#[derive(Debug, PartialEq)]
pub struct Job(pub(crate) Work);

impl Job {
    /// What comes back if this account has no store, as if nothing was in it.
    pub fn without_store(&self) -> Option<Back> {
        let words = Some(String::new());
        let came = match &self.0 {
            Work::OpenList => Came::List {
                kept: None,
                left: Left::none(),
            },
            Work::Reread => Came::Left(Left::none()),
            Work::Open(board) => Came::Board {
                board: board.clone(),
                kept: None,
                words,
            },
            Work::OpenCard { card, .. } => Came::Card {
                card: card.clone(),
                kept: None,
                words,
            },
            Work::Find { card, .. } => Came::Found {
                card: card.clone(),
                board: None,
            },
            Work::Words {
                board, of, mark, ..
            } => Came::Words {
                place: (board.clone(), of.clone()),
                mark: *mark,
                kept: false,
                left: Left::none(),
            },
            _ => return None,
        };
        Some(Back(came))
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Work {
    OpenList,
    /// Reads once more what someone wrote and what couldn't be read.
    Reread,
    Open(Id),
    /// A whole card of this board, and what someone wrote on it.
    OpenCard {
        board: Id,
        card: Id,
    },
    /// On which of these boards a card is.
    Find {
        card: Id,
        boards: Vec<Id>,
    },
    Snapshot {
        stream: String,
        head: i64,
        at: i64,
        pieces: Vec<Piece>,
    },
    Event {
        stream: String,
        seq: i64,
        edit: Edit,
    },
    /// Everything up to its cursor is current at this time.
    Seen {
        stream: String,
        at: i64,
    },
    KeepCard(Box<KeptCard>),
    /// [`Came::Words`] says under the same mark whether they are kept.
    Words {
        board: Id,
        of: Words,
        text: String,
        mark: u64,
        /// The boards have taken in what was found there. Before that, this is about something
        /// else, and nothing is written over what was found.
        knows: bool,
    },
    /// Only these boards are for this person.
    Retain(Vec<Id>),
    Purge(Id),
    /// No board is.
    PurgeAll,
}

/// What came of a [`Job`], for [`Boards::back`](crate::Boards::back).
#[derive(Debug, PartialEq)]
pub struct Back(pub(crate) Came);

/// Texts that someone hasn't finished, and of which the boards don't know yet.
#[derive(Debug, PartialEq)]
pub(crate) struct Left {
    pub words: Vec<(Id, Words, String)>,
    /// There is nothing else that couldn't be read.
    pub whole: bool,
}

impl Left {
    /// Nobody could keep any.
    fn none() -> Self {
        Self {
            words: vec![],
            whole: true,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Came {
    List {
        kept: Option<Kept<Vec<BoardSummary>>>,
        /// Every one that there is.
        left: Left,
    },
    Left(Left),
    Board {
        board: Id,
        kept: Option<Box<Kept<BoardSnapshot>>>,
        /// Nothing if they couldn't be read.
        words: Option<String>,
    },
    Card {
        card: Id,
        kept: Option<Box<KeptCard>>,
        words: Option<String>,
    },
    Found {
        card: Id,
        /// Nothing if none of them has it.
        board: Option<Id>,
    },
    Words {
        place: (Id, Words),
        mark: u64,
        /// The store has them, or has thrown them away if they were empty.
        kept: bool,
        /// What was found there, or elsewhere, before anything was written over it.
        left: Left,
    },
}

fn put<T: Serialize>(collection: Collection, key: String, revision: i64, body: &T) -> Change {
    Change::Put {
        collection,
        record: Record {
            key,
            revision,
            // It would be visible, and nothing here needs an order.
            position: 0,
            body: serde_json::to_vec(body).unwrap_or_default(),
        },
        search: None,
    }
}

fn seen(at: i64) -> Change {
    put(SEEN, "seen".to_owned(), at, &at)
}

impl Edit {
    fn change(&self, revision: i64) -> Vec<Change> {
        let delete = |collection, key| Change::Delete {
            collection,
            key,
            revision,
        };
        match self {
            Self::Nothing => vec![],
            Self::Put(piece) => vec![put(PIECES, piece.key(), revision, piece)],
            Self::Unlist(board) => vec![delete(PIECES, board.to_string())],
            Self::DropCard(card) => vec![
                delete(PIECES, card_key(card)),
                Change::Delete {
                    collection: CARDS,
                    key: card.to_string(),
                    // Its records have times for revisions. It never comes back.
                    revision: i64::MAX,
                },
            ],
        }
    }
}

/// The records of a snapshot, for [`Work::Snapshot`].
pub(crate) fn pieces(snapshot: &BoardSnapshot) -> Vec<Piece> {
    let mut orders: BTreeMap<&str, Vec<Id>> = BTreeMap::new();
    for card in snapshot.cards.iter().filter(|card| !card.archived) {
        orders
            .entry(&card.column)
            .or_default()
            .push(card.id.clone());
    }
    let orders = orders.into_iter().map(|(column, cards)| {
        Piece::Order(ColumnOrder {
            column: column.to_owned(),
            cards,
        })
    });
    let cards = snapshot.cards.iter();
    [Piece::Board(Box::new(snapshot.board.clone()))]
        .into_iter()
        .chain(cards.map(|card| Piece::Card(Box::new(card.clone()))))
        .chain(orders)
        .collect()
}

/// Each column from top to bottom, as the server sends it.
fn assembled(pieces: Vec<Piece>) -> Option<BoardSnapshot> {
    let mut board = None;
    let mut cards = BTreeMap::new();
    let mut orders = vec![];
    for piece in pieces {
        match piece {
            Piece::Listed(_) => {}
            Piece::Board(own) => board = Some(*own),
            Piece::Card(card) => {
                cards.insert(card.id.clone(), *card);
            }
            Piece::Order(order) => orders.push(order),
        }
    }
    let mut sorted = vec![];
    for order in orders {
        let here = |card: &&Id| cards.get(*card).is_some_and(|c| c.column == order.column);
        let known: Vec<Id> = order.cards.iter().filter(here).cloned().collect();
        sorted.extend(known.iter().filter_map(|card| cards.remove(card)));
    }
    sorted.extend(cards.into_values());
    Some(BoardSnapshot {
        board: board?,
        cards: sorted,
    })
}

fn parse<T: DeserializeOwned>(record: &Record) -> Option<T> {
    serde_json::from_slice(&record.body).ok()
}

/// All of a stream. Nothing if this device has nothing, or can't read it.
fn read(store: &Store, stream: &str) -> Option<Kept<Vec<Piece>>> {
    let cursor = store.cursor(stream).ok()??;
    let records = store.records(stream, PIECES, Edge::Oldest, ALL).ok()?;
    // Without one of them, the rest would look whole and isn't.
    let what = records.iter().map(parse).collect::<Option<Vec<Piece>>>()?;
    let at = store.record(stream, SEEN, "seen").ok()??;
    Some(Kept {
        cursor,
        at: parse(&at)?,
        what,
    })
}

/// Whether this device has texts of boards or cards that nobody has saved, also if nobody has
/// looked at a board since the start. New cards and comments that wait in the outbox aren't
/// among them. Ask before all of it is deleted. Can wait for the disk.
///
/// # Errors
///
/// The store can't be read, or not all of it. Then there can be some.
pub fn has_unsaved(store: &Store) -> Result<bool> {
    let (_, places) = listed(store)?;
    let mut trouble = None;
    for (board, of) in places {
        match store.draft(&board_stream(&board), &of.slot()) {
            Ok(draft) if draft.text.is_empty() => {}
            Ok(_) => return Ok(true),
            // The store itself could be read. So access to this board has ended, and what is
            // left of it is being erased.
            Err(Error::Denied) => {}
            Err(error) => trouble = Some(error),
        }
    }
    trouble.map_or(Ok(false), Err)
}

/// Where all the texts are, with the revision of that list. One that this version can't read isn't
/// an empty one.
fn listed(store: &Store) -> Result<(u64, BTreeSet<(Id, Words)>)> {
    let list = store.draft(LIST, PLACES)?;
    if list.text.is_empty() {
        return Ok((list.revision, BTreeSet::new()));
    }
    let places = serde_json::from_str(&list.text);
    let places = places.map_err(|_| Error::Damaged("the places of texts"))?;
    Ok((list.revision, places))
}

/// The stream and the slot of a place.
fn key((board, of): &(Id, Words)) -> (String, String) {
    (board_stream(board), of.slot())
}

/// Lives beside the store of one account.
#[derive(Default)]
pub struct Cabinet {
    /// The revision of each draft, by stream and slot. Nobody may write one that isn't in here:
    /// it wasn't read yet, and somebody's words can be in it.
    words: BTreeMap<(String, String), u64>,
    /// Where there are any. It is kept too, because the store can't list them.
    places: BTreeSet<(Id, Words)>,
    /// The store's list of them was read. It isn't written before.
    is_listed: bool,
    /// It doesn't name the places that it should.
    is_stale: bool,
    /// Places whose words couldn't be read. They stay in the list.
    unread: BTreeSet<(Id, Words)>,
    /// Places with words that the boards were told of, and that they haven't written since.
    offered: BTreeSet<(Id, Words)>,
}

impl Cabinet {
    /// Can wait for the disk, so never call it where something is drawn.
    pub fn run(&mut self, store: &mut Store, job: Job) -> Option<Back> {
        let came = match job.0 {
            Work::OpenList => {
                let kept = read(store, LIST).map(|kept| Kept {
                    cursor: kept.cursor,
                    at: kept.at,
                    what: kept
                        .what
                        .into_iter()
                        .filter_map(|piece| match piece {
                            Piece::Listed(board) => Some(board),
                            _ => None,
                        })
                        .collect(),
                });
                let left = self.look(store);
                Came::List { kept, left }
            }
            Work::Reread => Came::Left(self.look(store)),
            Work::Open(board) => {
                let stream = board_stream(&board);
                trim(store, &stream);
                let kept = read(store, &stream).and_then(|kept| {
                    Some(Box::new(Kept {
                        cursor: kept.cursor,
                        at: kept.at,
                        what: assembled(kept.what)?,
                    }))
                });
                let words = self.text(store, (board.clone(), Words::Board));
                Came::Board { board, kept, words }
            }
            Work::OpenCard { board, card } => {
                let stream = board_stream(&board);
                let kept = store.record(&stream, CARDS, card.as_str()).ok().flatten();
                let kept = kept.as_ref().and_then(parse).map(Box::new);
                let words = self.text(store, (board, Words::Card(card.clone())));
                Came::Card { card, kept, words }
            }
            Work::Find { card, boards } => {
                let key = card_key(&card);
                let has = |board: &Id| {
                    let found = store.record(&board_stream(board), PIECES, &key);
                    matches!(found, Ok(Some(_)))
                };
                let board = boards.into_iter().find(has);
                Came::Found { card, board }
            }
            Work::Words {
                board,
                of,
                text,
                mark,
                knows,
            } => {
                let place = (board, of);
                if knows {
                    self.offered.remove(&place);
                }
                let mut words = if self.is_whole() {
                    vec![]
                } else {
                    self.look(store).words
                };
                // The boards put both together first.
                let is_known = words
                    .iter()
                    .all(|(board, of, _)| (board, of) != (&place.0, &place.1));
                let kept = is_known
                    && match self.keep_words(store, &place, &text) {
                        Ok(None) => true,
                        Ok(Some(other)) => {
                            words.push((place.0.clone(), place.1.clone(), other));
                            false
                        }
                        // Access to it has ended, and so nothing is left there.
                        Err(Error::Denied) => text.is_empty(),
                        Err(_) => false,
                    };
                let whole = self.is_whole();
                Came::Words {
                    place,
                    mark,
                    kept,
                    left: Left { words, whole },
                }
            }
            work => {
                // Without it, the next start asks the server for more.
                let _ = self.keep(store, work);
                return None;
            }
        };
        Some(Back(came))
    }

    fn keep(&mut self, store: &mut Store, work: Work) -> Result<()> {
        match work {
            Work::Snapshot {
                stream,
                head,
                at,
                pieces,
            } => {
                let pieces = pieces
                    .iter()
                    .map(|piece| put(PIECES, piece.key(), head, piece));
                let changes: Vec<Change> = pieces.chain([seen(at)]).collect();
                store.snapshot(&stream, head, &changes)
            }
            Work::Event { stream, seq, edit } => {
                let changes = edit.change(seq);
                // After a gap, the next start asks for everything since.
                let _ = store.apply(&stream, &[Event { seq, changes }])?;
                Ok(())
            }
            Work::Seen { stream, at } => store.history(&stream, i64::MAX, &[seen(at)]),
            Work::KeepCard(kept) => {
                let stream = board_stream(&kept.card.board);
                let key = kept.card.summary.id.to_string();
                store.history(&stream, i64::MAX, &[put(CARDS, key, kept.at, &kept)])
            }
            Work::Retain(boards) => {
                let streams: Vec<String> = boards.iter().map(board_stream).collect();
                let streams: BTreeSet<&str> = streams.iter().map(String::as_str).collect();
                // It is hidden at once, and the store tries again by itself to erase it.
                let _ = store.retain("board:", &streams);
                self.words
                    .retain(|(stream, _), _| streams.contains(stream.as_str()));
                self.places.retain(|(board, _)| boards.contains(board));
                self.unread.retain(|(board, _)| boards.contains(board));
                self.offered.retain(|(board, _)| boards.contains(board));
                Ok(())
            }
            Work::Purge(board) => {
                let stream = board_stream(&board);
                let _ = store.purge(&[&stream]);
                self.words.retain(|(own, _), _| *own != stream);
                self.places.retain(|(own, _)| *own != board);
                self.unread.retain(|(own, _)| *own != board);
                self.offered.retain(|(own, _)| *own != board);
                Ok(())
            }
            Work::PurgeAll => {
                let _ = store.purge(&[LIST]);
                let _ = store.retain("board:", &BTreeSet::new());
                *self = Self::default();
                Ok(())
            }
            Work::OpenList
            | Work::Reread
            | Work::Open(_)
            | Work::OpenCard { .. }
            | Work::Find { .. }
            | Work::Words { .. } => Ok(()),
        }
    }

    fn is_whole(&self) -> bool {
        self.is_listed && self.unread.is_empty()
    }

    /// The list comes first, so that a text is in it also if the app ends in between. Without
    /// it, the text can still be written, but nobody may rely on it.
    ///
    /// Returns what somebody else has left there. Then nothing is written over it.
    fn keep_words(
        &mut self,
        store: &mut Store,
        place: &(Id, Words),
        text: &str,
    ) -> Result<Option<String>> {
        let key = key(place);
        if self.unread.contains(place) || self.offered.contains(place) {
            return Err(Error::Damaged("a draft"));
        }
        if !self.words.contains_key(&key) {
            let there = store.draft(&key.0, &key.1)?;
            self.words.insert(key.clone(), there.revision);
            if !there.text.is_empty() {
                self.is_stale |= self.places.insert(place.clone());
                self.offered.insert(place.clone());
                return Ok(Some(there.text));
            }
        }
        if !text.is_empty() {
            self.is_stale |= self.places.insert(place.clone());
        }
        let listed = self.list(store);
        self.write(store, key.0, key.1, text)?;
        if text.is_empty() {
            self.is_stale |= self.places.remove(place);
            self.list(store)?;
        } else {
            listed?;
        }
        Ok(None)
    }

    fn list(&mut self, store: &mut Store) -> Result<()> {
        if !self.is_stale {
            return Ok(());
        }
        if !self.is_listed {
            return Err(Error::Damaged("the places of texts"));
        }
        let places: BTreeSet<&(Id, Words)> = self.places.iter().chain(&self.unread).collect();
        let text = serde_json::to_string(&places).unwrap_or_default();
        self.write(store, LIST.to_owned(), PLACES.to_owned(), &text)?;
        self.is_stale = false;
        Ok(())
    }

    /// Reads whatever couldn't be read until now, and returns what is new.
    fn look(&mut self, store: &Store) -> Left {
        if !self.is_listed
            && let Ok((revision, places)) = listed(store)
        {
            self.is_listed = true;
            self.words
                .insert((LIST.to_owned(), PLACES.to_owned()), revision);
            let new = places.into_iter();
            self.unread
                .extend(new.filter(|place| !self.places.contains(place)));
        }
        let mut words = vec![];
        for place in std::mem::take(&mut self.unread) {
            let key = key(&place);
            match store.draft(&key.0, &key.1) {
                Ok(draft) => {
                    self.words.insert(key, draft.revision);
                    if draft.text.is_empty() {
                        self.is_stale = true;
                    } else {
                        self.is_stale |= !self.is_listed;
                        self.places.insert(place.clone());
                        self.offered.insert(place.clone());
                        words.push((place.0, place.1, draft.text));
                    }
                }
                // Its board has gone since.
                Err(Error::Denied) => self.is_stale = true,
                Err(_) => {
                    self.unread.insert(place);
                }
            }
        }
        let whole = self.is_whole();
        Left { words, whole }
    }

    /// The words of a place that somebody opens. Nothing if they can't be read.
    fn text(&mut self, store: &Store, place: (Id, Words)) -> Option<String> {
        let key = key(&place);
        match store.draft(&key.0, &key.1) {
            Ok(found) => {
                self.unread.remove(&place);
                if !found.text.is_empty() {
                    self.is_stale |= self.places.insert(place);
                }
                self.words.insert(key, found.revision);
                Some(found.text)
            }
            Err(Error::Denied) => Some(String::new()),
            Err(_) => {
                // Whatever was read once is known, and the boards have it.
                if !self.words.contains_key(&key) {
                    self.unread.insert(place);
                }
                None
            }
        }
    }

    fn write(&mut self, store: &mut Store, stream: String, slot: String, text: &str) -> Result<()> {
        let key = (stream, slot);
        let base = self.words.get(&key).copied().unwrap_or_default();
        let mut saved = store.save_draft(&key.0, &key.1, base, text)?;
        if let DraftSave::Conflict(other) = saved {
            // What is being typed wins.
            saved = store.save_draft(&key.0, &key.1, other.revision, text)?;
        }
        match saved {
            DraftSave::Saved(revision) => {
                self.words.insert(key, revision);
                Ok(())
            }
            DraftSave::Conflict(_) => Err(Error::Storage("a draft changed twice".to_owned())),
        }
    }
}

/// Forgets the whole cards that nobody has opened for longest.
fn trim(store: &mut Store, stream: &str) {
    let Ok(mut held) = store.records(stream, CARDS, Edge::Oldest, ALL) else {
        return;
    };
    if held.len() <= KEPT_CARDS {
        return;
    }
    let at = |record: &Record| parse::<KeptCard>(record).map_or(0, |kept| kept.at);
    held.sort_by_cached_key(|record| std::cmp::Reverse(at(record)));
    let old = held.split_off(KEPT_CARDS);
    let old: Vec<Change> = old
        .into_iter()
        .map(|record| Change::Delete {
            collection: CARDS,
            key: record.key,
            revision: record.revision + 1,
        })
        .collect();
    let _ = store.history(stream, i64::MAX, &old);
}
