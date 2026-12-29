//! Where the places of an edit are in a version that somebody else has made since. **An edit is
//! only made there if it certainly means the same place and the same thing.** Everything else is
//! `Moved`, and whoever made it is told: nothing is ever put somewhere similar.
//!
//! That is three questions, and every kind of change has to answer them:
//!
//! 1. Is the place found, and couldn't it be another one that looks the same?
//! 2. What it takes away or puts something else in place of: is that what the person saw?
//! 3. What it names elsewhere, such as the cells of a formula: do those names mean the same?
mod book;
mod deck;
mod drift;
mod tree;
mod word;

pub(super) use drift::Drift;
pub(in crate::files) use tree::{Part, follow};

use super::super::edit::Refusal;
use aulora_documents::{Document, Edit, Format as Office, TextFormat, TextRun};
use std::{collections::HashMap, hash::Hash, ops::Range};

fn moved<T>(why: &'static str) -> Result<T, Refusal> {
    Err(Refusal::Moved(why.into()))
}

const PARAGRAPH: &str = "somebody changed or removed that paragraph";
const LOST: &str = "somebody changed what would be removed";
const LOOK: &str = "somebody changed the look of that too";

/// For each old item, where it is among the new ones. Only equal items match, in order.
/// Among several alike, one matches if what is around it does.
pub(in crate::files) fn align<T: Eq + Hash>(old: &[T], new: &[T]) -> Vec<Option<usize>> {
    let mut found = vec![None; old.len()];
    let mut open = vec![(0..old.len(), 0..new.len())];
    while let Some((mut a, mut b)) = open.pop() {
        while !a.is_empty() && !b.is_empty() && old[a.start] == new[b.start] {
            found[a.start] = Some(b.start);
            a.start += 1;
            b.start += 1;
        }
        while !a.is_empty() && !b.is_empty() && old[a.end - 1] == new[b.end - 1] {
            a.end -= 1;
            b.end -= 1;
            found[a.end] = Some(b.end);
        }
        if a.is_empty() || b.is_empty() {
            continue;
        }
        // What stands once on both sides is the same thing, and parts the rest.
        let anchors = anchors(old, new, (a.clone(), b.clone()), |_| true);
        if anchors.is_empty() {
            continue;
        }
        let mut from = (a.start, b.start);
        for (i, j) in anchors {
            open.push((from.0..i, from.1..j));
            // With the anchor itself, which its own stretch then starts with.
            from = (i, j);
        }
        open.push((from.0..a.end, from.1..b.end));
    }
    found
}

/// Items that are there once on each side, the longest row of them that is in order.
fn anchors<T: Eq + Hash>(
    old: &[T],
    new: &[T],
    (a, b): (Range<usize>, Range<usize>),
    says: impl Fn(&T) -> bool,
) -> Vec<(usize, usize)> {
    let mut seen: HashMap<&T, (usize, usize, usize, usize)> = HashMap::new();
    for i in a {
        let known = seen.entry(&old[i]).or_default();
        (known.0, known.1) = (known.0 + 1, i);
    }
    for j in b {
        let known = seen.entry(&new[j]).or_default();
        (known.2, known.3) = (known.2 + 1, j);
    }
    let once = seen.iter().filter(|(item, _)| says(item));
    let once = once.filter(|(_, known)| known.0 == 1 && known.2 == 1);
    let mut pairs: Vec<(usize, usize)> = once.map(|(_, known)| (known.1, known.3)).collect();
    pairs.sort_unstable();
    // The longest rising row: for each length, the pair that ends one lowest.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = Vec::with_capacity(pairs.len());
    for (at, pair) in pairs.iter().enumerate() {
        let place = ends.partition_point(|&end| pairs[end].1 < pair.1);
        before.push(place.checked_sub(1).map(|last| ends[last]));
        if place == ends.len() {
            ends.push(at);
        } else {
            ends[place] = at;
        }
    }
    let mut row = Vec::new();
    let mut next = ends.last().copied();
    while let Some(at) = next {
        row.push(pairs[at]);
        next = before[at];
    }
    row.reverse();
    row
}

