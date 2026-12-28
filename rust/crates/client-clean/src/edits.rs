//! A cleaned file as pieces of the original and new bytes.
use crate::{Kind, Outcome, Tells, Why, source::Source};
use std::{
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
};

/// More than any real file needs. Each is a few bytes of memory.
const MOST_EDITS: usize = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    /// These bytes of the original.
    Keep(Range<u64>),
    New(Vec<u8>),
    /// As many zeros. A film's data stays where it is, so what was private there becomes
    /// zeros and doesn't go away.
    Zeros(u64),
}

impl Piece {
    pub fn size(&self) -> u64 {
        match self {
            Self::Keep(range) => range.end - range.start,
            Self::New(bytes) => bytes.len() as u64,
            Self::Zeros(count) => *count,
        }
    }

    /// A part of it, counted from its own beginning.
    fn part(&self, range: Range<u64>) -> Self {
        match self {
            Self::Keep(all) => Self::Keep(all.start + range.start..all.start + range.end),
            Self::New(bytes) => Self::New(bytes[range.start as usize..range.end as usize].to_vec()),
            Self::Zeros(_) => Self::Zeros(range.end - range.start),
        }
    }
}

/// How the file to send comes out of the original, of which it holds nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    kind: Kind,
    size: u64,
    pieces: Vec<Piece>,
    tells: Tells,
}

impl Plan {
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// What the original says and the cleaned file doesn't. For a
    /// [`question`](crate::question), if the original itself could be kept.
    pub fn tells(&self) -> Tells {
        self.tells
    }

    /// Of the cleaned file, in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// One after the other they are the cleaned file.
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// The pieces of a part of the cleaned file, for an upload that goes part by part. What
    /// lies behind its end is left out.
    pub fn part(&self, range: Range<u64>) -> Vec<Piece> {
        cut(&self.pieces, &range)
    }

    /// Reads a part of the cleaned file, with the original at hand.
    ///
    /// # Errors
    ///
    /// If the original can't be read, or is shorter than it was.
    pub fn read(&self, file: &mut (impl Read + Seek), range: Range<u64>) -> io::Result<Vec<u8>> {
        let mut all = Vec::new();
        for piece in self.part(range) {
            let length = usize::try_from(piece.size()).map_err(io::Error::other)?;
            match piece {
                Piece::New(bytes) => all.extend(bytes),
                Piece::Zeros(_) => all.resize(all.len() + length, 0),
                Piece::Keep(range) => {
                    let from = all.len();
                    all.resize(from + length, 0);
                    file.seek(SeekFrom::Start(range.start))?;
                    file.read_exact(&mut all[from..])?;
                }
            }
        }
        Ok(all)
    }
}

/// The pieces of a part of what they make together.
pub fn cut(pieces: &[Piece], range: &Range<u64>) -> Vec<Piece> {
    let (mut parts, mut at) = (Vec::new(), 0);
    for piece in pieces {
        let size = piece.size();
        let from = range.start.max(at);
        let to = range.end.min(at + size);
        if from < to {
            parts.push(piece.part(from - at..to - at));
        }
        at += size;
    }
    parts
}

/// Adds a piece, and makes one out of two that belong together.
pub fn push(pieces: &mut Vec<Piece>, piece: Piece) {
    if piece.size() == 0 {
        return;
    }
    match (pieces.last_mut(), &piece) {
        (Some(Piece::Keep(last)), Piece::Keep(next)) if last.end == next.start => {
            last.end = next.end;
        }
        (Some(Piece::New(last)), Piece::New(next)) => last.extend_from_slice(next),
        (Some(Piece::Zeros(last)), Piece::Zeros(next)) => *last += next,
        _ => pieces.push(piece),
    }
}

/// Decides whether these pieces are the original after all.
pub async fn settle(source: &mut Source, kind: Kind, pieces: Vec<Piece>) -> Result<Outcome, Why> {
    let size: u64 = pieces.iter().map(Piece::size).sum();
    if size == source.size {
        let (mut same, mut at) = (true, 0);
        for piece in &pieces {
            same = match piece {
                Piece::Keep(range) => range.start == at,
                Piece::New(bytes) => source.holds(at, bytes).await?,
                Piece::Zeros(count) => source.is_blank(at, *count).await?,
            };
            if !same {
                break;
            }
            at += piece.size();
        }
        if same {
            return Ok(Outcome::Clean(kind));
        }
    }
    Ok(Outcome::Cleaned(Plan {
        kind,
        size,
        pieces,
        tells: source.tells,
    }))
}

/// Changes to a file that keeps its length and its places.
#[derive(Default)]
pub struct Edits {
    list: Vec<(Range<u64>, Option<Vec<u8>>)>,
}

impl Edits {
    fn add(&mut self, range: Range<u64>, bytes: Option<Vec<u8>>) -> Result<(), Why> {
        if range.start >= range.end {
            return Ok(());
        }
        if self.list.len() >= MOST_EDITS {
            return Err(Why::TooLarge);
        }
        self.list.push((range, bytes));
        Ok(())
    }

    pub fn zeros(&mut self, range: Range<u64>) -> Result<(), Why> {
        self.add(range, None)
    }

    /// Writes over what is there.
    pub fn write(&mut self, at: u64, bytes: &[u8]) -> Result<(), Why> {
        self.add(at..at + bytes.len() as u64, Some(bytes.to_vec()))
    }

    pub fn append(&mut self, other: Self) -> Result<(), Why> {
        for (range, bytes) in other.list {
            self.add(range, bytes)?;
        }
        Ok(())
    }

    /// The file up to `end`, with all changes.
    pub fn pieces(mut self, end: u64) -> Result<Vec<Piece>, Why> {
        self.list.sort_by_key(|(range, _)| (range.start, range.end));
        let (mut pieces, mut at) = (Vec::new(), 0);
        for (range, bytes) in self.list {
            if range.end > end {
                return Err(Why::Damaged);
            }
            match bytes {
                // Two parts of one file can name the same private bytes.
                None => {
                    if range.end <= at {
                        continue;
                    }
                    push(&mut pieces, Piece::Keep(at..range.start.max(at)));
                    push(&mut pieces, Piece::Zeros(range.end - range.start.max(at)));
                }
                Some(bytes) => {
                    if range.start < at {
                        return Err(Why::Damaged);
                    }
                    push(&mut pieces, Piece::Keep(at..range.start));
                    push(&mut pieces, Piece::New(bytes));
                }
            }
            at = range.end;
        }
        push(&mut pieces, Piece::Keep(at..end.max(at)));
        Ok(pieces)
    }
}
