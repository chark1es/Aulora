//! The cross-reference: found from the end of the file and followed back
//! through `/Prev`. Nothing is searched for or rebuilt: where it doesn't say
//! one thing clearly, the file is refused.

use crate::history::History;
use crate::lex::is_white;
use crate::limits::{Budget, Limits, TOO_MUCH};
use crate::value::{Dict, ObjectId};
use crate::{Refusal, header, section};
use std::collections::{BTreeMap, HashSet};

pub(crate) const BROKEN: Refusal = Refusal("the file's cross-reference is damaged");
const ENCRYPTED: Refusal = Refusal("the file is encrypted");

/// Where an object is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Location {
    Free,
    At { offset: usize, generation: u16 },
    In { stream: u32, index: u32 },
}

pub(crate) type Entries = BTreeMap<u32, Location>;

pub(crate) struct Xref {
    pub entries: Entries,
    /// Whether the newest section is a stream, which decides what is appended.
    pub stream: bool,
    /// Where the newest section starts.
    pub start: usize,
    /// The newest trailer, with the bytes it was parsed from.
    pub trailer: Dict,
    pub root: ObjectId,
    /// One more than the highest object number anything claims.
    pub size: u32,
    pub history: History,
    /// Whether some table is one PDFium may not be able to use.
    pub loose: bool,
}

/// Whether readers take an object of this number in a file of `length` bytes:
/// qpdf ignores one past a third of it, an object needing three bytes or more.
pub(crate) fn numbered(number: u32, length: usize) -> bool {
    u64::from(number) <= length as u64 / 3
}

/// Whether the word at `at` stands alone: not the end of a longer word or a
/// name, and not in a comment.
fn whole(data: &[u8], at: usize) -> bool {
    let before = at.checked_sub(1).map(|i| data[i]);
    let apart = before.is_some_and(|b| is_white(b) || b">])}".contains(&b));
    let line = data[..at].iter().rev();
    let mut line = line.take_while(|&&b| b != b'\n' && b != b'\r');
    apart && !line.any(|&b| b == b'%')
}

/// The offset after the last `startxref`: a word of its own, then white space,
/// digits, white space and `%%EOF`. Readers differ on anything looser.
fn start(data: &[u8]) -> Result<usize, Refusal> {
    let from = data.len().saturating_sub(1024);
    let word = b"startxref";
    let found = data[from..].windows(word.len()).rposition(|w| w == word);
    let at = from + found.ok_or(BROKEN)?;
    if !whole(data, at) {
        return Err(BROKEN);
    }
    let rest = &data[at + word.len()..];
    let blank = |from: usize| rest[from..].iter().take_while(|&&b| is_white(b)).count();
    let digits_from = blank(0);
    let digits = rest[digits_from..].iter();
    let count = digits.take_while(|b| b.is_ascii_digit()).count();
    let after = digits_from + count;
    let gap = blank(after);
    let ended = rest[after + gap..].starts_with(b"%%EOF");
    if digits_from == 0 || count == 0 || gap == 0 || !ended {
        return Err(BROKEN);
    }
    let text = std::str::from_utf8(&rest[digits_from..after]).map_err(|_| BROKEN)?;
    text.parse().map_err(|_| BROKEN)
}

/// Adds what an older section lists to what newer ones already said.
fn older(entries: &mut Entries, found: Entries, limits: &Limits) -> Result<(), Refusal> {
    for (number, location) in found {
        entries.entry(number).or_insert(location);
    }
    if entries.len() > limits.objects {
        return Err(TOO_MUCH);
    }
    Ok(())
}

impl Xref {
    pub(crate) fn read(data: &[u8], limits: &Limits, budget: &Budget) -> Result<Self, Refusal> {
        header(data)?;
        let start = start(data)?;
        let mut entries = Entries::new();
        let mut visited = HashSet::new();
        let mut newest: Option<(bool, Dict)> = None;
        let mut size = 0;
        let mut history = History::default();
        let mut loose = false;
        let mut next = Some(start);
        while let Some(offset) = next {
            if !visited.insert(offset) {
                return Err(BROKEN);
            }
            if visited.len() > limits.sections {
                return Err(TOO_MUCH);
            }
            let found = section::read(data, offset, limits, budget)?;
            if found.trailer.has(b"Encrypt") || found.encrypted {
                return Err(ENCRYPTED);
            }
            size = size.max(found.size);
            history.note(&found);
            loose |= found.loose;
            older(&mut entries, found.entries, limits)?;
            next = found.previous;
            newest.get_or_insert((found.stream, found.trailer));
        }
        let (stream, trailer) = newest.ok_or(BROKEN)?;
        // A number past what the file's length can hold is one some readers
        // skip, and a longer file would bring it back.
        let mut used = entries.iter().rev();
        let highest = used.find(|(_, location)| **location != Location::Free);
        if highest.is_some_and(|(&number, _)| !numbered(number, data.len())) {
            return Err(BROKEN);
        }
        let mut xref = Self::new(entries, stream, start, trailer, size)?;
        (xref.history, xref.loose) = (history, loose);
        Ok(xref)
    }

    fn new(
        entries: Entries,
        stream: bool,
        start: usize,
        trailer: Dict,
        size: u64,
    ) -> Result<Self, Refusal> {
        let root = match trailer.get(b"Root") {
            Some(crate::value::Value::Ref(id)) => *id,
            _ => return Err(BROKEN),
        };
        let listed = entries
            .last_key_value()
            .map_or(0, |(n, _)| u64::from(*n) + 1);
        let size = u32::try_from(size.max(listed)).map_err(|_| TOO_MUCH)?;
        Ok(Self {
            entries,
            stream,
            start,
            trailer,
            root,
            size,
            history: History::default(),
            loose: false,
        })
    }
}
