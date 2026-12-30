//! Whether a Google document still reads as it did, but for what this person wrote into it.
//!
//! What waits behind a save was made for the document as it stood on screen. Google doesn't always
//! prove that nobody else was there meanwhile, so it is read again and compared. **If anything else
//! is another, it isn't the same:** a person looks at it then, and nothing is guessed here.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use aulora_api::documents::{
    Block, CellContent, CellFormat, Content, Edits, Horizontal, Link, Locked, Run, SheetEdit,
    SlideEdit, TextFormat, WordEdit, Workbook,
};

use crate::{
    grid::Area,
    look::{Spot, place},
    meanwhile::after,
    typed::means_same,
};

/// Whether `new` is `old` with these steps in it, which are saved. Of a workbook only the cells of
/// `sheet` count, since each of its sheets comes by itself. False also if nobody can say it, such as
/// after a new row.
pub fn is_only_mine(old: &Content, new: &Content, sheet: &str, mine: &[Edits]) -> bool {
    match (old, new) {
        (Content::Workbook(old), Content::Workbook(new)) => is_same_sheet(old, new, sheet, mine),
        (Content::Word(_), Content::Word(_)) | (Content::Deck(_), Content::Deck(_)) => {
            is_same_text(old.clone(), new.clone(), mine).unwrap_or(false)
        }
        _ => false,
    }
}

// Sheets.

struct Held<'a> {
    content: &'a CellContent,
    format: Option<&'a CellFormat>,
    is_parted: bool,
}

fn cells<'a>(book: &'a Workbook, name: &str) -> HashMap<(usize, usize), Held<'a>> {
    let at = book.sheets.iter().position(|sheet| sheet.name == name);
    let own = book.cells.iter().filter(|cells| Some(cells.sheet) == at);
    let mut all = HashMap::new();
    for part in own {
        let parted: HashSet<&str> = part.parted.iter().map(String::as_str).collect();
        for cell in &part.cells {
            let Some(at) = place(&cell.at) else { continue };
            let format = book.formats.get(cell.format as usize);
            let held = Held {
                content: &cell.holds,
                format: format.filter(|format| **format != CellFormat::default()),
                is_parted: parted.contains(cell.at.as_str()),
            };
            all.insert(at, held);
        }
    }
    all
}

/// The looks that this person gave a cell, as one. The later ones count more.
fn given(looks: &[(Area, &CellFormat)], at: (usize, usize)) -> Option<CellFormat> {
    let own = looks.iter().rev().filter(|(area, _)| area.has(at));
    own.map(|(_, look)| (*look).clone())
        .reduce(|all, before| CellFormat {
            number: all.number.or(before.number),
            bold: all.bold.or(before.bold),
            italic: all.italic.or(before.italic),
            underline: all.underline.or(before.underline),
            strike: all.strike.or(before.strike),
            size: all.size.or(before.size),
            color: all.color.or(before.color),
            font: all.font.or(before.font),
            fill: all.fill.or(before.fill),
            align: all.align.or(before.align),
            wrap: all.wrap.or(before.wrap),
        })
}

/// What a look says besides what was given.
fn besides(given: &CellFormat, look: &CellFormat) -> CellFormat {
    fn of<T: Clone>(given: &Option<T>, own: &Option<T>) -> Option<T> {
        own.clone().filter(|_| given.is_none())
    }
    CellFormat {
        number: of(&given.number, &look.number),
        bold: of(&given.bold, &look.bold),
        italic: of(&given.italic, &look.italic),
        underline: of(&given.underline, &look.underline),
        strike: of(&given.strike, &look.strike),
        size: of(&given.size, &look.size),
        color: of(&given.color, &look.color),
        font: of(&given.font, &look.font),
        fill: of(&given.fill, &look.fill),
        align: of(&given.align, &look.align),
        wrap: of(&given.wrap, &look.wrap),
    }
}

