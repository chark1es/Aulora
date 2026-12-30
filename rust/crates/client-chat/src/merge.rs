//! A text that someone writes in while somebody else changes it: where the caret goes, and how
//! both changes become one text. Everything counts in bytes, and never splits a letter.

use std::ops::Range;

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

/// Both had the text `base`. Somebody made `theirs` of it, and this person `mine`, such as
/// while they were composing a word. This is the text with both changes. If they are about the
/// same part, theirs stays and what this person wrote stands beside it.
pub fn carry(base: &str, mine: &str, theirs: &str) -> String {
    if mine == base || mine == theirs {
        return theirs.to_owned();
    }
    if theirs == base {
        return mine.to_owned();
    }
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

/// What an earlier start `left` in a field, and what somebody has typed there `now` without knowing
/// of it, because it couldn't be read. `base` is the text that they began from. Nothing of either
/// is lost, and what both have is there once.
pub fn both(base: &str, now: &str, left: &str) -> String {
    if now == base || left.contains(now) {
        return left.to_owned();
    }
    if left == base || now.contains(left) {
        return now.to_owned();
    }
    if !base.is_empty() {
        return carry(base, now, left);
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
            ("one", "one two", "zero one", "zero one two"),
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
