//! Whether a Google document still reads as it did, but for what this person wrote into it.
//!
//! What waits behind a save was made for the document as it stood on screen. Google doesn't always
//! prove that nobody else was there meanwhile, so it is read again and compared. **If anything else
//! is another, it isn't the same:** a person looks at it then, and nothing is guessed here.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Range,
};

use aulora_api::documents::{
    Block, CellContent, CellFormat, CellResult, Content, Edits, Horizontal, Link, Locked, Run,
    Sheet, SheetEdit, SlideEdit, TextFormat, WordEdit, Workbook,
};

use crate::{
    grid::Area,
    look::{Spot, place},
    meanwhile::after,
    reads::{named, reads},
    typed::means_same,
};

/// Cells of a sheet that somebody has had on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub area: Area,
    /// How many rows and columns the whole sheet has.
    pub size: (usize, usize),
}

impl Seen {
    /// Whether all of these are among them, as far as the sheet has them.
    pub fn holds(&self, cells: &Area) -> bool {
        let cut = |own: &Range<usize>, end: usize| own.start.min(end)..own.end.min(end);
        let rows = cut(&cells.rows, self.size.0);
        self.area
            .holds(&Area::new(rows, cut(&cells.columns, self.size.1)))
    }

    /// The same for what a step changes.
    pub fn shows(&self, write: &Write) -> bool {
        let of =
            |own: &Option<Range<usize>>, all: &Range<usize>| own.clone().unwrap_or(all.clone());
        let rows = of(&write.rows, &self.area.rows);
        self.holds(&Area::new(rows, of(&write.columns, &self.area.columns)))
    }
}

/// What a step for a sheet changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub sheet: String,
    /// Nothing if it is about whole columns.
    pub rows: Option<Range<usize>>,
    /// Nothing if it is about whole rows.
    pub columns: Option<Range<usize>>,
}

/// What steps for a spreadsheet are about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Touches {
    pub writes: Vec<Write>,
    /// The cells that its formulas read, and their sheets. `None` if the words of one don't say that:
    /// it can be anything then.
    pub reads: Option<Vec<(String, Area)>>,
}

/// What these steps change and read, for whoever has to look whether it still is as somebody saw it.
/// `None` if one of them moves the places of others, or takes away what no client is shown in full: a
/// colour can be one of the theme, and a text can go on behind its cell in more than one way.
pub fn touches(edits: &Edits) -> Option<Touches> {
    let Edits::Workbook(steps) = edits else {
        return None;
    };
    let mut writes = vec![];
    let mut cells = Some(vec![]);
    for step in steps {
        let write = match step {
            SheetEdit::Set {
                sheet,
                cell,
                content,
                ..
            } => {
                if let CellContent::Formula(formula) = content {
                    cells = cells.zip(reads(formula)).map(|(mut all, own)| {
                        let of = |own: Option<String>| own.unwrap_or_else(|| sheet.clone());
                        all.extend(own.parts.into_iter().map(|own| (of(own.sheet), own.area)));
                        all
                    });
                }
                let area = named(cell)?;
                (sheet, Some(area.rows), Some(area.columns))
            }
            SheetEdit::FormatCells {
                sheet,
                range,
                format,
            } => {
                if format.fill.is_some() || format.color.is_some() || format.wrap.is_some() {
                    return None;
                }
                let area = named(range)?;
                (sheet, Some(area.rows), Some(area.columns))
            }
            SheetEdit::SetColumnWidth { sheet, columns, .. } => {
                (sheet, None, Some(named(columns)?.columns))
            }
            SheetEdit::SetRowHeight { sheet, rows, .. } => (sheet, Some(named(rows)?.rows), None),
            _ => return None,
        };
        let (sheet, rows, columns) = write;
        writes.push(Write {
            sheet: sheet.clone(),
            rows,
            columns,
        });
    }
    Some(Touches {
        writes,
        reads: cells,
    })
}

