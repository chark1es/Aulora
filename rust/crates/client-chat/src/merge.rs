//! A text that someone writes in while somebody else changes it: where the caret goes, and how
//! both changes become one text. Everything counts in bytes, and never splits a letter.

use std::{collections::HashSet, ops::Range};

/// How much two texts have in common at their beginnings and at their ends.
fn common(one: &str, other: &str) -> (usize, usize) {
    let same = |(a, b): &(char, char)| a == b;
    let length = |pairs: &mut dyn Iterator<Item = (char, char)>| -> usize {
        pairs.take_while(same).map(|(c, _)| c.len_utf8()).sum()
    };
    let before = length(&mut one.chars().zip(other.chars()));
    let (one, other) = (&one[before..], &other[before..]);
    let after = length(&mut one.chars().rev().zip(other.chars().rev()));
    (before, after)
}

/// Where a caret or a selection of the `old` text stands in the `new` one. It keeps its
/// distance to the end if what changed is before it, and else to the start. What somebody
/// else puts right beside a selection isn't part of it, or the next letter would delete it.
pub fn follow(old: &str, new: &str, chosen: Range<usize>) -> Range<usize> {
    let (before, _) = common(old, new);
    let from_end = |at: usize| {
        let after = old.len() - at.min(old.len());
        new.len().saturating_sub(after).max(before)
    };
    let end = if chosen.end <= before {
        chosen.end
    } else {
        from_end(chosen.end)
    };
    let start = if chosen.is_empty() {
        end
    } else if chosen.start < before {
        chosen.start
    } else {
        from_end(chosen.start)
    };
    let whole = |at| new.floor_char_boundary(at);
    whole(start.min(end))..whole(end)
}

/// Two lists of lines with up to so many pairs are compared exactly.
const EXACT: usize = 1_000_000;

/// Lines of the old text, and what stands there now.
type Hunk = (Range<usize>, Range<usize>);

/// Where two texts differ, line by line.
fn hunks(old: &[&str], new: &[&str]) -> Vec<Hunk> {
    let front = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (a, b) = (&old[front..], &new[front..]);
    let back = a.iter().rev().zip(b.iter().rev());
    let back = back.take_while(|(a, b)| a == b).count();
    let (a, b) = (&a[..a.len() - back], &b[..b.len() - back]);
    if a.is_empty() && b.is_empty() {
        return vec![];
    }
    if a.len().saturating_mul(b.len()) > EXACT {
        return vec![(front..front + a.len(), front..front + b.len())];
    }
    // The longest part that both have, from each place to the end.
    let wide = b.len() + 1;
    let mut longest = vec![0_u32; (a.len() + 1) * wide];
    for row in (0..a.len()).rev() {
        for column in (0..b.len()).rev() {
            longest[row * wide + column] = if a[row] == b[column] {
                longest[(row + 1) * wide + column + 1] + 1
            } else {
                longest[(row + 1) * wide + column].max(longest[row * wide + column + 1])
            };
        }
    }
    let (mut row, mut column) = (0, 0);
    let (mut from, mut to) = (0, 0);
    let mut all = vec![];
    let mut add = |rows: Range<usize>, columns: Range<usize>| {
        if !rows.is_empty() || !columns.is_empty() {
            all.push((
                front + rows.start..front + rows.end,
                front + columns.start..front + columns.end,
            ));
        }
    };
    while row < a.len() && column < b.len() {
        if a[row] == b[column] {
            add(from..row, to..column);
            (row, column) = (row + 1, column + 1);
            (from, to) = (row, column);
        } else if longest[(row + 1) * wide + column] >= longest[row * wide + column + 1] {
            row += 1;
        } else {
            column += 1;
        }
    }
    add(from..a.len(), to..b.len());
    all
}

/// Whether two changes are about the same lines, or put something at the same place.
fn meet(one: &Range<usize>, other: &Range<usize>) -> bool {
    if one.is_empty() && other.is_empty() {
        return one.start == other.start;
    }
    one.start < other.end && other.start < one.end
}