/// Whether a cell with this content looks as it was given, in everything that was named. Google leaves
/// out what is usual, and can write a format in other letters.
fn shows(given: &CellFormat, look: &CellFormat, content: &CellContent) -> bool {
    let mark = |given: Option<bool>, look: Option<bool>| {
        given.is_none_or(|given| given == look.unwrap_or_default())
    };
    let text = |given: &Option<String>, look: &Option<String>| {
        let look = look.as_deref().unwrap_or_default();
        given
            .as_ref()
            .is_none_or(|own| own.eq_ignore_ascii_case(look))
    };
    let side = |side: Option<Horizontal>| side.filter(|side| *side != Horizontal::General);
    let (number, now) = (given.number.as_deref(), look.number.as_deref());
    (number.is_none() || means_same(content, number, now))
        && mark(given.bold, look.bold)
        && mark(given.italic, look.italic)
        && mark(given.underline, look.underline)
        && mark(given.strike, look.strike)
        && mark(given.wrap, look.wrap)
        && (given.size.is_none() || given.size == look.size)
        && text(&given.color, &look.color)
        && text(&given.font, &look.font)
        && text(&given.fill, &look.fill)
        && (given.align.is_none() || side(given.align) == side(look.align))
}

fn is_same_sheet(old: &Workbook, new: &Workbook, name: &str, mine: &[Edits]) -> bool {
    let (mut set, mut looks, mut wide) = (HashMap::new(), vec![], false);
    let steps = mine.iter().filter_map(|edits| match edits {
        Edits::Workbook(steps) => Some(steps),
        _ => None,
    });
    for step in steps.flatten() {
        match step {
            SheetEdit::Set {
                sheet,
                cell,
                content,
                ..
            } if sheet == name => set.extend(place(cell).map(|at| (at, content))),
            SheetEdit::FormatCells {
                sheet,
                range,
                format,
            } if sheet == name => {
                let area = Area::named(range).or_else(|| place(range).map(Area::cell));
                looks.extend(area.map(|area| (area, format)));
            }
            SheetEdit::SetColumnWidth { sheet, .. } if sheet == name => wide = true,
            SheetEdit::Set { .. }
            | SheetEdit::FormatCells { .. }
            | SheetEdit::SetColumnWidth { .. }
            | SheetEdit::SetRowHeight { .. } => {}
            // Places are others after it.
            _ => return false,
        }
    }
    let own = |book: &Workbook| book.sheets.iter().find(|sheet| sheet.name == name).cloned();
    let is_same = match (own(old), own(new)) {
        // How high a row is follows what somebody types into it, so that says nothing.
        (Some(old), Some(new)) => {
            (old.hidden, old.frozen, &old.merged) == (new.hidden, new.frozen, &new.merged)
                && (wide || old.columns == new.columns)
        }
        (None, None) => true,
        _ => false,
    };
    let (old, new) = (cells(old, name), cells(new, name));
    // Also what this person has written: somebody can have changed it since it was saved.
    let is_there = |at: &(usize, usize)| {
        let all = |held: Option<&Held<'_>>| match held {
            Some(held) => {
                let look = held.format.cloned().unwrap_or_default();
                (held.content.clone(), look, held.is_parted)
            }
            None => (CellContent::Empty, CellFormat::default(), false),
        };
        let (was, is) = (all(old.get(at)), all(new.get(at)));
        let written = set.get(at);
        let same_content = match written {
            Some(own) => own.arrives_as(&is.0),
            None => was.0 == is.0,
        };
        let look = given(&looks, *at);
        // What is written as a whole has one look, and a look for all of it can take away the others.
        let same_parts = match (written, &look) {
            (Some(_), _) => !is.2,
            (None, Some(_)) => was.2 || !is.2,
            (None, None) => was.2 == is.2,
        };
        let look = look.unwrap_or_default();
        same_content
            && same_parts
            && shows(&look, &is.1, &is.0)
            && besides(&look, &was.1) == besides(&look, &is.1)
    };
    is_same && old.keys().chain(new.keys()).chain(set.keys()).all(is_there)
}