/// Whether `new` is `old` with these steps in it, which are saved. Of a workbook only the cells of
/// `sheet` count, since each of its sheets comes by itself, and `seen` says which of them were asked
/// for. False also if nobody can say it, such as after a new row.
pub fn is_only_mine(
    old: &Content,
    new: &Content,
    sheet: &str,
    mine: &[Edits],
    seen: Option<&Seen>,
) -> bool {
    match (old, new) {
        (Content::Workbook(old), Content::Workbook(new)) => {
            is_same_sheet(old, new, sheet, mine, seen)
        }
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
    /// What a formula gives.
    result: Option<&'a CellResult>,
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
                result: cell.result.as_ref(),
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

/// How wide a column and how high a row is in Google Sheets, in pixels. It says nothing of the usual ones.
fn across(width: Option<f64>) -> i64 {
    width.map_or(100., |own| own * 7. + 5.).round() as i64
}

fn down(height: Option<f64>) -> i64 {
    height.map_or(21., |own| own / 0.75).round() as i64
}

/// The columns that aren't as usual, counted from nought: how wide each is, and whether it is hidden.
fn columns(sheet: &Sheet) -> BTreeMap<usize, (i64, bool)> {
    let of = |own: &aulora_api::documents::Column| {
        let (first, last) = (own.first as usize, own.last as usize);
        let look = (across(own.width), own.hidden);
        (first..last + 1).filter_map(move |at| Some((at.checked_sub(1)?, look)))
    };
    sheet.columns.iter().flat_map(of).collect()
}

/// The rows that aren't as high as usual, counted from nought.
fn heights(sheet: &Sheet) -> BTreeMap<usize, i64> {
    let of = |own: &aulora_api::documents::Row| {
        let at = (own.row as usize).checked_sub(1)?;
        Some((at, down(own.height)))
    };
    sheet.rows.iter().filter_map(of).collect()
}

/// Filters hide rows too. Whatever sums up what is in sight is another number then.
fn hidden(sheet: &Sheet) -> BTreeSet<u32> {
    let rows = sheet.rows.iter().filter(|row| row.hidden);
    rows.map(|row| row.row).collect()
}

fn sheet_of<'a>(book: &'a Workbook, name: &str) -> Option<&'a Sheet> {
    book.sheets.iter().find(|sheet| sheet.name == name)
}

/// The part of these rows or columns that somebody has seen.
fn inside(own: &Range<usize>, seen: &Range<usize>) -> Range<usize> {
    let start = own.start.max(seen.start);
    start..own.end.min(seen.end).max(start)
}

/// All steps for spreadsheets, one after the other.
fn steps(all: &[Edits]) -> impl Iterator<Item = &SheetEdit> {
    let own = all.iter().filter_map(|edits| match edits {
        Edits::Workbook(steps) => Some(steps),
        _ => None,
    });
    own.flatten()
}

/// Whether what these steps take away is as it was, beyond what [`is_only_mine`] compares. **The height
/// of a row can follow what somebody types into it,** so another one says nothing by itself. But whoever
/// sets it has to have seen it. Of a text with several looks nobody is told which ones they are.
pub fn is_kept(
    (old, new): (&Content, &Content),
    sheet: &str,
    mine: &[Edits],
    next: &Edits,
    seen: &Seen,
) -> bool {
    let (Content::Workbook(old), Content::Workbook(new)) = (old, new) else {
        return false;
    };
    let heights = |book| sheet_of(book, sheet).map(heights).unwrap_or_default();
    let (mut was, is) = (heights(old), heights(new));
    for step in steps(mine) {
        if let SheetEdit::SetRowHeight {
            sheet: own,
            rows,
            height,
        } = step
            && own == sheet
        {
            let Some(area) = named(rows) else {
                return false;
            };
            was.extend(inside(&area.rows, &seen.area.rows).map(|row| (row, down(*height))));
        }
    }
    let parted = cells(old, sheet);
    let is_same = |step: &SheetEdit| match step {
        SheetEdit::SetRowHeight {
            sheet: own, rows, ..
        } if own == sheet => named(rows).is_some_and(|area| {
            let of = |all: &BTreeMap<usize, i64>, row: usize| {
                all.get(&row).copied().unwrap_or_else(|| down(None))
            };
            inside(&area.rows, &seen.area.rows).all(|row| of(&was, row) == of(&is, row))
        }),
        SheetEdit::Set {
            sheet: own, cell, ..
        } if own == sheet => place(cell)
            .and_then(|at| parted.get(&at))
            .is_none_or(|held| !held.is_parted),
        _ => true,
    };
    steps(std::slice::from_ref(next)).all(is_same)
}

