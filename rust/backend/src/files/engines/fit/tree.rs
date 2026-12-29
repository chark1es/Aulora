//! A document as its paragraphs and tables stand in each other, and where each of them is in a
//! later version. Word's and Google's come here in the same words.
use super::{certain, says, stand};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

/// What stands in a document or in a cell. Paragraphs and tables each have their number, which
/// counts through the whole document.
pub(in crate::files) enum Part {
    Paragraph(usize, String),
    /// Rows, their cells, and what is in those.
    Table(usize, Vec<Vec<Vec<Part>>>),
    Other,
}

/// Where paragraphs and tables are in the later version, by their numbers. What isn't here isn't
/// found for certain.
#[derive(Debug, Default)]
pub(in crate::files) struct Followed {
    pub paragraphs: HashMap<usize, usize>,
    /// Only those that hold the same as before.
    pub tables: HashMap<usize, usize>,
}

/// What a part holds, to compare it. A table is no paragraph that reads the same.
fn written(part: &Part) -> String {
    match part {
        Part::Paragraph(_, text) => text.clone(),
        Part::Table(_, rows) => {
            let mut all = String::from('\u{1c}');
            for row in rows {
                all.push('\u{1e}');
                for cell in row {
                    all.push('\u{1f}');
                    all.push_str(&joined(cell));
                }
            }
            all + "\u{1c}"
        }
        Part::Other => '\u{1a}'.to_string(),
    }
}

fn joined(body: &[Part]) -> String {
    let each = body.iter().map(|part| written(part) + "\u{1d}");
    each.collect()
}

/// These marks are no text.
fn told(text: &str) -> bool {
    text.split(|c: char| matches!(c, '\u{1a}'..='\u{1f}'))
        .any(says)
}

/// Whether a table that was changed still has the same rows and columns.
fn same_shape(own: &[Vec<Vec<Part>>], theirs: &[Vec<Vec<Part>>]) -> bool {
    let read = |rows: &[Vec<Vec<Part>>]| -> Vec<Vec<String>> {
        let cells = |row: &Vec<Vec<Part>>| row.iter().map(|cell| joined(cell)).collect();
        rows.iter().map(cells).collect()
    };
    let (own, theirs) = (read(own), read(theirs));
    let widths = |rows: &[Vec<String>]| rows.iter().map(Vec::len).collect::<Vec<_>>();
    if widths(&own) != widths(&theirs) {
        return false;
    }
    let columns = |rows: &[Vec<String>]| -> Vec<Vec<String>> {
        let widest = rows.iter().map(Vec::len).max().unwrap_or(0);
        let column = |at: usize| {
            let cells = rows.iter().map(|row| row.get(at).cloned());
            cells.map(Option::unwrap_or_default).collect()
        };
        (0..widest).map(column).collect()
    };
    let known = |line: &Vec<String>| line.iter().any(|cell| told(cell));
    if !stand(&own, &theirs, known) || !stand(&columns(&own), &columns(&theirs), known) {
        return false;
    }
    // If it held anything, some of that is still there.
    let held = own.iter().flatten().zip(theirs.iter().flatten());
    let mut held = held.filter(|(own, _)| told(own)).peekable();
    held.peek().is_none() || held.any(|(own, theirs)| own == theirs)
}

/// The stretches between items that were found, and at both ends.
fn gaps(map: &[Option<usize>], new: usize) -> Vec<(Range<usize>, Range<usize>)> {
    let (mut found, mut from) = (Vec::new(), (0, 0));
    let known = map
        .iter()
        .enumerate()
        .filter_map(|(at, to)| Some((at, (*to)?)));
    for (at, to) in known.chain([(map.len(), new)]) {
        found.push((from.0..at, from.1..to));
        from = (at + 1, to + 1);
    }
    found
}

fn cells(own: &[Vec<Vec<Part>>], theirs: &[Vec<Vec<Part>>], found: &mut Followed) {
    let both = own.iter().flatten().zip(theirs.iter().flatten());
    for (own, theirs) in both {
        body(own, theirs, found);
    }
}

fn body(own: &[Part], theirs: &[Part], found: &mut Followed) {
    let read = |body: &[Part]| -> Vec<String> { body.iter().map(written).collect() };
    let map = certain(&read(own), &read(theirs), |text| told(text));
    for (own, there) in own.iter().zip(&map) {
        match (own, there.map(|at| &theirs[at])) {
            (Part::Paragraph(own, _), Some(Part::Paragraph(there, _))) => {
                found.paragraphs.insert(*own, *there);
            }
            (Part::Table(own, rows), Some(Part::Table(there, others))) => {
                found.tables.insert(*own, *there);
                cells(rows, others, found);
            }
            _ => {}
        }
    }
    // Somebody wrote in a table: its cells are known by their row and column, if it is
    // certainly the same table with the same rows and columns.
    for (a, b) in gaps(&map, theirs.len()) {
        let tables = |body: &[Part]| -> Vec<usize> {
            let each = body.iter().enumerate();
            let tables = each.filter(|(_, part)| matches!(part, Part::Table(..)));
            tables.map(|(at, _)| at).collect()
        };
        let (a, b) = (&own[a], &theirs[b]);
        let (old, new) = (tables(a), tables(b));
        if old.len() != new.len() {
            continue;
        }
        for (old, new) in old.into_iter().zip(new) {
            if let (Part::Table(_, own), Part::Table(_, theirs)) = (&a[old], &b[new])
                && same_shape(own, theirs)
            {
                cells(own, theirs, found);
            }
        }
    }
}