/// Goes through both changes of `base`, line by line. Where they meet, `decide` gets the lines of
/// `base`, of `mine` and of `theirs`, and says what stands there. It also says whether a line that
/// both took away is there again: somebody has moved it, and it was moved or removed by the other.
fn merged(
    base: &str,
    mine: &str,
    theirs: &str,
    mut decide: impl FnMut([&[&str]; 3]) -> Option<Vec<String>>,
) -> Option<(String, bool)> {
    let lines = |text| str::split(text, '\n').collect::<Vec<_>>();
    let (base, mine, theirs) = (lines(base), lines(mine), lines(theirs));
    let (own, others) = (hunks(&base, &mine), hunks(&base, &theirs));
    let (mut own, mut others) = (own.into_iter().peekable(), others.into_iter().peekable());
    let mut all: Vec<String> = vec![];
    let (mut gone, mut new) = (HashSet::new(), HashSet::new());
    let put = |all: &mut Vec<String>, lines: &[&str]| {
        all.extend(lines.iter().map(|line| (*line).to_owned()));
    };
    // The next line of each text that isn't dealt with.
    let (mut at, mut here, mut there) = (0, 0, 0);
    loop {
        // What stands before a place comes first, and of two at one place mine does.
        let order = |hunk: &Hunk| (hunk.0.start, hunk.0.end);
        let next = [own.peek(), others.peek()].map(|hunk| hunk.map(order));
        let is_mine = match next {
            [None, None] => break,
            [Some(mine), Some(theirs)] => mine <= theirs,
            [mine, _] => mine.is_some(),
        };
        let first = if is_mine { own.next() } else { others.next() };
        let Some((mut range, _)) = first.clone() else {
            break;
        };
        let (mut mine_to, mut theirs_to) = if is_mine {
            (first, None)
        } else {
            (None, first)
        };
        loop {
            if let Some(hunk) = own.next_if(|hunk| meet(&hunk.0, &range)) {
                range.end = range.end.max(hunk.0.end);
                mine_to = Some(hunk);
            } else if let Some(hunk) = others.next_if(|hunk| meet(&hunk.0, &range)) {
                range.end = range.end.max(hunk.0.end);
                theirs_to = Some(hunk);
            } else {
                break;
            }
        }
        let same = range.start - at;
        put(&mut all, &base[at..range.start]);
        (here, there) = (here + same, there + same);
        // Behind the last change of a side, its lines are those of the old text again.
        let end = |to: &Option<Hunk>, from: usize| match to {
            Some((old, new)) => new.end + (range.end - old.end),
            None => from + range.len(),
        };
        let (here_to, there_to) = (end(&mine_to, here), end(&theirs_to, there));
        let (ours, other) = (&mine[here..here_to], &theirs[there..there_to]);
        let old = &base[range.clone()];
        let (is_ours, is_theirs) = (mine_to.is_some(), theirs_to.is_some());
        if is_ours && is_theirs && ours != other {
            all.extend(decide([old, ours, other])?);
        } else {
            let now = if is_ours { ours } else { other };
            put(&mut all, now);
            if is_ours && is_theirs {
                gone.extend(old.iter().copied().filter(|line| !now.contains(line)));
            } else {
                new.extend(now.iter().copied().filter(|line| !old.contains(line)));
            }
        }
        (at, here, there) = (range.end, here_to, there_to);
    }
    put(&mut all, &base[at..]);
    let is_back = gone.intersection(&new).any(|line| !line.trim().is_empty());
    Some((all.join("\n"), is_back))
}

/// Both had the text `base`. Somebody made `theirs` of it, and this person `mine`, such as
/// while they were composing a word. This is the text with both changes. If they are about the
/// same part, theirs stays and what this person wrote stands beside it. So it is only for whoever
/// sees it at once and goes on with it: use [`joined`] for anything that is sent by itself.
pub fn carry(base: &str, mine: &str, theirs: &str) -> String {
    if mine == base || mine == theirs {
        return theirs.to_owned();
    }
    if theirs == base {
        return mine.to_owned();
    }
    let both = merged(base, mine, theirs, |[base, mine, theirs]| {
        if base.is_empty() {
            // Each has put something there.
            let all = mine.iter().chain(theirs);
            return Some(all.map(|line| (*line).to_owned()).collect());
        }
        let text = beside(&base.join("\n"), &mine.join("\n"), &theirs.join("\n"));
        let is_gone = theirs.is_empty() && text.is_empty();
        Some(if is_gone { vec![] } else { vec![text] })
    });
    // It never says that there is none.
    both.map_or_else(|| beside(base, mine, theirs), |(text, _)| text)
}

/// The same within a few lines, where each side has one change from its first letter to its last.
fn beside(base: &str, mine: &str, theirs: &str) -> String {
    let (before, after) = common(base, mine);
    let gone = before..base.len() - after;
    let written = &mine[before..mine.len() - after];
    let (first, last) = common(base, theirs);
    let changed = first..base.len() - last;
    let apart = gone.end <= changed.start || changed.end <= gone.start;
    let place = if apart {
        follow(base, theirs, gone)
    } else {
        // Neither of them loses anything this way.
        let end = follow(base, theirs, gone.end..gone.end).end;
        end..end
    };
    format!(
        "{}{written}{}",
        &theirs[..place.start],
        &theirs[place.end..]
    )
}