/// What the formula in this cell gives.
fn gives<'a>(
    all: &HashMap<(usize, usize), Held<'a>>,
    at: &(usize, usize),
) -> Option<&'a CellResult> {
    all.get(at).and_then(|held| held.result)
}

/// Whether what a formula gives now can only come of this person's own changes: all that it reads is here
/// and was compared, and they have changed some of it. `changed` are their cells and those that give
/// something else since.
fn is_own_result(
    held: &Held<'_>,
    sheet: &str,
    seen: Option<&Seen>,
    changed: &HashSet<(usize, usize)>,
) -> bool {
    let CellContent::Formula(formula) = held.content else {
        return false;
    };
    let (Some(own), Some(seen)) = (reads(formula), seen) else {
        return false;
    };
    let is_here = |part: &crate::reads::Part| {
        let other = part.sheet.as_ref();
        other.is_none_or(|other| other.to_lowercase() == sheet.to_lowercase())
            && seen.holds(&part.area)
    };
    let has_changed = |part: &crate::reads::Part| changed.iter().any(|at| part.area.has(*at));
    own.parts.iter().all(is_here) && (own.is_changing || own.parts.iter().any(has_changed))
}

fn is_same_sheet(
    old: &Workbook,
    new: &Workbook,
    name: &str,
    mine: &[Edits],
    seen: Option<&Seen>,
) -> bool {
    let (mut set, mut looks, mut widths) = (HashMap::new(), vec![], vec![]);
    for step in steps(mine) {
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
            SheetEdit::SetColumnWidth {
                sheet,
                columns,
                width,
            } if sheet == name => {
                let (Some(area), Some(seen)) = (named(columns), seen) else {
                    return false;
                };
                widths.push((inside(&area.columns, &seen.area.columns), across(*width)));
            }
            SheetEdit::Set { .. }
            | SheetEdit::FormatCells { .. }
            | SheetEdit::SetColumnWidth { .. }
            | SheetEdit::SetRowHeight { .. } => {}
            // Places are others after it.
            _ => return false,
        }
    }
    let is_same = match (sheet_of(old, name), sheet_of(new, name)) {
        // How high a row is follows what somebody types into it, so that says nothing here.
        (Some(old), Some(new)) => {
            let usual = (across(None), false);
            let (mut was, is) = (columns(old), columns(new));
            for (own, width) in widths {
                for at in own {
                    was.entry(at).or_insert(usual).0 = width;
                }
            }
            let of =
                |all: &BTreeMap<usize, (i64, bool)>, at: &usize| *all.get(at).unwrap_or(&usual);
            (old.hidden, old.frozen, &old.merged) == (new.hidden, new.frozen, &new.merged)
                && hidden(old) == hidden(new)
                && was
                    .keys()
                    .chain(is.keys())
                    .all(|at| of(&was, at) == of(&is, at))
        }
        (None, None) => true,
        _ => false,
    };
    let (old, new) = (cells(old, name), cells(new, name));
    // What somebody has in front of them counts, and not only the words of a formula: it can read cells
    // that aren't on screen.
    let others = old.keys().chain(new.keys());
    let others = others.filter(|at| gives(&old, at) != gives(&new, at));
    let changed: HashSet<(usize, usize)> = others.chain(set.keys()).copied().collect();
    let gives_same = |at: &(usize, usize)| {
        set.contains_key(at)
            || gives(&old, at) == gives(&new, at)
            || new
                .get(at)
                .is_some_and(|held| is_own_result(held, name, seen, &changed))
    };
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
            && gives_same(at)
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

