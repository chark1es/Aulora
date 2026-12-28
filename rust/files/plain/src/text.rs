//! UTF-8 text. What isn't edited is kept to the byte: a byte-order mark, line
//! endings of each kind, blanks at the ends of lines and a missing last one.

use crate::{Refusal, history::History};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub struct TextLimits {
    /// The file as opened, and as it grows.
    pub bytes: usize,
    /// Edits in one call.
    pub edits: usize,
    /// Text kept so that edits can be undone. The oldest goes first.
    pub undo: usize,
    /// Places a search returns.
    pub found: usize,
}

impl Default for TextLimits {
    fn default() -> Self {
        Self {
            bytes: 16 << 20,
            edits: 10_000,
            undo: 64 << 20,
            found: 10_000,
        }
    }
}

/// How a file's text is best shown. It is never run, whatever it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Markdown,
    Csv,
    Code,
}

impl Kind {
    /// From the file's name alone.
    pub fn of(name: &str) -> Self {
        let extension = name.rsplit_once('.').map(|n| n.1.to_ascii_lowercase());
        match extension.as_deref() {
            Some("md" | "markdown") => Self::Markdown,
            Some("csv" | "tsv" | "tab") => Self::Csv,
            None | Some("" | "txt" | "text" | "log") => Self::Text,
            Some(_) => Self::Code,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }

    /// The one that starts at `at`, if a line ends there.
    fn at(text: &str, at: usize) -> Option<Self> {
        match text.as_bytes().get(at)? {
            b'\n' => Some(Self::Lf),
            b'\r' if text.as_bytes().get(at + 1) == Some(&b'\n') => Some(Self::CrLf),
            b'\r' => Some(Self::Cr),
            _ => None,
        }
    }
}

/// A line, by the bytes it takes without its ending.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Line {
    pub start: usize,
    pub end: usize,
    /// None for a last line that nothing ends.
    pub ending: Option<LineEnding>,
}

/// Replace `start..end`, which held `seen`. Offsets count bytes of the text,
/// without the byte-order mark. A line break in `text` may be written any way:
/// it takes the form of those around it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub seen: String,
    pub text: String,
}

/// What a client needs to show the file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TextModel {
    pub text: String,
    pub byte_order_mark: bool,
    /// The ending most lines have; None if there is one line.
    pub ending: Option<LineEnding>,
    pub mixed_endings: bool,
    pub can_undo: bool,
    pub can_redo: bool,
}

/// Where a search found something.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Found {
    pub start: usize,
    pub end: usize,
}

/// One replacement as it was made.
#[derive(Clone, Debug)]
struct Change {
    start: usize,
    old: String,
    new: String,
}

pub struct TextFile {
    byte_order_mark: bool,
    text: String,
    limits: TextLimits,
    /// The changes of each call, in ascending order.
    history: History<Vec<Change>>,
}

const MARK: &[u8] = b"\xef\xbb\xbf";
const BIG: Refusal = Refusal("the text is too large to edit");

/// `changes` ascend and don't overlap, and count from the text as it is.
fn made(text: &str, changes: &[Change]) -> String {
    let grown: usize = changes.iter().map(|c| c.new.len()).sum();
    let mut out = String::with_capacity(text.len() + grown);
    let mut at = 0;
    for change in changes {
        out.push_str(&text[at..change.start]);
        out.push_str(&change.new);
        at = change.start + change.old.len();
    }
    out.push_str(&text[at..]);
    out
}

/// The changes that take `changes` back, counting from the text they made.
fn reversed(changes: &[Change]) -> Vec<Change> {
    let (mut added, mut removed) = (0, 0);
    let each = changes.iter().map(|change| {
        let start = change.start + added - removed;
        added += change.new.len();
        removed += change.old.len();
        Change {
            start,
            old: change.new.clone(),
            new: change.old.clone(),
        }
    });
    each.collect()
}

