//! Joins two changes to one text. An input method holds its text back until it
//! is done, and by then another window can have changed the rest.
use std::ops::Range;

/// The one part of `old` that `new` replaces, and with what.
pub(crate) fn change<'a>(old: &str, new: &'a str) -> (Range<usize>, &'a str) {
    let same = |(a, b): &(char, char)| a == b;
    let length = |(it, _): (char, char)| it.len_utf8();
    let start: usize = old
        .chars()
        .zip(new.chars())
        .take_while(same)
        .map(length)
        .sum();
    let tail = old[start..].chars().rev().zip(new[start..].chars().rev());
    let end: usize = tail.take_while(same).map(length).sum();
    (start..old.len() - end, &new[start..new.len() - end])
}

/// `theirs` with what `mine` changed in `base`, and the place after that. Where
/// both changed the same part, both replacements stay.
pub(crate) fn merge(base: &str, mine: &str, theirs: &str) -> (String, usize) {
    let (at, text) = change(base, mine);
    let (their, other) = change(base, theirs);
    let (before, after) = if their.end <= at.start {
        let between = &base[their.end..at.start];
        (
            [&base[..their.start], other, between].concat(),
            base[at.end..].to_owned(),
        )
    } else if at.end <= their.start {
        let between = &base[at.end..their.start];
        (
            base[..at.start].to_owned(),
            [between, other, &base[their.end..]].concat(),
        )
    } else {
        let (start, end) = (at.start.min(their.start), at.end.max(their.end));
        ([&base[..start], other].concat(), base[end..].to_owned())
    };
    let place = before.len() + text.len();
    (before + text + &after, place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_changes_stay_wherever_they_are() {
        for (base, mine, theirs, merged) in [
            // After, before and at the same place.
            ("map", "map地図", "the map", "the map地図|"),
            ("map", "地図map", "map here", "地図|map here"),
            ("", "地図", "map", "map地図|"),
            // The other window sent or cleared the text.
            ("map", "map地図", "", "地図|"),
            // One replaced a part, the other something else.
            ("one two three", "一 two three", "one two 3", "一| two 3"),
            (
                "one two three",
                "one 二 three",
                "1 two three",
                "1 二| three",
            ),
            // Both replaced the same word.
            ("one two", "one 二", "one 2", "one 2二|"),
            // Removing counts as well.
            ("one two", "one", "one two three", "one| three"),
            ("été", "étés", "Été", "Étés|"),
            // Only one of them changed anything.
            ("map", "map", "maps", "maps|"),
            ("map", "maps", "map", "maps|"),
        ] {
            let (mut text, place) = merge(base, mine, theirs);
            text.insert(place, '|');
            assert_eq!(text, merged, "{base:?} {mine:?} {theirs:?}");
        }
    }
}