// Documents and presentations.

/// A paragraph, whichever kind of document it is in.
struct Letters<'a> {
    text: &'a mut String,
    runs: &'a mut Vec<Run>,
    locked: &'a mut Vec<Locked>,
    links: Option<&'a mut Vec<Link>>,
}

fn in_blocks(blocks: &mut [Block], index: usize) -> Option<Letters<'_>> {
    for block in blocks {
        match block {
            Block::Paragraph(own) => {
                if own.index == index {
                    return Some(Letters {
                        text: &mut own.text,
                        runs: &mut own.runs,
                        locked: &mut own.locked,
                        links: Some(&mut own.links),
                    });
                }
            }
            Block::Table(table) => {
                let mut cells = table.rows.iter_mut().flat_map(|row| &mut row.cells);
                let found = cells.find_map(|cell| in_blocks(&mut cell.blocks, index));
                if found.is_some() {
                    return found;
                }
            }
            Block::Other => {}
        }
    }
    None
}

fn letters(content: &mut Content, spot: Spot) -> Option<Letters<'_>> {
    match (content, spot) {
        (Content::Word(word), Spot::Paragraph(index)) => in_blocks(&mut word.blocks, index),
        (
            Content::Deck(deck),
            Spot::Slide {
                slide,
                text,
                paragraph,
            },
        ) => {
            let mut shapes = deck.slides.get_mut(slide)?.shapes.iter_mut();
            let shape = shapes.find(|shape| shape.text == Some(text))?;
            let own = shape.paragraphs.get_mut(paragraph)?;
            Some(Letters {
                text: &mut own.text,
                runs: &mut own.runs,
                locked: &mut own.locked,
                links: None,
            })
        }
        _ => None,
    }
}

/// How each letter looks. Nothing for one of which nobody can say it before.
fn looks(own: &Letters<'_>) -> Vec<Option<TextFormat>> {
    let mut all = vec![Some(TextFormat::default()); own.text.chars().count()];
    for run in own.runs.iter() {
        for look in all.iter_mut().take(run.end).skip(run.start) {
            *look = Some(run.format.clone());
        }
    }
    all
}

/// Where somebody typed, what stood there, and which letters became which.
type Typed<'a> = (Spot, &'a str, Range<usize>, &'a str);

/// Nothing if one of the steps does something else than typing.
fn typed(mine: &[Edits]) -> Option<Vec<Typed<'_>>> {
    let mut all: Vec<Typed<'_>> = vec![];
    for edits in mine {
        match edits {
            Edits::Word(steps) => {
                for step in steps {
                    let WordEdit::Type {
                        paragraph,
                        seen,
                        start,
                        end,
                        new,
                    } = step
                    else {
                        return None;
                    };
                    all.push((Spot::Paragraph(*paragraph), seen, *start..*end, new));
                }
            }
            Edits::Deck(steps) => {
                for step in steps {
                    let SlideEdit::Type {
                        slide,
                        text,
                        paragraph,
                        seen,
                        start,
                        end,
                        new,
                    } = step
                    else {
                        return None;
                    };
                    let spot = Spot::Slide {
                        slide: *slide,
                        text: *text,
                        paragraph: *paragraph,
                    };
                    all.push((spot, seen, *start..*end, new));
                }
            }
            _ => return None,
        }
    }
    Some(all)
}

