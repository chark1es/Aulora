//! Random edits on generated files: nothing outside the declared change moves,
//! and the reverse edit brings the text back. The seeds are fixed.

mod common;
mod fixtures;

use aulora_documents::{CellContent, Edit, Format, TextChange};
use common::*;
use fixtures::workbook::{Book, formula as cell, number, row, sheet};
use fixtures::{deck, differing, memo, part};
use rand::{Rng, SeedableRng, rngs::StdRng};

const LETTERS: [&str; 10] = ["a", "b", " ", "é", "漢", "😀", "&", "<", ">", "\""];

fn words(random: &mut StdRng, most: usize) -> String {
    let count = random.random_range(0..=most);
    (0..count)
        .map(|_| LETTERS[random.random_range(0..LETTERS.len())])
        .collect()
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// What is left of a part with the content of its text elements taken out.
fn skeleton(xml: &str, open: &str, close: &str) -> String {
    // An edited empty element is opened up, which is the edit itself.
    let xml = xml
        .replace(" xml:space=\"preserve\"", "")
        .replace("<w:t/>", "<w:t></w:t>");
    let mut pieces: Vec<&str> = xml.split(close).collect();
    let mut made = String::new();
    let last = pieces.pop().unwrap();
    for piece in pieces {
        let start = piece.rfind(open).unwrap() + open.len();
        made += &piece[..start];
        made += close;
    }
    made + last
}

/// A range and new text, and the change that undoes it.
fn random_change(random: &mut StdRng, seen: &str) -> (TextChange, TextChange) {
    let chars: Vec<char> = seen.chars().collect();
    let start = random.random_range(0..=chars.len());
    let end = random.random_range(start..=chars.len());
    let new = words(random, 6);
    let old: String = chars[start..end].iter().collect();
    let after: String = chars[..start]
        .iter()
        .copied()
        .chain(new.chars())
        .chain(chars[end..].iter().copied())
        .collect();
    let back = change(&after, start, start + new.chars().count(), &old);
    (change(seen, start, end, &new), back)
}

/// Apply a text change and its reverse, checking all that isn't text.
fn there_and_back(
    format: Format,
    before: &[u8],
    name: &str,
    tags: (&str, &str),
    edit: impl Fn(TextChange) -> Edit,
    read: impl Fn(&[u8]) -> String,
    random: &mut StdRng,
) -> bool {
    let (forward, back) = random_change(random, &read(before));
    let expected = back.seen.clone();
    let Ok(done) = apply(format, before, &[edit(forward.clone())]) else {
        return false;
    };
    assert_eq!(read(&done.bytes), expected, "{forward:?}");
    if done.changed.is_empty() {
        assert_eq!(done.bytes, before);
        return false;
    }
    assert_eq!(differing(before, &done.bytes), [name]);
    let strip = |bytes| skeleton(&part(bytes, name), tags.0, tags.1);
    assert_eq!(strip(before), strip(&done.bytes), "{forward:?}");
    let undone = apply(format, &done.bytes, &[edit(back.clone())]).unwrap();
    assert_eq!(read(&undone.bytes), forward.seen, "{back:?}");
    true
}

#[test]
fn random_word_edits_change_only_text_and_reverse() {
    let mut random = StdRng::seed_from_u64(1);
    let mut done = 0;
    for _ in 0..400 {
        let runs: String = (0..random.random_range(1..6))
            .map(|_| {
                let text = escaped(&words(&mut random, 5));
                match random.random_range(0..6) {
                    0 => "<w:r><w:tab/></w:r>".to_owned(),
                    1 => "<w:r><w:rPr><w:i/></w:rPr><w:t/></w:r>".to_owned(),
                    2 => format!(
                        "<w:hyperlink w:anchor=\"a\">{}</w:hyperlink>",
                        memo::run(&text)
                    ),
                    _ => memo::run(&text),
                }
            })
            .collect();
        let before = memo::with(&memo::paragraph(&runs), "");
        done += usize::from(there_and_back(
            Format::Docx,
            &before,
            "word/document.xml",
            ("<w:t>", "</w:t>"),
            |change| Edit::Word {
                paragraph: 0,
                change,
            },
            |bytes| paragraphs(bytes)[0].text.clone(),
            &mut random,
        ));
    }
    assert!(done > 150, "only {done} edits were made");
}

#[test]
fn random_slide_edits_change_only_text_and_reverse() {
    let mut random = StdRng::seed_from_u64(2);
    let mut done = 0;
    for _ in 0..200 {
        let runs: String = (0..random.random_range(1..5))
            .map(|_| match random.random_range(0..5) {
                0 => "<a:br/>".to_owned(),
                _ => deck::run(&escaped(&words(&mut random, 5))),
            })
            .collect();
        let first = deck::slide(&deck::shape(
            2,
            "Title",
            "title",
            &format!("<a:p>{runs}</a:p>"),
        ));
        let before = deck::with(&first, "");
        let read = |bytes: &[u8]| {
            let found = open(Format::Pptx, bytes).outline().unwrap();
            let aulora_documents::Outline::Slides(slides) = found else {
                panic!("not slides");
            };
            slides[0].shapes[0].paragraphs[0].text.clone()
        };
        done += usize::from(there_and_back(
            Format::Pptx,
            &before,
            "ppt/slides/slide1.xml",
            ("<a:t>", "</a:t>"),
            |change| Edit::Slide {
                slide: 0,
                shape: 0,
                paragraph: 0,
                change,
            },
            read,
            &mut random,
        ));
    }
    assert!(done > 80, "only {done} edits were made");
}

const SIZE: usize = 12;

/// A column of cells: numbers, and formulas reading other cells of it.
struct Column {
    /// What each formula reads, or None for a number.
    reads: Vec<Option<Vec<usize>>>,
}

impl Column {
    fn random(random: &mut StdRng) -> Self {
        let reads = (0..SIZE)
            .map(|_| {
                random.random_bool(0.5).then(|| {
                    (0..random.random_range(1..3))
                        .map(|_| random.random_range(0..SIZE))
                        .collect()
                })
            })
            .collect();
        Self { reads }
    }

    fn workbook(&self) -> Vec<u8> {
        let rows: String = self
            .reads
            .iter()
            .enumerate()
            .map(|(i, reads)| {
                let at = format!("A{}", i + 1);
                let made = match reads {
                    None => number(&at, i as f64),
                    Some(reads) => {
                        // Written as ranges of one, so both forms are read.
                        let terms: Vec<String> = reads
                            .iter()
                            .map(|r| format!("SUM(A{0}:A{0})", r + 1))
                            .collect();
                        cell(&at, &terms.join("+"), 1.0)
                    }
                };
                row(i as u32 + 1, &[made])
            })
            .collect();
        Book::new(vec![(
            "Data",
            sheet("<dimension ref=\"A1:A12\"/>", &rows, ""),
        )])
        .build()
    }

    /// The formulas that depend on `changed`, by walking the reads.
    fn dependents(&self, changed: usize) -> Vec<String> {
        let mut stale = [false; SIZE];
        stale[changed] = true;
        for _ in 0..SIZE {
            for (i, reads) in self.reads.iter().enumerate() {
                if reads.iter().flatten().any(|&r| stale[r]) {
                    stale[i] = true;
                }
            }
        }
        (0..SIZE)
            .filter(|&i| stale[i] && i != changed && self.reads[i].is_some())
            .map(|i| format!("Data!A{}", i + 1))
            .collect()
    }
}

#[test]
fn random_cell_edits_drop_exactly_the_dependents_and_reverse() {
    let mut random = StdRng::seed_from_u64(3);
    for _ in 0..300 {
        let column = Column::random(&mut random);
        let before = column.workbook();
        let at = random.random_range(0..SIZE);
        let name = format!("A{}", at + 1);
        let old = content(&before, "Data", &name);
        let edit = set(&before, "Data", &name, CellContent::Number(1000.0));
        let done = apply(Format::Xlsx, &before, &[edit]).unwrap();
        assert_eq!(uncached(&done.bytes), column.dependents(at));
        let (was, is) = (&sheets(&before)[0].cells, &sheets(&done.bytes)[0].cells);
        for (was, is) in was.iter().zip(is) {
            if was.address != name {
                assert_eq!((&was.content, was.style), (&is.content, is.style));
            }
        }
        // Only the cell and the dropped results differ.
        let strip = |xml: &str| {
            let cells = xml
                .split("<c ")
                .filter(|c| !c.starts_with(&format!("r=\"{name}\"")));
            let cells: Vec<String> = cells.map(|c| c.replace("<v>1</v>", "")).collect();
            cells.concat()
        };
        let sheet = "xl/worksheets/sheet1.xml";
        assert_eq!(
            strip(&part(&before, sheet)),
            strip(&part(&done.bytes, sheet))
        );
        let back = set(&done.bytes, "Data", &name, old.clone());
        let undone = apply(Format::Xlsx, &done.bytes, &[back]).unwrap();
        assert_eq!(content(&undone.bytes, "Data", &name), old);
    }
}