/// As [`align`], but only what can't be another item that looks the same. `says` is false for one
/// that is alike wherever it is, such as an empty line.
///
/// What is there once on both sides is found by itself, and parts the rest. Of others there have
/// to be as many as before between two of those, or nobody knows which one is new.
pub(in crate::files) fn certain<T: Eq + Hash>(
    old: &[T],
    new: &[T],
    says: impl Fn(&T) -> bool,
) -> Vec<Option<usize>> {
    let mut found = vec![None; old.len()];
    let known = anchors(old, new, (0..old.len(), 0..new.len()), &says);
    let mut from = (0, 0);
    for (i, j) in known.into_iter().chain([(old.len(), new.len())]) {
        let (a, b) = (&old[from.0..i], &new[from.1..j]);
        for (at, there) in between(a, b) {
            found[from.0 + at] = Some(from.1 + there);
        }
        if let Some(own) = found.get_mut(i) {
            *own = Some(j);
        }
        from = (i + 1, j + 1);
    }
    // Empty lines alone don't show that it is still the same text.
    let mut told = old.iter().zip(&found).filter(|(item, _)| says(item));
    let told = told
        .next()
        .is_none_or(|first| first.1.is_some() || told.any(|(_, found)| found.is_some()));
    if told { found } else { vec![None; old.len()] }
}

/// Items between two that are certain.
fn between<T: Eq + Hash>(old: &[T], new: &[T]) -> Vec<(usize, usize)> {
    if old.len() == new.len() {
        // Some may have been changed, and none came or went.
        let same = (0..old.len()).filter(|&at| old[at] == new[at]);
        return same.map(|at| (at, at)).collect();
    }
    let mut counts: HashMap<&T, (usize, usize)> = HashMap::new();
    for item in old {
        counts.entry(item).or_default().0 += 1;
    }
    for item in new {
        counts.entry(item).or_default().1 += 1;
    }
    let same = |(a, b): &(&T, &T)| a == b && counts.get(a).is_some_and(|held| held.0 == held.1);
    let front = old.iter().zip(new).take_while(same).count();
    let (a, b) = (&old[front..], &new[front..]);
    let back = a.iter().rev().zip(b.iter().rev()).take_while(same).count();
    let front = (0..front).map(|at| (at, at));
    let back = (1..=back).map(|at| (old.len() - at, new.len() - at));
    front.chain(back).collect()
}

/// Whether nothing among these has moved: there are as many, and what is there once on both
/// sides is where it was.
fn stand<T: Eq + Hash>(old: &[T], new: &[T], says: impl Fn(&T) -> bool) -> bool {
    let mut seen: HashMap<&T, (usize, usize)> = HashMap::new();
    for (at, item) in old.iter().enumerate().filter(|(_, item)| says(item)) {
        let known = seen.entry(item).or_default();
        *known = (known.0 + 1, at);
    }
    let mut there: HashMap<&T, (usize, usize)> = HashMap::new();
    for (at, item) in new.iter().enumerate() {
        let known = there.entry(item).or_default();
        *known = (known.0 + 1, at);
    }
    let mut both = seen
        .iter()
        .filter_map(|(item, own)| Some((own, there.get(item)?)));
    old.len() == new.len() && both.all(|(a, b)| a.0 != 1 || b.0 != 1 || a.1 == b.1)
}

/// Whether a text says anything by which it could be known. U+FFFC stands for a picture and the
/// like, whichever it is.
pub(in crate::files) fn says(text: &str) -> bool {
    text.chars().any(|c| !c.is_whitespace() && c != '\u{fffc}')
}

/// The same, and what was changed where it stands: as many items between two that match.
pub(in crate::files) fn nearly(exact: &[Option<usize>], new: usize) -> Vec<Option<usize>> {
    let mut found = exact.to_vec();
    let (mut start, mut from) = (0, 0);
    for end in 0..=exact.len() {
        let to = match exact.get(end) {
            Some(Some(to)) => *to,
            Some(None) => continue,
            None => new,
        };
        if end - start == to - from {
            for (at, slot) in found[start..end].iter_mut().enumerate() {
                *slot = Some(from + at);
            }
        }
        (start, from) = (end + 1, to + 1);
    }
    found
}

/// The place of `at`, or why there is none.
fn placed(map: &[Option<usize>], at: usize, why: &'static str) -> Result<usize, Refusal> {
    match map.get(at) {
        Some(Some(found)) => Ok(*found),
        _ => moved(why),
    }
}

fn open(format: Office, bytes: &[u8]) -> Result<Document<'_>, Refusal> {
    Ok(Document::open(format, bytes, super::view::limits())?)
}

// --- Looks ---

