//! What differs between two texts, line by line. The rules are those of 1.x
//! (`packages/core/src/notes/diff.ts`).

use std::collections::BTreeMap;

/// Above this many pairs of lines, a change is shown as one block: the old
/// lines, then the new ones.
const MAX_CELLS: usize = 250_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Same,
    Removed,
    Added,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line<'a> {
    pub kind: Kind,
    pub text: &'a str,
}

fn split(text: &str) -> Vec<&str> {
    if text.is_empty() {
        vec![]
    } else {
        text.split('\n').collect()
    }
}

fn line<'a>(kind: Kind) -> impl Fn(&&'a str) -> Line<'a> {
    move |&text| Line { kind, text }
}

/// Whether so many lines are too many to compare one by one. The product can be more than a number
/// has room for, in a browser with 32 bits.
fn is_large(old: usize, new: usize) -> bool {
    old.saturating_mul(new) > MAX_CELLS
}

/// How many lines two texts have in common at their starts and at their ends.
fn ends(a: &[&str], b: &[&str]) -> (usize, usize) {
    let start = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let (rest_a, rest_b) = (&a[start..], &b[start..]);
    let end = rest_a
        .iter()
        .rev()
        .zip(rest_b.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (start, end)
}

/// Every line of both texts, in order.
pub fn lines<'a>(before: &'a str, after: &'a str) -> Vec<Line<'a>> {
    let (a, b) = (split(before), split(after));
    let (start, end) = ends(&a, &b);
    let (old, new) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    let mut all: Vec<Line<'a>> = a[..start].iter().map(line(Kind::Same)).collect();
    if is_large(old.len(), new.len()) {
        all.extend(old.iter().map(line(Kind::Removed)));
        all.extend(new.iter().map(line(Kind::Added)));
    } else {
        compare(old, new, &mut all);
    }
    all.extend(a[a.len() - end..].iter().map(line(Kind::Same)));
    all
}

/// The lines that only the newer text has, in order. Where [`lines`] shows one block because the
/// change is too large to compare, these are still none that were there before: as many of a line as
/// the older text had count as those.
pub fn added<'a>(before: &'a str, after: &'a str) -> Vec<&'a str> {
    let (a, b) = (split(before), split(after));
    let (start, end) = ends(&a, &b);
    let (old, new) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    if !is_large(old.len(), new.len()) {
        let all = lines(before, after).into_iter();
        let added = all.filter(|line| line.kind == Kind::Added);
        return added.map(|line| line.text).collect();
    }
    let mut left: BTreeMap<&str, usize> = BTreeMap::new();
    for line in old {
        *left.entry(*line).or_default() += 1;
    }
    let mut is_new = |line: &str| match left.get_mut(line) {
        Some(many) if *many > 0 => {
            *many -= 1;
            false
        }
        _ => true,
    };
    new.iter().copied().filter(|line| is_new(line)).collect()
}

/// Keeps as many lines as both have in the same order.
fn compare<'a>(old: &[&'a str], new: &[&'a str], all: &mut Vec<Line<'a>>) {
    let width = new.len() + 1;
    // How many lines both have in common from here to their ends.
    let mut common = vec![0_u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            common[i * width + j] = if old[i] == new[j] {
                common[(i + 1) * width + j + 1] + 1
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        let both = i < old.len() && j < new.len();
        let (kind, text) = if both && old[i] == new[j] {
            (i, j) = (i + 1, j + 1);
            (Kind::Same, old[i - 1])
        } else if j == new.len()
            || (both && common[(i + 1) * width + j] >= common[i * width + j + 1])
        {
            i += 1;
            (Kind::Removed, old[i - 1])
        } else {
            j += 1;
            (Kind::Added, new[j - 1])
        };
        all.push(Line { kind, text });
    }
}

/// A piece of a comparison to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part<'a> {
    Lines(Vec<Line<'a>>),
    /// So many lines that are the same in both, and far from any change.
    Skipped(usize),
}

/// The changes with this many lines around each.
pub fn folded<'a>(lines: &[Line<'a>], around: usize) -> Vec<Part<'a>> {
    let mut near = vec![false; lines.len()];
    for (at, line) in lines.iter().enumerate() {
        if line.kind != Kind::Same {
            let end = (at + around + 1).min(lines.len());
            near[at.saturating_sub(around)..end].fill(true);
        }
    }
    let mut parts = vec![];
    let mut at = 0;
    while at < lines.len() {
        let long = near[at..].iter().take_while(|n| **n == near[at]).count();
        // A note about one line takes as much room as the line.
        parts.push(if near[at] || long == 1 {
            Part::Lines(lines[at..at + long].to_vec())
        } else {
            Part::Skipped(long)
        });
        at += long;
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(before: &str, after: &str) -> String {
        let mark = |line: &Line<'_>| match line.kind {
            Kind::Same => format!(" {}", line.text),
            Kind::Removed => format!("-{}", line.text),
            Kind::Added => format!("+{}", line.text),
        };
        let all = lines(before, after);
        all.iter().map(mark).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn lines_come_go_and_stay() {
        for (before, after, expected) in [
            ("", "", ""),
            ("", "a", "+a"),
            ("a", "", "-a"),
            ("a\nb", "a\nb", " a| b"),
            ("a\nb\nc", "a\nc", " a|-b| c"),
            ("a\nc", "a\nb\nc", " a|+b| c"),
            ("a\nb\nc", "a\nx\nc", " a|-b|+x| c"),
            ("a\nb\nc\nd", "b\nd\ne", "-a| b|-c| d|+e"),
            // The same line several times.
            ("a\na", "a\na\na", " a| a|+a"),
            ("a\n", "a", " a|-"),
        ] {
            assert_eq!(drawn(before, after), expected, "{before:?} {after:?}");
        }
    }

    #[test]
    fn both_texts_can_be_read_back() {
        let before = "one\ntwo\n\nthree\ntwo\nfour";
        let after = "two\nzero\nthree\n\nfour\nfive";
        let all = lines(before, after);
        let read = |not: Kind| {
            let kept = all.iter().filter(|line| line.kind != not);
            kept.map(|line| line.text).collect::<Vec<_>>().join("\n")
        };
        assert_eq!(read(Kind::Added), before);
        assert_eq!(read(Kind::Removed), after);
    }

    #[test]
    fn a_huge_change_is_one_block_between_what_stayed() {
        let many = |word: &str| -> String { (0..600).map(|n| format!("{word} {n}\n")).collect() };
        let before = format!("start\n{}end", many("old"));
        let after = format!("start\n{}end", many("new"));
        let all = lines(&before, &after);
        assert_eq!(all.len(), 1202);
        assert_eq!((all[0].text, all[1201].text), ("start", "end"));
        assert!(all[1..601].iter().all(|line| line.kind == Kind::Removed));
        assert!(all[601..1201].iter().all(|line| line.kind == Kind::Added));
    }

    #[test]
    fn more_lines_than_a_number_has_room_for_are_many() {
        let half = 1 << (usize::BITS / 2);
        assert!(is_large(half, half) && is_large(usize::MAX, 2));
        assert!(!is_large(500, 500) && is_large(500, 501) && !is_large(usize::MAX, 0));
    }

    #[test]
    fn what_was_there_before_is_never_added() {
        let middle: String = (0..1000).map(|n| format!("line {n}\n")).collect();
        let before = format!("first\n{middle}\nlast");
        let after = format!("mine\n{middle}\n\nline 7\nmine too");
        assert!(lines(&before, &after).len() > 2000, "one block");
        assert_eq!(added(&before, &after), ["mine", "", "line 7", "mine too"]);
        // A short text is compared in its order.
        assert_eq!(added("a\nb\nc", "c\na\nx"), ["a", "x"]);
        assert!(added("a\nb", "a").is_empty());
    }

    #[test]
    fn what_is_far_from_a_change_is_folded() {
        let before: String = (0..20).map(|n| format!("{n}\n")).collect();
        let after = before.replace("10\n", "ten\n");
        let all = lines(&before, &after);
        let parts = folded(&all, 2);
        let [Part::Skipped(8), Part::Lines(shown), Part::Skipped(_)] = &parts[..] else {
            panic!("{parts:?}")
        };
        let texts: Vec<_> = shown.iter().map(|line| line.text).collect();
        assert_eq!(texts, ["8", "9", "10", "ten", "11", "12"]);
        assert_eq!(folded(&lines("a", "a"), 2), [Part::Lines(lines("a", "a"))]);
        assert!(folded(&[], 2).is_empty());
    }
}