/// Texts of paragraphs in cells with their numbers, and those of all others.
fn texts<'a>(body: &'a [Part], inside: bool, found: &mut Vec<(&'a str, usize, bool)>) {
    for part in body {
        match part {
            Part::Paragraph(at, text) => found.push((text.as_str(), *at, inside)),
            Part::Table(_, rows) => {
                for cell in rows.iter().flatten() {
                    texts(cell, true, found);
                }
            }
            Part::Other => {}
        }
    }
}

/// Where everything that can be found for certain is in the later version.
pub(in crate::files) fn follow(own: &[Part], theirs: &[Part]) -> Followed {
    let mut found = Followed::default();
    body(own, theirs, &mut found);
    // In a table that got other rows or columns, a cell is still known by a text that the
    // document has only once.
    let once = |body: &[Part]| -> HashMap<String, Option<(usize, bool)>> {
        let mut all = Vec::new();
        texts(body, false, &mut all);
        let mut once = HashMap::new();
        for (text, at, inside) in all.into_iter().filter(|(text, ..)| says(text)) {
            let known = once.entry(text.to_owned());
            known
                .and_modify(|held| *held = None)
                .or_insert(Some((at, inside)));
        }
        once
    };
    let (own, theirs) = (once(own), once(theirs));
    let taken: HashSet<usize> = found.paragraphs.values().copied().collect();
    for (text, own) in own {
        let there = theirs.get(&text).copied().flatten();
        if let (Some((own, true)), Some((there, true))) = (own, there)
            && !taken.contains(&there)
        {
            found.paragraphs.entry(own).or_insert(there);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paragraphs, and a table where a line has `|`: `a|b/c|d` has two rows.
    fn document(lines: &[&str]) -> Vec<Part> {
        let (mut paragraphs, mut tables) = (0, 0);
        let mut paragraph = |text: &str| {
            paragraphs += 1;
            Part::Paragraph(paragraphs - 1, text.to_owned())
        };
        let mut parts = Vec::new();
        for line in lines {
            if !line.contains('|') {
                parts.push(paragraph(line));
                continue;
            }
            let mut rows = Vec::new();
            for row in line.split('/') {
                rows.push(row.split('|').map(|cell| vec![paragraph(cell)]).collect());
            }
            parts.push(Part::Table(tables, rows));
            tables += 1;
        }
        parts
    }

    /// Where a paragraph of the first is in the second.
    fn found(own: &[&str], theirs: &[&str], at: usize) -> Option<usize> {
        let found = follow(&document(own), &document(theirs));
        found.paragraphs.get(&at).copied()
    }

    #[test]
    fn a_paragraph_like_others_is_found_only_if_it_is_certainly_that_one() {
        // One more or one less of the same: nobody knows which.
        assert_eq!(
            found(&["a", "x", "x", "b"], &["a", "x", "x", "x", "b"], 2),
            None
        );
        assert_eq!(found(&["a", "x", "x", "b"], &["a", "x", "b"], 1), None);
        assert_eq!(found(&["a", "", "b"], &["a", "", "", "b"], 1), None);
        // Something else came.
        assert_eq!(
            found(&["a", "", "b"], &["new", "a", "", "c", "b"], 1),
            Some(2)
        );
        assert_eq!(
            found(&["a", "x", "x", "b"], &["a", "x", "y", "b"], 1),
            Some(1)
        );
        // Another text with an empty line at the same place.
        assert_eq!(found(&["a", "", "b"], &["c", "", "d"], 1), None);
        // An empty document has nothing to be known by, and nothing to be mistaken.
        assert_eq!(found(&["", ""], &["x", ""], 1), Some(1));
    }

    #[test]
    fn an_empty_cell_is_found_by_its_row_and_column() {
        let own = &["t", "Alice|/Bob|"][..];
        // Somebody wrote in another cell.
        assert_eq!(found(own, &["t", "Alice|/Bob|5"], 2), Some(2));
        assert_eq!(found(own, &["new", "t", "Alice|/Bob|5"], 2), Some(3));
        // A new column between the names and the empty cells.
        let wider = &["t", "Alice||/Bob||"][..];
        assert_eq!(found(own, wider, 2), None);
        assert_eq!(found(own, wider, 3), Some(4), "Bob is there once");
        // The rows changed places, or it is another table.
        assert_eq!(found(own, &["t", "Bob|/Alice|"], 2), None);
        assert_eq!(found(own, &["t", "Carol|/Dave|"], 2), None);
        assert_eq!(found(own, &["t", "Alice|/Bob|", "Alice|/Bob|"], 2), None);
    }
}
