//! Finding words in what is on screen: a text, the lines of a document and the cells of tables.
//! Large and small letters are the same, and so is what a program writes in another way than a
//! keyboard does, such as curly quotes.

use std::ops::Range;

use crate::look::{Line, Table};

/// So many places are counted. Nobody goes through more.
pub const MOST: usize = 10_000;

/// What somebody looks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phrase(Vec<char>);

/// A letter as somebody would type it to look for it: small, with straight quotes, and a joined
/// `ﬁ` as two. Nothing for a hyphen that shows only at the end of a line.
pub fn folded(letter: char) -> impl Iterator<Item = char> {
    let (typed, own) = match letter {
        '\u{2018}'..='\u{201b}' | '\u{2bc}' => ("'", None),
        '\u{201c}'..='\u{201f}' => ("\"", None),
        // Hyphens that aren't the one of the keyboard, and spaces at which no line ends.
        '\u{2010}' | '\u{2011}' => ("-", None),
        '\u{a0}' | '\u{2007}' | '\u{2009}' | '\u{202f}' => (" ", None),
        '\u{ad}' => ("", None),
        '\u{fb00}' => ("ff", None),
        '\u{fb01}' => ("fi", None),
        '\u{fb02}' => ("fl", None),
        '\u{fb03}' => ("ffi", None),
        '\u{fb04}' => ("ffl", None),
        '\u{fb05}' | '\u{fb06}' => ("st", None),
        letter => ("", Some(letter)),
    };
    typed
        .chars()
        .chain(own.into_iter().flat_map(char::to_lowercase))
}

/// A small letter, and the bytes of the one that it was. One letter can become two.
type Folded = (char, usize, usize);

impl Phrase {
    /// Nothing if there are no words.
    pub fn new(words: &str) -> Option<Self> {
        let all: Vec<char> = words.trim().chars().flat_map(folded).collect();
        (!all.is_empty()).then_some(Self(all))
    }

    /// Adds where it is in a line that begins at `start`. `room` is only used again.
    fn in_line(
        &self,
        line: &str,
        start: usize,
        room: &mut Vec<Folded>,
        found: &mut Vec<Range<usize>>,
    ) {
        room.clear();
        for (at, letter) in line.char_indices() {
            let (from, to) = (start + at, start + at + letter.len_utf8());
            room.extend(folded(letter).map(|small| (small, from, to)));
        }
        let mut at = 0;
        while found.len() < MOST && at + self.0.len() <= room.len() {
            let here = &room[at..at + self.0.len()];
            if here.iter().map(|(small, ..)| small).eq(&self.0) {
                found.push(here[0].1..here[here.len() - 1].2);
                at += self.0.len();
            } else {
                at += 1;
            }
        }
    }

    /// Where it is in a text, in bytes, from the beginning to the end. Never two in one place,
    /// and never over the end of a line.
    pub fn in_text(&self, text: &str) -> Vec<Range<usize>> {
        let (mut room, mut found, mut start) = (vec![], vec![], 0);
        for line in text.split_inclusive('\n') {
            self.in_line(line, start, &mut room, &mut found);
            start += line.len();
        }
        found
    }

    /// The numbers of the lines that have it, for a text that is drawn line by line.
    pub fn in_rows<'a>(&self, rows: impl Iterator<Item = &'a str>) -> Vec<usize> {
        let (mut room, mut found) = (vec![], vec![]);
        let has = |(_, row): &(usize, &str)| {
            found.clear();
            self.in_line(row, 0, &mut room, &mut found);
            !found.is_empty()
        };
        let all = rows.enumerate().filter(has).take(MOST);
        all.map(|(at, _)| at).collect()
    }

    pub fn in_lines(&self, lines: &[Line]) -> Vec<usize> {
        self.in_rows(lines.iter().map(|line| line.text.as_str()))
    }

    /// The table, the row and the column of each cell that shows it.
    pub fn in_tables(&self, tables: &[Table]) -> Vec<(usize, usize, usize)> {
        let (mut room, mut hits, mut found) = (vec![], vec![], vec![]);
        for (table, own) in tables.iter().enumerate() {
            let before = hits.len();
            for ((row, column), text) in own.shown() {
                found.clear();
                self.in_line(text, 0, &mut room, &mut found);
                if !found.is_empty() {
                    hits.push((table, row, column));
                }
            }
            hits[before..].sort_unstable();
            if hits.len() >= MOST {
                hits.truncate(MOST);
                return hits;
            }
        }
        hits
    }
}

/// The next place, or the one before. After the last one it begins again.
pub fn step(at: Option<usize>, count: usize, on: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match at.filter(|at| *at <= last) {
        Some(at) if on => (at + 1) % count,
        Some(at) => at.checked_sub(1).unwrap_or(last),
        None if on => 0,
        None => last,
    })
}

