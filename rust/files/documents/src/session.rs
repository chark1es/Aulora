//! An open file that is edited over and over, with undo. Each edit is a whole
//! one: the file is written, checked and read again. What undo keeps is what
//! changed of the package, so undoing everything gives back the very bytes that
//! were opened.

use crate::{Document, Edit, Format, Limits, Refusal, package};
use std::ops::Range;

/// Bytes kept so that edits can be undone. The oldest go first.
const MOST_KEPT: usize = 256 << 20;

enum Piece {
    /// These bytes of the file the patch is applied to.
    Kept(Range<usize>),
    New(Vec<u8>),
}

/// How to make one file from another that shares most of its entries.
struct Patch(Vec<Piece>);

/// Entries by name with all the bytes up to the next one, and the directory.
type Spans<'b> = (Vec<(&'b [u8], Range<usize>)>, Range<usize>);

fn spans(bytes: &[u8]) -> Option<Spans<'_>> {
    let archive = package::archive(bytes).ok()?;
    let mut entries: Vec<_> = archive.entries.iter().collect();
    entries.sort_unstable_by_key(|e| e.local.start);
    let ends = entries.iter().skip(1).map(|e| e.local.start);
    let ends: Vec<usize> = ends.chain([archive.directory.start]).collect();
    let spans = entries.iter().zip(ends);
    let spans = spans.map(|(e, end)| (e.name, e.local.start..end)).collect();
    Some((spans, archive.directory.start..bytes.len()))
}

impl Patch {
    fn between(from: &[u8], to: &[u8]) -> Self {
        let whole = || Self(vec![Piece::New(to.to_vec())]);
        let (Some((had, _)), Some((has, rest))) = (spans(from), spans(to)) else {
            return whole();
        };
        let had: std::collections::HashMap<_, _> = had.into_iter().collect();
        let mut pieces = Vec::new();
        for (name, span) in has {
            let same = had
                .get(name)
                .filter(|h| from[(*h).clone()] == to[span.clone()]);
            match (same, pieces.last_mut()) {
                (Some(same), Some(Piece::Kept(last))) if last.end == same.start => {
                    last.end = same.end;
                }
                (Some(same), _) => pieces.push(Piece::Kept(same.clone())),
                (None, _) => pieces.push(Piece::New(to[span].to_vec())),
            }
        }
        pieces.push(Piece::New(to[rest].to_vec()));
        let made = Self(pieces);
        // What undo gives back must be the file, whatever stood in it.
        if made.apply(from) == to {
            made
        } else {
            whole()
        }
    }

    fn apply(&self, from: &[u8]) -> Vec<u8> {
        let pieces = self.0.iter().map(|piece| match piece {
            Piece::Kept(range) => &from[range.clone()],
            Piece::New(bytes) => bytes,
        });
        pieces.collect::<Vec<_>>().concat()
    }

    fn cost(&self) -> usize {
        let new = self.0.iter().map(|piece| match piece {
            Piece::Kept(_) => 0,
            Piece::New(bytes) => bytes.len(),
        });
        new.sum()
    }
}

struct Group {
    id: u64,
    /// In the order to apply them.
    patches: Vec<Patch>,
}

impl Group {
    fn cost(&self) -> usize {
        self.patches.iter().map(Patch::cost).sum()
    }

    /// Applies every patch, and returns the group that takes that back.
    fn apply(&self, bytes: &mut Vec<u8>) -> Self {
        let mut back = Vec::new();
        for patch in &self.patches {
            let next = patch.apply(bytes);
            back.push(Patch::between(&next, bytes));
            *bytes = next;
        }
        back.reverse();
        Self {
            id: self.id,
            patches: back,
        }
    }
}

/// What an edit did to the package.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Done {
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    pub added: Vec<String>,
    /// As [`Applied::stale_caches`](crate::Applied::stale_caches).
    pub stale_caches: Vec<String>,
}

pub struct Session {
    format: Format,
    limits: Limits,
    bytes: Vec<u8>,
    past: Vec<Group>,
    future: Vec<Group>,
}

impl Session {
    pub fn open(format: Format, bytes: Vec<u8>, limits: Limits) -> Result<Self, Refusal> {
        Document::open(format, &bytes, limits)?;
        Ok(Self {
            format,
            limits,
            bytes,
            past: Vec::new(),
            future: Vec::new(),
        })
    }

    /// The file as it is now, to save or to show.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn document(&self) -> Result<Document<'_>, Refusal> {
        Document::open(self.format, &self.bytes, self.limits)
    }

    /// Makes the edits, all or none, as a step of the undo group `group`: a
    /// number the caller picks. Steps made one after another in the same group
    /// are undone together.
    pub fn apply(&mut self, group: u64, edits: &[Edit]) -> Result<Done, Refusal> {
        let done = self.document()?.apply(edits)?;
        if done.bytes == self.bytes {
            return Ok(Done::default());
        }
        let back = Patch::between(&done.bytes, &self.bytes);
        self.bytes = done.bytes;
        self.future.clear();
        match self.past.last_mut().filter(|last| last.id == group) {
            // The newest is taken back first.
            Some(last) => last.patches.insert(0, back),
            None => self.past.push(Group {
                id: group,
                patches: vec![back],
            }),
        }
        self.trim();
        Ok(Done {
            changed: done.changed,
            removed: done.removed,
            added: done.added,
            stale_caches: done.stale_caches,
        })
    }

    fn trim(&mut self) {
        let mut cost: usize = self.past.iter().map(Group::cost).sum();
        let mut gone = 0;
        while cost > MOST_KEPT && gone + 1 < self.past.len() {
            cost -= self.past[gone].cost();
            gone += 1;
        }
        self.past.drain(..gone);
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Takes back the last group. False if there is none.
    pub fn undo(&mut self) -> bool {
        let Some(group) = self.past.pop() else {
            return false;
        };
        self.future.push(group.apply(&mut self.bytes));
        true
    }

    /// Makes the last group taken back again. False if there is none.
    pub fn redo(&mut self) -> bool {
        let Some(group) = self.future.pop() else {
            return false;
        };
        self.past.push(group.apply(&mut self.bytes));
        true
    }
}
