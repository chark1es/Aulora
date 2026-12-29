//! Whether the rows or columns of a sheet are where they were. A file has no names for them, so
//! what they hold has to show it.
use std::{
    collections::{BTreeMap, HashMap},
    hash::Hash,
};

/// Whether every line that holds something is certainly where it was, by its number. **Better too
/// often no**: whatever could also be a line that moved counts as one that did.
///
/// - A line that isn't as it was has been changed where it is, unless something there looks like
///   it now, or looked like it before.
/// - If other lines hold something than before, one can have come in between. Then no two may be
///   alike, and the last one has to be where it was.
///
/// A line that was taken out while another was put in between the same two can't be seen.
pub(in crate::files) fn in_place<L: Eq + Hash>(
    old: &BTreeMap<u32, L>,
    new: &BTreeMap<u32, L>,
) -> bool {
    if old.is_empty() || old == new {
        return true;
    }
    fn counted<L: Eq + Hash>(lines: &BTreeMap<u32, L>) -> HashMap<&L, usize> {
        let mut found = HashMap::new();
        for line in lines.values() {
            *found.entry(line).or_default() += 1;
        }
        found
    }
    let (before, now) = (counted(old), counted(new));
    let mut gone = old.iter().filter(|(at, line)| new.get(at) != Some(line));
    if gone.any(|(_, line)| before.get(line) != Some(&1) || now.contains_key(line)) {
        return false;
    }
    let mut come = new.iter().filter(|(at, line)| old.get(at) != Some(line));
    if come.any(|(_, line)| before.contains_key(line)) {
        return false;
    }
    if old.keys().eq(new.keys()) {
        return true;
    }
    let mut counts = before.values().chain(now.values());
    let last = old.last_key_value();
    counts.all(|count| *count == 1) && last.is_none_or(|(at, line)| new.get(at) == Some(line))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One letter for each line. A blank holds nothing.
    fn stands(old: &str, new: &str) -> bool {
        let lines = |text: &str| -> BTreeMap<u32, char> {
            let each = (1..).zip(text.chars());
            each.filter(|(_, letter)| *letter != ' ').collect()
        };
        in_place(&lines(old), &lines(new))
    }

    #[test]
    fn a_line_stands_only_if_it_could_not_have_moved() {
        // Others were changed, or came behind the last one, or where nothing was.
        for (old, new) in [
            ("abc", "abc"),
            ("abc", "axc"),
            ("xxa", "xxb"),
            ("abc", "abcd"),
            ("a c", "abc"),
            ("", "ab"),
        ] {
            assert!(stands(old, new), "{old:?} {new:?}");
        }
        for (old, new) in [
            // One came in front, or went.
            ("abc", "xabc"),
            ("abc", " abc"),
            ("abc", "ac"),
            ("abc", "bc"),
            // The first went and another came at the end, or the last was changed.
            ("xx", "xy"),
            ("abb", "aby"),
            // There is one more like it: which one is new?
            ("axx", "axxx"),
            ("a", "aa"),
            // Lines are alike, and something came. Nobody knows where.
            ("xxa", "xxab"),
            // The last one was changed, or moved down and was changed.
            ("ab", "axc"),
            ("a", " b"),
        ] {
            assert!(!stands(old, new), "{old:?} {new:?}");
        }
    }

    /// Some changes at random by somebody else, and each line that is said to stand has to be the
    /// very line that it was.
    #[test]
    fn whatever_somebody_does_no_line_is_taken_for_another() {
        let mut number = 0x0dd_ba11_u64;
        let mut dice = move |most: usize| {
            number ^= number << 13;
            number ^= number >> 7;
            number ^= number << 17;
            (number % most as u64) as usize
        };
        let (mut stood, mut moved) = (0, 0);
        for round in 0..20_000 {
            let letters = [' ', 'x', 'x', 'y', 'a', 'b', 'c', 'd'];
            // Each line with its name, which nobody but this test knows.
            let count = 1 + dice(5);
            let old: Vec<(usize, char)> = (0..count).map(|at| (at, letters[dice(8)])).collect();
            let mut new = old.clone();
            // Lines come, or lines go. Both at once can't be seen.
            let comes = dice(2) == 0;
            for nth in 0..=dice(2) {
                let last = new.iter().rposition(|(_, letter)| *letter != ' ');
                let last = last.map_or(0, |last| last + 1);
                let letter = letters[dice(8)];
                match dice(3) {
                    // Behind the last one nothing moves that anybody could see.
                    0 if comes && last > 0 => new.insert(dice(last), (100 + nth, ' ')),
                    0 if !comes && last > 0 => drop(new.remove(dice(last))),
                    _ => {
                        let at = dice(count + 2);
                        while new.len() <= at {
                            new.push((200 + new.len(), ' '));
                        }
                        // Where lines go, nothing new may take the place of one.
                        if comes || (new[at].0 == at && new[at].1 != ' ') {
                            new[at].1 = letter;
                        }
                    }
                }
            }
            let lines = |list: &[(usize, char)]| -> BTreeMap<u32, char> {
                let each = (1..).zip(list).filter(|(_, (_, letter))| *letter != ' ');
                each.map(|(at, (_, letter))| (at, *letter)).collect()
            };
            if !in_place(&lines(&old), &lines(&new)) {
                moved += 1;
                continue;
            }
            stood += 1;
            // Only what holds something can be seen to move.
            for (at, (name, _)) in old.iter().enumerate().filter(|(_, own)| own.1 != ' ') {
                let now = new.iter().position(|(own, _)| own == name);
                assert_eq!(now, Some(at), "{round}: {old:?} {new:?}");
            }
        }
        assert!(stood > 1000 && moved > 1000, "{stood} {moved}");
    }
}