/// Where each letter leads, "" for nowhere. Nothing for one of which nobody can say it before.
fn leads(own: &Letters<'_>) -> Vec<Option<String>> {
    let mut all = vec![Some(String::new()); own.text.chars().count()];
    for link in own.links.as_deref().into_iter().flatten() {
        for target in all.iter_mut().take(link.end).skip(link.start) {
            *target = Some(link.target.clone());
        }
    }
    all
}

/// Whether all letters of which somebody can say it have the same.
fn agree<T: PartialEq>(own: &[Option<T>], now: &[Option<T>]) -> bool {
    let mut both = own.iter().zip(now);
    own.len() == now.len() && both.all(|(own, now)| own.is_none() || own == now)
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
    // How the letters look of each paragraph that this person has typed into, and where they lead.
    type Said = (Vec<Option<TextFormat>>, Vec<Option<String>>);
    let mut touched: HashMap<Spot, Said> = HashMap::new();
    for (spot, seen, range, words) in typed(mine)? {
        let own = letters(&mut old, spot)?;
        if own.text.as_str() != seen {
            return None;
        }
        let (looks, leads) = touched
            .entry(spot)
            .or_insert_with(|| (looks(&own), leads(&own)));
        let text = after(seen, range.clone(), words)?;
        // New letters look like the one before them, or else like the one behind them.
        let beside = range.start.checked_sub(1).or(Some(range.end));
        let look = beside.and_then(|at| looks.get(at).cloned()).flatten();
        let count = words.chars().count();
        drop(looks.splice(range.clone(), std::iter::repeat_n(look, count)));
        drop(leads.splice(range, std::iter::repeat_n(None, count)));
        *own.text = text;
    }
    for (spot, (own_looks, own_leads)) in touched {
        let (own, now) = (letters(&mut old, spot)?, letters(&mut new, spot)?);
        let reasons = |all: &[Locked]| -> Vec<String> {
            all.iter().map(|locked| locked.reason.clone()).collect()
        };
        let same = own.text == now.text
            && agree(&own_looks, &looks(&now))
            && agree(&own_leads, &leads(&now))
            && reasons(own.locked) == reasons(now.locked);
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
            is_only_mine(&content(&old), &content(new), "Costs", mine, None)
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

    /// The first 200 rows of a sheet with a thousand.
    fn top() -> Seen {
        Seen {
            area: Area::new(0..200, 0..26),
            size: (1_000, 26),
        }
    }

    /// A formula that is in this cell, and gives that.
    fn giving(mut book: Workbook, at: &str, formula: &str, value: f64) -> Workbook {
        book.cells[0].cells.push(Cell {
            at: at.into(),
            holds: CellContent::Formula(formula.into()),
            result: Some(CellResult::Known {
                value: CellContent::Number(value),
                differs: vec![],
            }),
            format: 0,
        });
        book
    }

    fn number(cell: &str, value: f64) -> Edits {
        Edits::Workbook(vec![SheetEdit::Set {
            sheet: "Costs".into(),
            cell: cell.into(),
            seen: CellContent::Empty,
            content: CellContent::Number(value),
            number: None,
        }])
    }

    fn is_same_top(old: &Workbook, new: &Workbook, mine: &[Edits]) -> bool {
        let content = |book: &Workbook| Content::Workbook(book.clone());
        is_only_mine(&content(old), &content(new), "Costs", mine, Some(&top()))
    }

    /// Council 9, 505 of seat 4: A1 reads a cell far below, and somebody has changed that one.
    #[test]
    fn a_formula_that_gives_something_else_is_not_the_same() {
        let book = |value: f64| giving(costs(&[]), "A1", "A800", value);
        assert!(is_same_top(&book(900.), &book(900.), &[]));
        assert!(!is_same_top(&book(900.), &book(90.), &[]));
        // Nor if this person has changed something that it doesn't read, or only a part of it.
        let with = |value: f64, formula: &str, given: f64| {
            let book = holding(costs(&[("B1", "")]), "B1", CellContent::Number(value));
            giving(book, "A1", formula, given)
        };
        let mine = [number("B1", 2.)];
        for formula in ["A800", "A800+B1", "Plan!A1+B1", "SUM(B:B)", "rent+B1"] {
            let (old, new) = (with(1., formula, 900.), with(2., formula, 90.));
            assert!(!is_same_top(&old, &new, &mine), "{formula}");
        }
        // What only reads their own number, and what is in sight, gives something else by that alone.
        for formula in ["B1*2", "SUM(B1:B9)", "costs!B1", "SUM(B1:B200)"] {
            let (old, new) = (with(1., formula, 2.), with(2., formula, 4.));
            assert!(is_same_top(&old, &new, &mine), "{formula}");
            assert!(!is_same_top(&old, &new, &[]), "{formula}");
        }
        // Also through another formula.
        let chain = |value: f64| {
            let book = with(value, "B1*2", value * 2.);
            giving(book, "A2", "A1*2", value * 4.)
        };
        assert!(is_same_top(&chain(1.), &chain(2.), &mine));
        // The time goes on by itself.
        let now = |value: f64| giving(costs(&[]), "A1", "NOW()", value);
        assert!(is_same_top(&now(1.), &now(2.), &[]));
    }

    fn with_rows(rows: &[(u32, Option<f64>, bool)]) -> Workbook {
        let mut book = costs(&[("A1", "Rent"), ("A2", "Food")]);
        let row = |(row, height, hidden): &(u32, Option<f64>, bool)| aulora_api::documents::Row {
            row: *row,
            height: *height,
            hidden: *hidden,
        };
        book.sheets[0].rows = rows.iter().map(row).collect();
        book
    }

    /// Council 9, 501 of seat 4 and 502 of seat 5: `SUBTOTAL` leaves out what a filter hides.
    #[test]
    fn a_row_that_is_hidden_or_shown_since_is_another_sheet() {
        let plain = with_rows(&[]);
        let hidden = with_rows(&[(2, None, true)]);
        assert!(!is_same_top(&plain, &hidden, &[]) && !is_same_top(&hidden, &plain, &[]));
        assert!(is_same_top(&hidden, &hidden, &[]));
        // Letters make a row higher by themselves.
        let higher = with_rows(&[(2, Some(40.), false)]);
        assert!(is_same_top(&plain, &higher, &[]));
        assert!(!is_same_top(
            &hidden,
            &with_rows(&[(3, Some(40.), true)]),
            &[]
        ));
    }

    /// Council 9, 509 of seat 5.
    #[test]
    fn whoever_sets_the_height_of_a_row_has_seen_it() {
        let high = |rows: &str, height: f64| {
            Edits::Workbook(vec![SheetEdit::SetRowHeight {
                sheet: "Costs".into(),
                rows: rows.into(),
                height: Some(height),
            }])
        };
        let is_kept = |new: &Workbook, mine: &[Edits], next: &Edits| {
            let (old, new) = (with_rows(&[]), Content::Workbook(new.clone()));
            let old = Content::Workbook(old);
            super::is_kept((&old, &new), "Costs", mine, next, &top())
        };
        let (plain, higher) = (with_rows(&[]), with_rows(&[(2, Some(45.), false)]));
        assert!(is_kept(&plain, &[], &high("2:2", 30.)));
        assert!(!is_kept(&higher, &[], &high("2:2", 30.)));
        assert!(!is_kept(&higher, &[], &high("1:3", 30.)));
        // Another row, and the one that they have set themselves.
        assert!(is_kept(&higher, &[], &high("3:3", 30.)));
        assert!(is_kept(&higher, &[high("2:2", 45.)], &high("2:2", 60.)));
        assert!(!is_kept(&plain, &[high("2:2", 45.)], &high("2:2", 60.)));
    }

    #[test]
    fn another_width_of_a_column_counts_also_after_one_of_their_own() {
        let wide = |columns: &[(u32, f64)]| {
            let mut book = costs(&[("A1", "Rent")]);
            let column = |(at, width): &(u32, f64)| aulora_api::documents::Column {
                first: *at,
                last: *at,
                width: Some(*width),
                hidden: false,
            };
            book.sheets[0].columns = columns.iter().map(column).collect();
            book
        };
        let mine = [Edits::Workbook(vec![SheetEdit::SetColumnWidth {
            sheet: "Costs".into(),
            columns: "B".into(),
            width: Some(20.),
        }])];
        assert!(is_same_top(&wide(&[]), &wide(&[(2, 20.)]), &mine));
        // Somebody else has changed the next one, or the same one once more.
        for theirs in [&[(2, 20.), (3, 30.)][..], &[(2, 30.)], &[]] {
            assert!(!is_same_top(&wide(&[]), &wide(theirs), &mine), "{theirs:?}");
        }
    }

    #[test]
    fn steps_say_what_they_change_and_read() {
        let formula = |formula: &str| {
            Edits::Workbook(vec![SheetEdit::Set {
                sheet: "Plan".into(),
                cell: "A1".into(),
                seen: CellContent::Empty,
                content: CellContent::Formula(formula.into()),
                number: None,
            }])
        };
        let own = touches(&formula("Costs!B7*A2")).unwrap();
        let reads = vec![
            ("Costs".to_owned(), Area::cell((6, 1))),
            ("Plan".to_owned(), Area::cell((1, 0))),
        ];
        assert_eq!(own.reads, Some(reads));
        assert!(top().shows(&own.writes[0]));
        assert_eq!(touches(&formula("rent*2")).unwrap().reads, None);
        // A whole column is in sight if some of it is, and a cell far below isn't.
        let strip = Write {
            sheet: "Plan".into(),
            rows: None,
            columns: Some(1..2),
        };
        assert!(top().shows(&strip));
        assert!(!top().holds(&Area::cell((800, 0))) && !top().holds(&Area::new(0..900, 0..1)));
        // Nobody is told here which colour of the theme would go.
        let fill = Edits::Workbook(vec![SheetEdit::FormatCells {
            sheet: "Plan".into(),
            range: "A1".into(),
            format: CellFormat {
                fill: Some("ff0000".into()),
                ..CellFormat::default()
            },
        }]);
        assert_eq!(touches(&fill), None);
    }

    /// Council 9, 505 of seat 5: the words stay, and lead to another heading.
    #[test]
    fn a_link_that_leads_elsewhere_is_another_document() {
        let linked = |words: &str, range: Range<usize>, target: &str| {
            let Content::Word(mut word) = page(&[words, "Boats"], None) else {
                unreachable!()
            };
            if let Block::Paragraph(own) = &mut word.blocks[0] {
                own.links.push(Link {
                    start: range.start,
                    end: range.end,
                    target: target.into(),
                });
            }
            Content::Word(word)
        };
        let old = linked("see tides", 4..9, "#heading=h.1");
        let typed = [Edits::Word(vec![WordEdit::Type {
            paragraph: 0,
            seen: "see tides".into(),
            start: 0,
            end: 0,
            new: "so ".into(),
        }])];
        let is_same = |new: &Content| is_only_mine(&old, new, "t1", &typed, None);
        assert!(is_same(&linked("so see tides", 7..12, "#heading=h.1")));
        assert!(!is_same(&linked("so see tides", 7..12, "#heading=h.2")));
        // The same place, for fewer letters.
        assert!(!is_same(&linked("so see tides", 7..9, "#heading=h.1")));
        // Nobody has typed into this one.
        let is_same = |new: &Content| is_only_mine(&old, new, "t1", &[], None);
        assert!(is_same(&old) && !is_same(&linked("see tides", 4..9, "#heading=h.2")));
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
        let is_same = |new: &Content| is_only_mine(&old, new, "t1", &mine, None);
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