/// How far somebody is, such as `3 of 12.`
pub fn said(at: Option<usize>, count: usize) -> String {
    let all = if count < MOST {
        count.to_string()
    } else {
        format!("{MOST} or more")
    };
    match (at, count) {
        (_, 0) => "Nothing found.".into(),
        (Some(at), _) => format!("{} of {all}.", at + 1),
        (None, 1) => "1 place.".into(),
        (None, _) => format!("{all} places."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::{TableCell, tables};
    use crate::region::Region;
    use aulora_api::documents::{Content, Grid};

    fn phrase(words: &str) -> Phrase {
        Phrase::new(words).unwrap()
    }

    #[test]
    fn letters_are_found_whatever_their_size_is() {
        let text = "Der See.\nÜBER dem see, über Seen\n";
        let all = |words: &str| {
            let found = phrase(words).in_text(text).into_iter();
            found.map(|part| &text[part]).collect::<Vec<_>>()
        };
        assert_eq!(all(" see "), ["See", "see", "See"]);
        assert_eq!(all("über"), ["ÜBER", "über"]);
        assert!(all("see. über").is_empty(), "not over the end of a line");
        assert!(Phrase::new(" \n").is_none());
        // Never two in one place.
        assert_eq!(phrase("aa").in_text("aaaaa"), [0..2, 2..4]);
        // This letter becomes two small ones, and is still one in the text.
        let dotted = "x\u{130}y";
        let found = phrase("\u{130}y").in_text(dotted);
        assert_eq!((found.len(), found[0].clone()), (1, 1..4));
    }

    #[test]
    fn what_a_program_writes_is_found_as_somebody_types_it() {
        let text = "They don\u{2019}t \u{201c}\u{fb01}nd\u{201d} 10\u{a0}000 ti\u{ad}les";
        for (words, there) in [
            ("don't", "don\u{2019}t"),
            ("\"find\"", "\u{201c}\u{fb01}nd\u{201d}"),
            ("don\u{2019}t", "don\u{2019}t"),
            ("10 000", "10\u{a0}000"),
            ("tiles", "ti\u{ad}les"),
        ] {
            let found = phrase(words).in_text(text);
            assert_eq!(found.len(), 1, "{words}");
            assert_eq!(&text[found[0].clone()], there);
        }
        assert!(Phrase::new("\u{ad}").is_none());
    }

    #[test]
    fn a_long_text_is_counted_only_so_far() {
        let text = "a\n".repeat(MOST + 5);
        assert_eq!(phrase("a").in_text(&text).len(), MOST);
        assert_eq!(phrase("a").in_rows(text.lines()).len(), MOST);
        assert_eq!(said(Some(0), MOST), "1 of 10000 or more.");
    }

    #[test]
    fn cells_are_found_by_what_they_show() {
        let cell = |shown: &str| TableCell {
            shown: shown.into(),
            ..TableCell::default()
        };
        let mut first = Table::new(String::new(), Region::default());
        first.put(0, 0, cell("Tiles"));
        first.put(0, 1, cell("12"));
        let mut second = Table::new(String::new(), Region::default());
        second.put(4, 1, cell("tiles"));
        second.put(1, 0, cell(""));
        second.put(1, 1, cell("old tiles"));
        // From the first row to the last.
        let found = phrase("tiles").in_tables(&[first, second]);
        assert_eq!(found, [(0, 0, 0), (1, 1, 1), (1, 4, 1)]);
        // A CSV file, whose rows differ in length.
        let row = |cells: &[&str]| cells.iter().map(|cell| (*cell).to_owned()).collect();
        let grid = Content::Grid(Grid {
            rows: vec![row(&["a", "Tiles"]), row(&[]), row(&["", "b", "tiles"])],
        });
        let mut own = tables(&grid, Region::default());
        assert_eq!(phrase("tiles").in_tables(&own), [(0, 0, 1), (0, 2, 2)]);
        // Somebody has typed over two of them.
        own[0].put(2, 2, cell("b"));
        own[0].put(2, 1, cell("tiles"));
        assert_eq!(phrase("tiles").in_tables(&own), [(0, 0, 1), (0, 2, 1)]);
    }

    #[test]
    fn it_goes_round_in_both_directions() {
        assert_eq!(step(None, 0, true), None);
        assert_eq!(
            (step(None, 3, true), step(None, 3, false)),
            (Some(0), Some(2))
        );
        assert_eq!(
            (step(Some(2), 3, true), step(Some(0), 3, false)),
            (Some(0), Some(2))
        );
        // There were more before the text changed.
        assert_eq!(step(Some(7), 3, true), Some(0));
        assert_eq!(said(None, 0), "Nothing found.");
        assert_eq!(
            (said(None, 1), said(Some(2), 12)),
            ("1 place.".into(), "3 of 12.".into())
        );
    }
}