fn is_same_text(mut old: Content, mut new: Content, mine: &[Edits]) -> Option<bool> {
    // How the letters look of each paragraph that this person has typed into.
    let mut touched: HashMap<Spot, Vec<Option<TextFormat>>> = HashMap::new();
    for (spot, seen, range, words) in typed(mine)? {
        let own = letters(&mut old, spot)?;
        if own.text.as_str() != seen {
            return None;
        }
        let looks = touched.entry(spot).or_insert_with(|| looks(&own));
        let text = after(seen, range.clone(), words)?;
        // New letters look like the one before them, or else like the one behind them.
        let beside = range.start.checked_sub(1).or(Some(range.end));
        let look = beside.and_then(|at| looks.get(at).cloned()).flatten();
        let count = words.chars().count();
        drop(looks.splice(range, std::iter::repeat_n(look, count)));
        *own.text = text;
    }
    for (spot, own_looks) in touched {
        let (own, now) = (letters(&mut old, spot)?, letters(&mut new, spot)?);
        let now_looks = looks(&now);
        let same_looks = own_looks.len() == now_looks.len()
            && own_looks
                .iter()
                .zip(&now_looks)
                .all(|(own, now)| own.is_none() || own == now);
        let reasons = |all: &[Locked]| -> Vec<String> {
            all.iter().map(|locked| locked.reason.clone()).collect()
        };
        let targets = |all: Option<&[Link]>| -> Vec<String> {
            let all = all.unwrap_or_default();
            all.iter().map(|link| link.target.clone()).collect()
        };
        let same = own.text == now.text
            && same_looks
            && reasons(own.locked) == reasons(now.locked)
            && targets(own.links.as_deref().map(Vec::as_slice))
                == targets(now.links.as_deref().map(Vec::as_slice));
        if !same {
            return Some(false);
        }
        // It is the same one, and its places are counted anew.
        own.runs.clone_from(now.runs);
        own.locked.clone_from(now.locked);
        if let (Some(own), Some(now)) = (own.links, now.links) {
            own.clone_from(now);
        }
    }
    Some(old == new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::documents::{Cell, Cells, Paragraph, Sheet, Word};

    fn costs(cells: &[(&str, &str)]) -> Workbook {
        let cell = |(at, text): &(&str, &str)| Cell {
            at: (*at).into(),
            holds: CellContent::Text((*text).into()),
            result: None,
            format: 0,
        };
        Workbook {
            sheets: vec![Sheet {
                name: "Costs".into(),
                hidden: false,
                cells: true,
                columns: vec![],
                rows: vec![],
                merged: vec![],
                frozen: (0, 0),
            }],
            formats: vec![],
            cells: vec![Cells {
                sheet: 0,
                cells: cells.iter().map(cell).collect(),
                parted: vec![],
            }],
            lines: vec![],
            from_1904: false,
        }
    }

    fn set(sheet: &str, cell: &str) -> Edits {
        Edits::Workbook(vec![SheetEdit::Set {
            sheet: sheet.into(),
            cell: cell.into(),
            seen: CellContent::Empty,
            content: CellContent::Formula("A1*2".into()),
            number: None,
        }])
    }

    /// This cell holds that now.
    fn holding(mut book: Workbook, at: &str, holds: CellContent) -> Workbook {
        let mut cells = book.cells[0].cells.iter_mut();
        cells.find(|cell| cell.at == at).unwrap().holds = holds;
        book
    }

    #[test]
    fn a_sheet_is_the_same_but_for_the_cells_that_somebody_wrote() {
        let old = costs(&[("A1", "Rent"), ("A2", "Food")]);
        let is_same = |new: &Workbook, mine: &[Edits]| {
            let content = |book: &Workbook| Content::Workbook(book.clone());
            is_only_mine(&content(&old), &content(new), "Costs", mine)
        };
        assert!(is_same(&old, &[]));
        // Google can write it in other letters.
        let formula = CellContent::Formula("a1 * 2".into());
        let new = costs(&[("A1", "Rent"), ("A2", "Food"), ("B1", "")]);
        let new = holding(new, "B1", formula);
        assert!(is_same(&new, &[set("Costs", "B1")]));
        // Somebody has changed it or taken it away since it was saved.
        let other = holding(new.clone(), "B1", CellContent::Number(90.));
        assert!(!is_same(&other, &[set("Costs", "B1")]) && !is_same(&old, &[set("Costs", "B1")]));
        // The same cell of another sheet is another one.
        assert!(!is_same(&new, &[set("Plan", "B1")]) && !is_same(&new, &[]));
        // A new row, a word of somebody else, and one that is gone.
        for cells in [
            [("A2", "Rent"), ("A3", "Food")],
            [("A1", "Rent"), ("A2", "Fuel")],
            [("A1", "Rent"), ("A3", "Food")],
        ] {
            assert!(!is_same(&costs(&cells), &[set("Costs", "B1")]), "{cells:?}");
        }
        // Only another look, or cells that became one.
        let mut bold = old.clone();
        bold.formats = vec![
            CellFormat::default(),
            CellFormat {
                bold: Some(true),
                ..CellFormat::default()
            },
        ];
        bold.cells[0].cells[1].format = 1;
        assert!(!is_same(&bold, &[]));
        let look = |format: CellFormat| {
            Edits::Workbook(vec![SheetEdit::FormatCells {
                sheet: "Costs".into(),
                range: "A2".into(),
                format,
            }])
        };
        let own = |bold: bool, fill: Option<&str>| {
            look(CellFormat {
                bold: Some(bold),
                fill: fill.map(str::to_owned),
                ..CellFormat::default()
            })
        };
        // The last one counts, and no fill is none.
        assert!(is_same(&bold, &[own(false, Some("")), own(true, None)]));
        assert!(!is_same(&bold, &[own(false, None)]));
        // Somebody else has given it another colour since.
        bold.formats[1].fill = Some("ff0000".into());
        assert!(!is_same(&bold, &[own(true, None)]));
        assert!(is_same(&bold, &[own(true, Some("FF0000"))]));
        let mut merged = old.clone();
        merged.sheets[0].merged = vec!["C1:C2".into()];
        assert!(!is_same(&merged, &[]));
        // After a new row of their own nobody can say it.
        let row = Edits::Workbook(vec![SheetEdit::InsertRows {
            sheet: "Costs".into(),
            rows: "9".into(),
        }]);
        assert!(!is_same(&old, &[row]));
    }

    fn page(lines: &[&str], bold: Option<Range<usize>>) -> Content {
        let block = |(index, text): (usize, &&str)| {
            let bold = bold.clone().filter(|_| index == 0);
            let runs = bold.map(|bold| Run {
                start: bold.start,
                end: bold.end,
                format: TextFormat {
                    bold: Some(true),
                    ..TextFormat::default()
                },
            });
            Block::Paragraph(Paragraph {
                index,
                text: (*text).into(),
                locked: vec![],
                runs: runs.into_iter().collect(),
                links: vec![],
                style: None,
                align: None,
                list: None,
            })
        };
        Content::Word(Word {
            styles: vec![],
            blocks: lines.iter().enumerate().map(block).collect(),
        })
    }

    #[test]
    fn a_document_is_the_same_but_for_the_words_that_somebody_typed() {
        let old = page(&["blue tiles", "Boats"], Some(0..4));
        let step = |seen: &str, at: usize, new: &str| WordEdit::Type {
            paragraph: 0,
            seen: seen.into(),
            start: at,
            end: at,
            new: new.into(),
        };
        let mine = [
            Edits::Word(vec![step("blue tiles", 4, "ish")]),
            Edits::Word(vec![step("blueish tiles", 13, "!")]),
        ];
        let is_same = |new: &Content| is_only_mine(&old, new, "t1", &mine);
        assert!(is_same(&page(&["blueish tiles!", "Boats"], Some(0..7))));
        for (lines, bold) in [
            // Somebody else has written, and here only given it another look.
            (vec!["blueish tiles!", "Red boats"], 0..7),
            (vec!["blueish old tiles!", "Boats"], 0..7),
            (vec!["New", "blueish tiles!", "Boats"], 0..3),
            (vec!["blueish tiles!", "Boats"], 0..13),
        ] {
            assert!(!is_same(&page(&lines, Some(bold))), "{lines:?}");
        }
        // It hasn't arrived.
        assert!(!is_same(&old));
    }
}