/// Everywhere in `base` that the change to `new` can have been. Of two equal letters nobody can say
/// which one is the new one, and then it is the place of both.
fn changed(base: &str, new: &str) -> Range<usize> {
    let same = |(a, b): &(char, char)| a == b;
    let length = |pairs: &mut dyn Iterator<Item = (char, char)>| -> usize {
        pairs.take_while(same).map(|(c, _)| c.len_utf8()).sum()
    };
    let first = length(&mut base.chars().zip(new.chars()));
    let last = length(&mut base.chars().rev().zip(new.chars().rev()));
    let end = base.len() - last;
    let start = first.min(end).min(new.len() - last);
    // What is gone can have begun anywhere from there to `first`.
    let gone = (first + base.len()).saturating_sub(new.len());
    start..end.max(first).max(gone)
}

/// The same as [`carry`] for what is sent without anybody looking at it. Nothing if the two changes
/// are about the same place, or right beside each other: then somebody has to choose. Whether both
/// orders give the same text says nothing about that. Of `Room 一`, one can have made `Room 二` and
/// the other `Room 二二`, and nobody meant `Room 二二二`.
pub fn carry_apart(base: &str, mine: &str, theirs: &str) -> Option<String> {
    if mine == base || mine == theirs {
        return Some(theirs.to_owned());
    }
    if theirs == base {
        return Some(mine.to_owned());
    }
    let (text, is_back) = merged(base, mine, theirs, |[base, mine, theirs]| {
        if base.is_empty() {
            return None;
        }
        let (base, mine, theirs) = (base.join("\n"), mine.join("\n"), theirs.join("\n"));
        let (own, other) = (changed(&base, &mine), changed(&base, &theirs));
        let is_apart = own.end < other.start || other.end < own.start;
        is_apart.then(|| vec![beside(&base, &mine, &theirs)])
    })?;
    (!is_back).then_some(text)
}

/// `now` and `left` were both made of `base`, and neither knew of the other. This is the text with
/// both changes, or nothing if they exclude each other: then somebody has to choose. They do if they
/// changed the same line, each in its own way, or put something else at the same place. So do two
/// that moved the same line, or if one moved it and the other took it away. That they are about other words of the line isn't enough: of `10 June`, one can have made `12 June` and the
/// other `10 July`, and nobody meant `12 July`.
pub fn joined(base: &str, now: &str, left: &str) -> Option<String> {
    if now == base || now == left {
        return Some(left.to_owned());
    }
    if left == base {
        return Some(now.to_owned());
    }
    let (text, is_back) = merged(base, now, left, |_| None)?;
    (!is_back).then_some(text)
}

/// Whether these words stand in the text, and aren't only a part of others.
fn has(text: &str, words: &str) -> bool {
    let is_word = |letter: Option<char>| letter.is_some_and(char::is_alphanumeric);
    let (first, last) = (words.chars().next(), words.chars().next_back());
    text.match_indices(words).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + words.len()..].chars().next();
        !(is_word(before) && is_word(first) || is_word(last) && is_word(after))
    })
}