/// What a wanted look says something about, as it is now.
fn kept<T: Clone>(wanted: &Option<T>, all: bool, held: &Option<T>) -> Option<T> {
    held.clone().filter(|_| all || wanted.is_some())
}

/// How a stretch of text looks in what a change would set, or in everything if it clears it.
fn look(
    runs: &[TextRun],
    range: &Range<usize>,
    (wanted, all): (&TextFormat, bool),
) -> Vec<(usize, usize, TextFormat)> {
    let mut found: Vec<(usize, usize, TextFormat)> = Vec::new();
    for run in runs {
        let (start, end) = (run.start.max(range.start), run.end.min(range.end));
        if start >= end {
            continue;
        }
        let held = &run.format;
        let format = TextFormat {
            bold: kept(&wanted.bold, all, &held.bold),
            italic: kept(&wanted.italic, all, &held.italic),
            underline: kept(&wanted.underline, all, &held.underline),
            strike: kept(&wanted.strike, all, &held.strike),
            size: kept(&wanted.size, all, &held.size),
            color: kept(&wanted.color, all, &held.color),
            font: kept(&wanted.font, all, &held.font),
        };
        match found.last_mut() {
            Some((_, last, same)) if *last == start && *same == format => *last = end,
            _ => found.push((start, end, format)),
        }
    }
    found
}

// --- Office files ---

/// Follows two versions of a file through the steps of an edit that are made to both.
pub(super) struct Fit {
    format: Office,
    slides: Option<deck::Slides>,
}

impl Fit {
    pub(super) fn new(format: Office, own: &[u8], theirs: &[u8]) -> Result<Self, Refusal> {
        let slides = match format {
            Office::Pptx => Some(deck::Slides::read(own, theirs)?),
            _ => None,
        };
        Ok(Self { format, slides })
    }

    /// The edits of one step as they are to be made to `theirs`, if they were to be made to
    /// `own`. The next step then comes after both have them.
    pub(super) fn step(
        &mut self,
        own: &[u8],
        theirs: &[u8],
        edits: &[Edit],
    ) -> Result<Vec<Edit>, Refusal> {
        let fitted = match (self.format, &mut self.slides) {
            (Office::Docx, _) => word::fit(own, theirs, edits),
            (_, Some(slides)) => slides.fit(own, theirs, edits),
            _ => book::fit(own, theirs, edits),
        }?;
        // More goes with a slide or a row than what was compared to find it: notes, pictures,
        // looks. All of it has to be what the person saw.
        let (own, theirs) = (open(self.format, own)?, open(self.format, theirs)?);
        for (edit, there) in edits.iter().zip(&fitted) {
            if own.loses(edit)? != theirs.loses(there)? {
                return moved(LOST);
            }
        }
        Ok(fitted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(old: &str, new: &str) -> Vec<Option<usize>> {
        let items = |text: &str| -> Vec<char> { text.chars().collect() };
        align(&items(old), &items(new))
    }

    #[test]
    fn what_is_the_same_is_found_and_nothing_else() {
        assert_eq!(map("abc", "abc"), [Some(0), Some(1), Some(2)]);
        assert_eq!(map("abc", "xabyc"), [Some(1), Some(2), Some(4)]);
        assert_eq!(map("abc", "axc"), [Some(0), None, Some(2)]);
        assert_eq!(map("", "a"), []);
        // Two alike are told apart by their neighbours.
        assert_eq!(
            map("a-b-c", "a-xb-c"),
            [Some(0), Some(1), Some(3), Some(4), Some(5)]
        );
        // One of two that changed places is where it was, and the other isn't found.
        assert_eq!(map("ab", "ba").iter().flatten().count(), 1);
        let long: Vec<u32> = (0..50_000).collect();
        let less: Vec<u32> = long.iter().copied().filter(|n| n % 7 != 3).collect();
        let found = align(&long, &less);
        assert!(
            found
                .iter()
                .zip(&long)
                .all(|(at, n)| at.map(|at| less[at]) == (n % 7 != 3).then_some(*n))
        );
    }

    #[test]
    fn an_item_changed_in_its_place_is_found_only_between_the_same() {
        let near = |old: &str, new: &str| nearly(&map(old, new), new.chars().count());
        assert_eq!(near("abc", "axc"), [Some(0), Some(1), Some(2)]);
        assert_eq!(near("abc", "axyc"), [Some(0), None, Some(3)]);
        assert_eq!(near("ab", "xb"), [Some(0), Some(1)]);
    }
}