impl TextFile {
    pub fn open(bytes: &[u8], limits: TextLimits) -> Result<Self, Refusal> {
        if bytes.len() > limits.bytes {
            return Err(BIG);
        }
        let inside = bytes.strip_prefix(MARK);
        let text = std::str::from_utf8(inside.unwrap_or(bytes));
        let text = text.map_err(|_| Refusal("the file isn't UTF-8 text"))?;
        if text.contains('\0') {
            return Err(Refusal("the file holds binary data, not text"));
        }
        Ok(Self {
            byte_order_mark: inside.is_some(),
            text: text.to_owned(),
            limits,
            history: History::default(),
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The file as it would be saved now.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mark = if self.byte_order_mark { MARK } else { b"" };
        [mark, self.text.as_bytes()].concat()
    }

    pub fn lines(&self) -> impl Iterator<Item = Line> + '_ {
        let mut next = Some(0);
        std::iter::from_fn(move || {
            let start = next?;
            let rest = &self.text[start..];
            let end = start + rest.find(['\n', '\r']).unwrap_or(rest.len());
            let ending = LineEnding::at(&self.text, end);
            next = ending.map(|e| end + e.as_str().len());
            Some(Line { start, end, ending })
        })
    }

    pub fn model(&self) -> TextModel {
        let mut counts = [
            (LineEnding::Lf, 0usize),
            (LineEnding::CrLf, 0),
            (LineEnding::Cr, 0),
        ];
        for ending in self.lines().filter_map(|line| line.ending) {
            for count in &mut counts {
                count.1 += usize::from(count.0 == ending);
            }
        }
        let used = counts.iter().filter(|c| c.1 > 0);
        // The first of those as frequent, so that the answer doesn't waver.
        let most = used.clone().rev().max_by_key(|c| c.1);
        TextModel {
            text: self.text.clone(),
            byte_order_mark: self.byte_order_mark,
            ending: most.map(|c| c.0),
            mixed_endings: used.count() > 1,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
        }
    }

    /// The ending of the line `at` is in, else of the one before it.
    fn ending(&self, at: usize) -> LineEnding {
        let breaks = ['\n', '\r'];
        let after = self.text[at..].find(breaks).map(|n| at + n);
        let found = after.or_else(|| {
            let last = self.text[..at].rfind(breaks)?;
            let pair = self.text[..=last].ends_with("\r\n");
            Some(last - usize::from(pair))
        });
        let found = found.and_then(|n| LineEnding::at(&self.text, n));
        found.unwrap_or(LineEnding::Lf)
    }

    /// Whether an edit can start or stop there.
    fn between(&self, at: usize) -> bool {
        let pair = at > 0 && self.text.as_bytes()[..at].ends_with(b"\r");
        self.text.is_char_boundary(at) && !(pair && self.text[at..].starts_with('\n'))
    }

    fn change(&self, edit: &TextEdit) -> Result<Change, Refusal> {
        let inside = edit.start <= edit.end && edit.end <= self.text.len();
        if !inside || !self.between(edit.start) || !self.between(edit.end) {
            return Err(Refusal("the range isn't in the text"));
        }
        if self.text[edit.start..edit.end] != edit.seen {
            return Err(Refusal("the text changed since it was read"));
        }
        if edit.text.contains('\0') {
            return Err(Refusal("the new text holds a character text can't store"));
        }
        let mut new = edit.text.replace("\r\n", "\n").replace('\r', "\n");
        let ending = self.ending(edit.start);
        if ending != LineEnding::Lf {
            new = new.replace('\n', ending.as_str());
        }
        Ok(Change {
            start: edit.start,
            old: edit.seen.clone(),
            new,
        })
    }

    /// All the edits or none, as one step of the undo group `group`. Each
    /// counts from the text as it is now, not as the ones before it leave it.
    pub fn apply(&mut self, group: u64, edits: &[TextEdit]) -> Result<(), Refusal> {
        if edits.len() > self.limits.edits {
            return Err(Refusal("too many edits at once"));
        }
        self.replace(group, edits)
    }

    /// `apply` for edits this crate worked out, however many there are.
    fn replace(&mut self, group: u64, edits: &[TextEdit]) -> Result<(), Refusal> {
        let changes = edits.iter().map(|edit| self.change(edit));
        let mut changes = changes.collect::<Result<Vec<_>, _>>()?;
        changes.sort_by_key(|c| (c.start, c.start + c.old.len()));
        let overlap = |w: &[Change]| {
            let same = w[1].start == w[0].start;
            same || w[1].start < w[0].start + w[0].old.len()
        };
        if changes.windows(2).any(overlap) {
            return Err(Refusal("two edits overlap"));
        }
        changes.retain(|c| c.old != c.new);
        if changes.is_empty() {
            return Ok(());
        }
        let size = |f: fn(&Change) -> usize| changes.iter().map(f).sum::<usize>();
        let (added, removed) = (size(|c| c.new.len()), size(|c| c.old.len()));
        if self.text.len() + added - removed > self.limits.bytes {
            return Err(BIG);
        }
        self.text = made(&self.text, &changes);
        self.history.push(group, changes, added + removed);
        self.history.trim(self.limits.undo);
        Ok(())
    }

    /// Edits to the grid the text holds, as one step.
    pub fn apply_csv(
        &mut self,
        group: u64,
        grid: &crate::Grid,
        edit: &crate::CsvEdit,
    ) -> Result<(), Refusal> {
        let edits = grid.plan(&self.text, edit)?;
        self.replace(group, &edits)
    }

    /// Takes back the last group. False if there is none.
    pub fn undo(&mut self) -> bool {
        let Some(steps) = self.history.undo() else {
            return false;
        };
        for changes in steps.iter().rev() {
            self.text = made(&self.text, &reversed(changes));
        }
        true
    }

    /// Makes the last group taken back again. False if there is none.
    pub fn redo(&mut self) -> bool {
        let Some(steps) = self.history.redo() else {
            return false;
        };
        for changes in steps {
            self.text = made(&self.text, changes);
        }
        true
    }

    /// Where `wanted` stands, first to last, without overlap. A search that
    /// ignores case compares letters in lower case, one by one.
    pub fn find(&self, wanted: &str, ignore_case: bool) -> Vec<Found> {
        let (mut found, mut at) = (Vec::new(), 0);
        while !wanted.is_empty() && found.len() < self.limits.found {
            let next = if ignore_case {
                folded(&self.text, at, wanted)
            } else {
                let hit = self.text[at..].find(wanted).map(|n| at + n);
                hit.map(|start| start..start + wanted.len())
            };
            let Some(Range { start, end }) = next else {
                break;
            };
            found.push(Found { start, end });
            at = end;
        }
        found
    }
}

fn folded(text: &str, from: usize, wanted: &str) -> Option<Range<usize>> {
    let lower: Vec<char> = wanted.chars().flat_map(char::to_lowercase).collect();
    let starts = text[from..].char_indices().map(|(n, _)| from + n);
    let mut hits = starts.filter_map(|start| {
        let mut left = lower.iter().peekable();
        for (n, c) in text[start..].char_indices() {
            if left.peek().is_none() {
                return Some(start..start + n);
            }
            if !c.to_lowercase().all(|c| left.next() == Some(&c)) {
                return None;
            }
        }
        left.peek().is_none().then_some(start..text.len())
    });
    hits.next()
}