/// What an earlier start `left` in a field, and what somebody has typed there `now` without knowing
/// of it, because it couldn't be read. `base` is the text that they began from. Nothing of either
/// is lost: if they can't be [`joined`], they stand one after the other. So it is only for a draft
/// that somebody sees before it goes.
pub fn both(base: &str, now: &str, left: &str) -> String {
    if let Some(both) = joined(base, now, left) {
        return both;
    }
    if has(left, now) {
        return left.to_owned();
    }
    if has(now, left) {
        return now.to_owned();
    }
    let is_long = now.contains('\n') || left.contains('\n');
    let between = if is_long { "\n" } else { " " };
    format!("{left}{between}{now}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caret_stays_with_its_words_when_others_write() {
        let old = "one two three";
        for (new, caret, wanted) in [
            // Before the caret, behind it, and around it.
            ("one and two three", 8, 12),
            ("one two three four", 7, 7),
            ("one 2 three", 7, 5),
            ("", 7, 0),
            (old, 13, 13),
        ] {
            assert_eq!(follow(old, new, caret..caret), wanted..wanted, "{new}");
        }
    }

    #[test]
    fn a_selection_never_takes_in_what_others_write_beside_it() {
        let old = "one two three";
        for new in [
            old,
            "one and two three",
            "one two and three",
            "none two three",
            "one two three four",
        ] {
            assert_eq!(&new[follow(old, new, 4..7)], "two", "{new}");
        }
        // It is gone, so only its place is left.
        assert_eq!(follow(old, "one  three", 4..7), 4..4);
        // Two letters that begin with the same byte.
        assert_eq!(follow("é", "è", 2..2), 2..2);
        assert_eq!(follow("aé", "aèx", 3..3), 4..4);
    }

    #[test]
    fn what_was_left_and_what_is_typed_are_both_there() {
        for (base, now, left, wanted) in [
            (
                "",
                "Bring tar",
                "I have a ladder",
                "I have a ladder Bring tar",
            ),
            ("", "Bring tar", "one\ntwo", "one\ntwo\nBring tar"),
            // Changes in two lines are one text, and in one line nobody guesses.
            ("one\ntwo", "one\ntwo 2", "1 one\ntwo", "1 one\ntwo 2"),
            ("Room 10", "Room 12", "Room 13", "Room 13 Room 12"),
            // A part of a word isn't that word.
            ("", "no", "not today", "not today no"),
            ("", "Room 1", "Room 12", "Room 12 Room 1"),
            // Nobody typed, or it is there already.
            ("one", "one", "zero one", "zero one"),
            ("", "", "Bring tar", "Bring tar"),
            (
                "",
                "Bring tar and nails",
                "Bring tar",
                "Bring tar and nails",
            ),
            ("one", "one two", "one", "one two"),
        ] {
            assert_eq!(both(base, now, left), wanted, "{now} and {left}");
        }
    }

    #[test]
    fn two_changes_are_joined_only_if_they_do_not_exclude_each_other() {
        let base = "ONE\ntwo\nthree\nfour";
        for (now, left, wanted) in [
            // Several changes on one side, with one of the other side between them.
            (
                "ONE\nXtwo\nthree\nfourY",
                "ONE\ntwo\nTHREE\nfour",
                Some("ONE\nXtwo\nTHREE\nfourY"),
            ),
            (
                "ONE\nnew\ntwo\nthree\nfour",
                "ONE\ntwo\nfour\nfive",
                Some("ONE\nnew\ntwo\nfour\nfive"),
            ),
            // The same line, right beside it, and all of it.
            ("ONE\n2\nthree\nfour", "ONE\nTWO\nthree\nfour", None),
            ("ONE\n2\nthree\nfour", "ONE\nthree\nfour", None),
            ("ONE\n2\nthree\nfour", "", None),
            // The same place, and the same words there.
            ("ONE\na\ntwo\nthree\nfour", "ONE\nb\ntwo\nthree\nfour", None),
            (
                "ONE\na\ntwo\nthree\nfour",
                "ONE\na\ntwo\nthree\n4",
                Some("ONE\na\ntwo\nthree\n4"),
            ),
            (base, "ONE", Some("ONE")),
            ("ONE", base, Some("ONE")),
            ("ONE", "ONE", Some("ONE")),
        ] {
            assert_eq!(joined(base, now, left).as_deref(), wanted, "{now} {left}");
            assert_eq!(joined(base, left, now).as_deref(), wanted, "{left} {now}");
        }
        // One moves a line, and the other one moves it too, removes it, or leaves it alone.
        let base = "H\na\nb\nc\nX\nd\ne\nf";
        let up = "H\nX\na\nb\nc\nd\ne\nf";
        for (other, wanted) in [
            ("H\na\nb\nc\nd\ne\nf\nX", None),
            ("H\na\nb\nc\nd\ne\nf", None),
            (up, Some(up)),
            ("H\na\nb\nc\nX\nd\ne\nF", Some("H\nX\na\nb\nc\nd\ne\nF")),
        ] {
            assert_eq!(joined(base, up, other).as_deref(), wanted, "{other}");
            assert_eq!(joined(base, other, up).as_deref(), wanted, "{other}");
        }
        // The same line taken away by both is just gone.
        assert_eq!(
            joined("a\nX\nb", "a\nb", "a\nb\nc").as_deref(),
            Some("a\nb\nc")
        );
        for (base, now, left) in [
            ("Room 10", "Room 12", "Room 13"),
            ("Room 10", "Room 1", "Room 12"),
            ("Room 1", "Room 12", "Room 13"),
            ("10 June", "12 June", "10 July"),
            ("", "Bring tar", "Bring nails"),
        ] {
            assert_eq!(joined(base, now, left), None, "{now} and {left}");
        }
        assert_eq!(joined("", "", "Bring tar").as_deref(), Some("Bring tar"));
        assert_eq!(
            joined("a\r\nb", "1\r\nb", "a\r\n2").as_deref(),
            Some("1\r\n2")
        );
    }

    #[test]
    fn a_word_stays_in_its_line_when_others_write_above_and_below() {
        let base = "one\ntwo\nthree\nfour";
        let theirs = "1\ntwo\nthree\n4";
        assert_eq!(
            carry(base, "one\ntwo\n3\nfour", theirs),
            "1\ntwo\n3\n4",
            "and the old word is gone"
        );
        // Several of mine, and one of theirs between them.
        let mine = "one!\ntwo\nthree\nfour!";
        let theirs = "one\n2\nthree\nfour";
        assert_eq!(carry(base, mine, theirs), "one!\n2\nthree\nfour!");
        // Both have put a line there, and one is about a line that is gone.
        assert_eq!(carry("a\nb", "a\nx\nb", "a\ny\nb"), "a\nx\ny\nb");
        assert_eq!(carry("a\nb\nc", "a\nb地\nc", "a\nc"), "a\n地\nc");
        assert_eq!(carry("a\nb\nc", "a\nc", "a\nb\nc\nd"), "a\nc\nd");
    }

    #[test]
    fn two_changes_of_one_place_are_never_sent_as_one() {
        for (base, mine, theirs) in [
            // Each of these gives the same text in both orders.
            ("Room 一", "Room 二", "Room 二二"),
            ("Room ", "Room 二", "Room 二二"),
            ("Room 1", "Room 2", "Room 22"),
            ("10 kg", "11 kg", "111 kg"),
            ("一", "二", "二二"),
            // The new letter can be on either side of the old one, and theirs is on one of them.
            ("1", "11", "21"),
            ("1", "11", "12"),
            // These don't.
            ("Room 一", "Room 二", "Room 三"),
            ("maps", "ropemaps", "boots, maps"),
            ("one two", "one 2", "one"),
            // One is right beside the other.
            ("abc", "aXc", "abY"),
            // One takes away the line that the other one is about.
            ("a\nb\nc", "a\nb地\nc", "a\nc"),
            // A line at the same place.
            ("a\nb", "a\nx\nb", "a\ny\nb"),
        ] {
            assert_eq!(carry_apart(base, mine, theirs), None, "{mine} and {theirs}");
            assert_eq!(carry_apart(base, theirs, mine), None, "{theirs} and {mine}");
        }
        // Only the two orders agree here, which is why nobody may go by that.
        let (base, mine, theirs) = ("Room 一", "Room 二", "Room 二二");
        assert_eq!(carry(base, mine, theirs), carry(base, theirs, mine));
    }

    #[test]
    fn two_changes_of_different_places_are_one_text() {
        for (base, mine, theirs, both) in [
            (
                "maps",
                "ロープmaps",
                "maps and water",
                "ロープmaps and water",
            ),
            ("one two three", "1 two three", "one two 3", "1 two 3"),
            ("one two three", "two three", "one two", "two"),
            ("a\nb", "a地\nb", "a\nb\nc", "a地\nb\nc"),
            // Nobody else wrote, or both wrote the same.
            ("Room 一", "Room 二", "Room 一", "Room 二"),
            ("Room 一", "Room 一", "Room 二二", "Room 二二"),
            ("Room 一", "Room 二", "Room 二", "Room 二"),
            ("", "maps", "", "maps"),
        ] {
            let found = carry_apart(base, mine, theirs);
            assert_eq!(found.as_deref(), Some(both), "{mine} and {theirs}");
            let found = carry_apart(base, theirs, mine);
            assert_eq!(found.as_deref(), Some(both), "{theirs} and {mine}");
        }
    }

    #[test]
    fn two_changes_become_one_text() {
        let base = "one two three";
        for (mine, theirs, both) in [
            (base, "one 2 three", "one 2 three"),
            ("one two three four", base, "one two three four"),
            // On either side of theirs.
            ("zero one two three", "one two 3", "zero one two 3"),
            ("one two three four", "1 two three", "1 two three four"),
            ("one three", "one two three four", "one three four"),
            // The same, once.
            ("one 2 three", "one 2 three", "one 2 three"),
            // At the same place, and over the same word.
            (
                "one two and three",
                "one two or three",
                "one two and or three",
            ),
            ("one 地 three", "one 2 three", "one 2地 three"),
        ] {
            assert_eq!(carry(base, mine, theirs), both, "{mine} and {theirs}");
        }
    }
}
