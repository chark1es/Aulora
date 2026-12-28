//! Where the places of an edit are in a version that somebody else has made since. What
//! can't be found for certain is `Moved`: nothing is ever put somewhere similar.
use super::super::edit::Refusal;
use aulora_documents::{
    Block, CellContent, DeckModel, Document, Edit, Format as Office, Outline, Sheet, SheetEdit,
    SlideEdit, SlideModel, WordEdit,
};
use std::{collections::HashMap, hash::Hash, ops::Range};

fn moved<T>(why: &'static str) -> Result<T, Refusal> {
    Err(Refusal::Moved(why.into()))
}

const PARAGRAPH: &str = "somebody changed or removed that paragraph";
const TABLE: &str = "somebody changed that table";
const SLIDE: &str = "somebody changed or removed that slide";
const SLIDES: &str = "somebody added, moved or removed slides";
const SHEET: &str = "somebody renamed or removed that sheet";
const SHEETS: &str = "somebody added, moved or removed sheets";
const SHIFTED: &str = "somebody added or removed rows or columns there";
const LOST: &str = "somebody changed what would be removed";

/// For each old item, where it is among the new ones. Only equal items match, in order.
/// Among several alike, one matches if what is around it does.
pub(in crate::files) fn align<T: Eq + Hash>(old: &[T], new: &[T]) -> Vec<Option<usize>> {
    let mut found = vec![None; old.len()];
    let mut open = vec![(0..old.len(), 0..new.len())];
    while let Some((mut a, mut b)) = open.pop() {
        while !a.is_empty() && !b.is_empty() && old[a.start] == new[b.start] {
            found[a.start] = Some(b.start);
            a.start += 1;
            b.start += 1;
        }
        while !a.is_empty() && !b.is_empty() && old[a.end - 1] == new[b.end - 1] {
            a.end -= 1;
            b.end -= 1;
            found[a.end] = Some(b.end);
        }
        if a.is_empty() || b.is_empty() {
            continue;
        }
        // What stands once on both sides is the same thing, and parts the rest.
        let anchors = anchors(old, new, a.clone(), b.clone());
        if anchors.is_empty() {
            continue;
        }
        let mut from = (a.start, b.start);
        for (i, j) in anchors {
            open.push((from.0..i, from.1..j));
            // With the anchor itself, which its own stretch then starts with.
            from = (i, j);
        }
        open.push((from.0..a.end, from.1..b.end));
    }
    found
}

/// Items that are there once on each side, the longest row of them that is in order.
fn anchors<T: Eq + Hash>(
    old: &[T],
    new: &[T],
    a: Range<usize>,
    b: Range<usize>,
) -> Vec<(usize, usize)> {
    let mut seen: HashMap<&T, (usize, usize, usize, usize)> = HashMap::new();
    for i in a {
        let known = seen.entry(&old[i]).or_default();
        (known.0, known.1) = (known.0 + 1, i);
    }
    for j in b {
        let known = seen.entry(&new[j]).or_default();
        (known.2, known.3) = (known.2 + 1, j);
    }
    let once = seen.values().filter(|known| known.0 == 1 && known.2 == 1);
    let mut pairs: Vec<(usize, usize)> = once.map(|known| (known.1, known.3)).collect();
    pairs.sort_unstable();
    // The longest rising row: for each length, the pair that ends one lowest.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = Vec::with_capacity(pairs.len());
    for (at, pair) in pairs.iter().enumerate() {
        let place = ends.partition_point(|&end| pairs[end].1 < pair.1);
        before.push(place.checked_sub(1).map(|last| ends[last]));
        if place == ends.len() {
            ends.push(at);
        } else {
            ends[place] = at;
        }
    }
    let mut row = Vec::new();
    let mut next = ends.last().copied();
    while let Some(at) = next {
        row.push(pairs[at]);
        next = before[at];
    }
    row.reverse();
    row
}

/// The same, and what was changed where it stands: as many items between two that match.
pub(in crate::files) fn nearly(exact: &[Option<usize>], new: usize) -> Vec<Option<usize>> {
    let mut found = exact.to_vec();
    let (mut start, mut from) = (0, 0);
    for end in 0..=exact.len() {
        let to = match exact.get(end) {
            Some(Some(to)) => *to,
            Some(None) => continue,
            None => new,
        };
        if end - start == to - from {
            for (at, slot) in found[start..end].iter_mut().enumerate() {
                *slot = Some(from + at);
            }
        }
        (start, from) = (end + 1, to + 1);
    }
    found
}

/// The place of `at`, or why there is none.
fn placed(map: &[Option<usize>], at: usize, why: &'static str) -> Result<usize, Refusal> {
    match map.get(at) {
        Some(Some(found)) => Ok(*found),
        _ => moved(why),
    }
}

fn open(format: Office, bytes: &[u8]) -> Result<Document<'_>, Refusal> {
    Ok(Document::open(format, bytes, super::view::limits())?)
}

// --- Word ---

fn paragraphs(bytes: &[u8]) -> Result<Vec<String>, Refusal> {
    match open(Office::Docx, bytes)?.outline()? {
        Outline::Word(found) => Ok(found.into_iter().map(|p| p.text).collect()),
        _ => moved(PARAGRAPH),
    }
}

/// What each table holds, in the order of their addresses.
fn tables(blocks: &[Block], found: &mut Vec<String>) {
    for block in blocks {
        let Block::Table(table) = block else { continue };
        let own = found.len();
        found.push(String::new());
        for cell in table.rows.iter().flat_map(|row| &row.cells) {
            tables(&cell.blocks, found);
        }
        let rows = table.rows.iter().map(|row| {
            let cells = row.cells.iter().map(|cell| {
                let texts = cell.blocks.iter().filter_map(|block| match block {
                    Block::Paragraph(paragraph) => Some(paragraph.text.as_str()),
                    _ => None,
                });
                texts.collect::<Vec<_>>()
            });
            cells.collect::<Vec<_>>()
        });
        found[own] = format!("{:?}", rows.collect::<Vec<_>>());
    }
}

fn table_map(own: &[u8], theirs: &[u8]) -> Result<Vec<Option<usize>>, Refusal> {
    let read = |bytes: &[u8]| -> Result<Vec<String>, Refusal> {
        let mut found = Vec::new();
        tables(&open(Office::Docx, bytes)?.word()?.blocks, &mut found);
        Ok(found)
    };
    Ok(align(&read(own)?, &read(theirs)?))
}

fn word(own: &[u8], theirs: &[u8], edits: &[Edit]) -> Result<Vec<Edit>, Refusal> {
    let map = align(&paragraphs(own)?, &paragraphs(theirs)?);
    let place = |at: usize| placed(&map, at, PARAGRAPH);
    let each = edits.iter().map(|edit| {
        let mut edit = edit.clone();
        match &mut edit {
            Edit::Word { paragraph, .. } => *paragraph = place(*paragraph)?,
            Edit::WordStructure(change) => match change {
                WordEdit::FormatText { paragraph, .. }
                | WordEdit::Link { paragraph, .. }
                | WordEdit::FormatParagraph { paragraph, .. }
                | WordEdit::SplitParagraph { paragraph, .. }
                | WordEdit::RemoveParagraph { paragraph, .. }
                | WordEdit::InsertTable { paragraph, .. } => *paragraph = place(*paragraph)?,
                WordEdit::JoinParagraphs { paragraph, .. } => {
                    let next = place(*paragraph + 1)?;
                    *paragraph = place(*paragraph)?;
                    if next != *paragraph + 1 {
                        return moved(PARAGRAPH);
                    }
                }
                WordEdit::InsertRow { table, .. }
                | WordEdit::RemoveRow { table, .. }
                | WordEdit::InsertColumn { table, .. }
                | WordEdit::RemoveColumn { table, .. } => {
                    *table = placed(&table_map(own, theirs)?, *table, TABLE)?;
                }
            },
            _ => return moved(PARAGRAPH),
        }
        Ok(edit)
    });
    each.collect()
}

// --- Presentations ---

struct Decks {
    own: DeckModel,
    theirs: DeckModel,
    /// Slides that are as they were, and those that may have been changed where they are.
    exact: Vec<Option<usize>>,
    near: Vec<Option<usize>>,
}

impl Decks {
    fn read(own: &[u8], theirs: &[u8]) -> Result<Self, Refusal> {
        let read = |bytes: &[u8]| Ok::<_, Refusal>(open(Office::Pptx, bytes)?.deck()?);
        let (own, theirs) = (read(own)?, read(theirs)?);
        let looks = |deck: &DeckModel| -> Vec<String> {
            deck.slides
                .iter()
                .map(|slide| format!("{slide:?}"))
                .collect()
        };
        let exact = align(&looks(&own), &looks(&theirs));
        let near = nearly(&exact, theirs.slides.len());
        Ok(Self {
            own,
            theirs,
            exact,
            near,
        })
    }

    /// The same shape's text there, and the paragraph in it.
    fn text(
        &self,
        slide: &mut usize,
        text: &mut usize,
        paragraph: &mut usize,
        joins: bool,
    ) -> Result<(), Refusal> {
        let holds = |slide: &SlideModel, wanted: usize| {
            slide.shapes.iter().position(|s| s.text == Some(wanted))
        };
        let there = placed(&self.near, *slide, SLIDE)?;
        let (own, theirs) = (&self.own.slides[*slide], &self.theirs.slides[there]);
        let Some(at) = holds(own, *text) else {
            return moved(SLIDE);
        };
        let shape = &own.shapes[at];
        let mut same = theirs.shapes.iter();
        let same = same.find(|s| s.id == shape.id && s.text.is_some());
        let Some((other, place)) = same.and_then(|s| Some((s, s.text?))) else {
            return moved(SLIDE);
        };
        let texts = |shape: &aulora_documents::ShapeModel| -> Vec<String> {
            shape.paragraphs.iter().map(|p| p.text.clone()).collect()
        };
        let map = align(&texts(shape), &texts(other));
        let found = placed(&map, *paragraph, PARAGRAPH)?;
        if joins && placed(&map, *paragraph + 1, PARAGRAPH)? != found + 1 {
            return moved(PARAGRAPH);
        }
        (*slide, *text, *paragraph) = (there, place, found);
        Ok(())
    }

    /// Where something goes that was to stand in front of slide `at`, or after the last.
    fn before(&self, at: usize) -> Result<usize, Refusal> {
        if at == self.own.slides.len() {
            return Ok(self.theirs.slides.len());
        }
        placed(&self.near, at, SLIDES)
    }

    fn fit(&self, edit: &mut SlideEdit) -> Result<(), Refusal> {
        let count = self.theirs.slides.len();
        match edit {
            SlideEdit::MoveSlide { seen, from, to } => {
                if *seen != count {
                    return moved(SLIDES);
                }
                let there = placed(&self.near, *from, SLIDE)?;
                (*from, *to) = (there, self.before(*to)?);
            }
            SlideEdit::AddSlide { seen, at, .. } => {
                if self.own.layouts != self.theirs.layouts {
                    return moved(SLIDES);
                }
                (*seen, *at) = (count, self.before(*at)?);
            }
            SlideEdit::DuplicateSlide { seen, slide } => {
                (*seen, *slide) = (count, placed(&self.near, *slide, SLIDE)?);
            }
            // Only as it was seen, or somebody's change would go with it.
            SlideEdit::RemoveSlide { seen, slide } => {
                (*seen, *slide) = (count, placed(&self.exact, *slide, SLIDE)?);
            }
            // The shape's ID says which one, and its place that it wasn't moved.
            SlideEdit::PlaceShape { slide, .. } | SlideEdit::StyleShape { slide, .. } => {
                *slide = placed(&self.near, *slide, SLIDE)?;
            }
            SlideEdit::JoinParagraphs {
                slide,
                text,
                paragraph,
                ..
            } => self.text(slide, text, paragraph, true)?,
            SlideEdit::FormatText {
                slide,
                text,
                paragraph,
                ..
            }
            | SlideEdit::FormatParagraph {
                slide,
                text,
                paragraph,
                ..
            }
            | SlideEdit::SplitParagraph {
                slide,
                text,
                paragraph,
                ..
            } => self.text(slide, text, paragraph, false)?,
        }
        Ok(())
    }
}

fn deck(own: &[u8], theirs: &[u8], edits: &[Edit]) -> Result<Vec<Edit>, Refusal> {
    let decks = Decks::read(own, theirs)?;
    let each = edits.iter().map(|edit| {
        let mut edit = edit.clone();
        match &mut edit {
            Edit::Slide {
                slide,
                shape,
                paragraph,
                ..
            } => decks.text(slide, shape, paragraph, false)?,
            Edit::SlideStructure(change) => decks.fit(change)?,
            _ => return moved(SLIDE),
        }
        Ok(edit)
    });
    each.collect()
}

// --- Workbooks ---

/// The row and column of an address such as `B7`.
fn address(text: &str) -> Option<(u32, u32)> {
    let split = text.find(|c: char| c.is_ascii_digit())?;
    Some((text[split..].parse().ok()?, letters(&text[..split])?))
}

fn letters(text: &str) -> Option<u32> {
    let mut number = 0u32;
    for byte in text.bytes() {
        let digit = byte.to_ascii_uppercase().checked_sub(b'A')?;
        let digit = u32::from(digit).checked_add(1).filter(|d| *d <= 26)?;
        number = number.checked_mul(26)?.checked_add(digit)?;
    }
    (number > 0).then_some(number)
}

/// The rows of a sheet, or its columns, that hold something: which one, and what. A
/// formula counts as one whatever it says, because it changes when others move.
fn lines(sheet: &Sheet, rows: bool) -> (Vec<u32>, Vec<String>) {
    let mut found: std::collections::BTreeMap<u32, String> = Default::default();
    for cell in &sheet.cells {
        let Some((row, column)) = address(&cell.address) else {
            continue;
        };
        let holds = match &cell.content {
            CellContent::Empty => continue,
            CellContent::Formula(_) | CellContent::Unreadable => "=".to_owned(),
            other => format!("{other:?}"),
        };
        let (line, across) = if rows { (row, column) } else { (column, row) };
        *found.entry(line).or_default() += &format!("{across}:{holds}\n");
    }
    found.into_iter().unzip()
}

/// Whether every row and column is still where it was, as far as they can be told apart.
fn stands(own: &Sheet, theirs: &Sheet) -> bool {
    [true, false].into_iter().all(|rows| {
        let ((from, old), (to, new)) = (lines(own, rows), lines(theirs, rows));
        let map = align(&old, &new);
        let mut pairs = map.iter().enumerate();
        pairs.all(|(at, found)| found.is_none_or(|found| from[at] == to[found]))
    })
}

/// Whether both hold the same in some of their cells.
fn alike(own: &Sheet, theirs: &Sheet, inside: impl Fn(u32, u32) -> bool) -> bool {
    let held = |sheet: &Sheet| -> Vec<String> {
        let cells = sheet.cells.iter().filter(|cell| {
            let at = address(&cell.address);
            cell.content != CellContent::Empty && at.is_some_and(|(row, col)| inside(row, col))
        });
        cells
            .map(|cell| format!("{} {:?}", cell.address, cell.content))
            .collect()
    };
    held(own) == held(theirs)
}

/// `3:4` or `B:D` as a stretch.
fn stretch(text: &str, read: fn(&str) -> Option<u32>) -> Option<Range<u32>> {
    let text = text.replace('$', "");
    let (first, last) = text.split_once(':').unwrap_or((&text, &text));
    let (first, last) = (read(first)?, read(last)?);
    Some(first.min(last)..first.max(last).saturating_add(1))
}

fn sheets(bytes: &[u8]) -> Result<Vec<Sheet>, Refusal> {
    match open(Office::Xlsx, bytes)?.outline()? {
        Outline::Sheets(found) => Ok(found),
        _ => moved(SHEET),
    }
}

fn called<'a>(list: &'a [Sheet], name: &str) -> Option<&'a Sheet> {
    let mut all = list.iter();
    all.find(|sheet| sheet.name.to_lowercase() == name.to_lowercase())
}

fn workbook(own: &[u8], theirs: &[u8], edits: &[Edit]) -> Result<Vec<Edit>, Refusal> {
    let (own, theirs) = (sheets(own)?, sheets(theirs)?);
    let named = |name: &str| match (called(&own, name), called(&theirs, name)) {
        (Some(own), Some(theirs)) => Ok((own, theirs)),
        _ => moved(SHEET),
    };
    let stood = |name: &str| {
        let (own, theirs) = named(name)?;
        if stands(own, theirs) {
            Ok((own, theirs))
        } else {
            moved(SHIFTED)
        }
    };
    let names = |list: &[Sheet]| -> Vec<String> { list.iter().map(|s| s.name.clone()).collect() };
    for edit in edits {
        match edit {
            Edit::Cell(cell) => {
                stood(&cell.sheet)?;
            }
            Edit::SheetStructure(change) => match change {
                SheetEdit::RemoveRows { sheet, rows } => {
                    let (own, theirs) = stood(sheet)?;
                    let gone = stretch(rows, |text| text.parse().ok());
                    let inside =
                        |row: u32, _: u32| gone.as_ref().is_some_and(|gone| gone.contains(&row));
                    if !alike(own, theirs, inside) {
                        return moved(LOST);
                    }
                }
                SheetEdit::RemoveColumns { sheet, columns } => {
                    let (own, theirs) = stood(sheet)?;
                    let gone = stretch(columns, letters);
                    let inside =
                        |_: u32, col: u32| gone.as_ref().is_some_and(|gone| gone.contains(&col));
                    if !alike(own, theirs, inside) {
                        return moved(LOST);
                    }
                }
                SheetEdit::RemoveSheet { sheet } => {
                    let (own, theirs) = named(sheet)?;
                    if !alike(own, theirs, |_, _| true) {
                        return moved(LOST);
                    }
                }
                SheetEdit::RenameSheet { sheet, .. } => {
                    named(sheet)?;
                }
                SheetEdit::AddSheet { .. } | SheetEdit::MoveSheet { .. } => {
                    if names(&own) != names(&theirs) {
                        return moved(SHEETS);
                    }
                }
                SheetEdit::FormatCells { sheet, .. }
                | SheetEdit::SetColumnWidth { sheet, .. }
                | SheetEdit::SetRowHeight { sheet, .. }
                | SheetEdit::InsertRows { sheet, .. }
                | SheetEdit::InsertColumns { sheet, .. }
                | SheetEdit::MergeCells { sheet, .. }
                | SheetEdit::UnmergeCells { sheet, .. } => {
                    stood(sheet)?;
                }
            },
            _ => return moved(SHEET),
        }
    }
    Ok(edits.to_vec())
}

/// The edits as they are to be made to `theirs`, if they were to be made to `own`.
pub(super) fn office(
    format: Office,
    own: &[u8],
    theirs: &[u8],
    edits: &[Edit],
) -> Result<Vec<Edit>, Refusal> {
    let fitted = match format {
        Office::Docx => word(own, theirs, edits),
        Office::Pptx => deck(own, theirs, edits),
        _ => workbook(own, theirs, edits),
    }?;
    // More goes with a slide or a row than what was compared to find it: notes, pictures,
    // looks. All of it has to be what the person saw.
    let (own, theirs) = (open(format, own)?, open(format, theirs)?);
    for (edit, there) in edits.iter().zip(&fitted) {
        if own.loses(edit)? != theirs.loses(there)? {
            return moved(LOST);
        }
    }
    Ok(fitted)
}

// --- Text ---

/// A stretch that differs, in both texts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hunk {
    own: Range<usize>,
    theirs: Range<usize>,
}

/// How one text became another, line by line, to find a place of the one in the other.
pub(super) struct Drift(Vec<Hunk>);

impl Drift {
    pub(super) fn between(own: &str, theirs: &str) -> Self {
        let lines = |text| -> Vec<&str> { str::split_inclusive(text, '\n').collect() };
        let (old, new) = (lines(own), lines(theirs));
        let map = align(&old, &new);
        let (mut hunks, mut from, mut at) = (Vec::new(), (0, 0), (0, 0));
        // `from` are lines, and `at` the bytes where they start.
        for end in 0..=old.len() {
            let to = match map.get(end) {
                Some(Some(to)) => *to,
                Some(None) => continue,
                None => new.len(),
            };
            let length = |lines: &[&str]| lines.iter().map(|line| line.len()).sum::<usize>();
            let gone = at.0 + length(&old[from.0..end]);
            let come = at.1 + length(&new[from.1..to]);
            if gone > at.0 || come > at.1 {
                hunks.push(Hunk {
                    own: at.0..gone,
                    theirs: at.1..come,
                });
            }
            let same = old.get(end).map_or(0, |line| line.len());
            (from, at) = ((end + 1, to + 1), (gone + same, come + same));
        }
        Self(hunks)
    }

    /// Where a stretch that nobody else touched starts in the other text.
    pub(super) fn place(&self, range: &Range<usize>) -> Result<usize, Refusal> {
        let mut last = (0, 0);
        for hunk in &self.0 {
            if hunk.own.end <= range.start {
                last = (hunk.own.end, hunk.theirs.end);
            } else if hunk.own.start >= range.end {
                break;
            } else {
                return moved("somebody changed the text there");
            }
        }
        Ok(range.start - last.0 + last.1)
    }

    /// Follows an edit that ended at `end` in the first text and made each so much longer
    /// or shorter.
    pub(super) fn edited(&mut self, range: &Range<usize>, own: isize, theirs: isize) {
        for hunk in &mut self.0 {
            if hunk.own.end <= range.start {
                continue;
            }
            let by = |stretch: &Range<usize>, by: isize| {
                stretch.start.saturating_add_signed(by)..stretch.end.saturating_add_signed(by)
            };
            (hunk.own, hunk.theirs) = (by(&hunk.own, own), by(&hunk.theirs, theirs));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(old: &str, new: &str) -> Vec<Option<usize>> {
        let items = |text: &str| -> Vec<char> { text.chars().collect() };
        align(&items(old), &items(new))
    }

    #[test]
    fn what_is_the_same_is_found_and_nothing_else() {
        assert_eq!(map("abc", "abc"), [Some(0), Some(1), Some(2)]);
        assert_eq!(map("abc", "xabyc"), [Some(1), Some(2), Some(4)]);
        assert_eq!(map("abc", "axc"), [Some(0), None, Some(2)]);
        assert_eq!(map("", "a"), []);
        // Two alike are told apart by their neighbours.
        assert_eq!(
            map("a-b-c", "a-xb-c"),
            [Some(0), Some(1), Some(3), Some(4), Some(5)]
        );
        // One of two that changed places is where it was, and the other isn't found.
        assert_eq!(map("ab", "ba").iter().flatten().count(), 1);
        let long: Vec<u32> = (0..50_000).collect();
        let less: Vec<u32> = long.iter().copied().filter(|n| n % 7 != 3).collect();
        let found = align(&long, &less);
        assert!(
            found
                .iter()
                .zip(&long)
                .all(|(at, n)| at.map(|at| less[at]) == (n % 7 != 3).then_some(*n))
        );
    }

    #[test]
    fn an_item_changed_in_its_place_is_found_only_between_the_same() {
        let near = |old: &str, new: &str| nearly(&map(old, new), new.chars().count());
        assert_eq!(near("abc", "axc"), [Some(0), Some(1), Some(2)]);
        assert_eq!(near("abc", "axyc"), [Some(0), None, Some(3)]);
        assert_eq!(near("ab", "xb"), [Some(0), Some(1)]);
    }

    #[test]
    fn a_place_in_a_text_is_followed_past_other_changes() {
        let (own, theirs) = ("one\ntwo\nthree\n", "zero\none\ntwo and\nthree\n");
        let mut drift = Drift::between(own, theirs);
        assert_eq!(drift.place(&(0..3)), Ok(5));
        assert_eq!(drift.place(&(8..13)), Ok(17));
        assert!(drift.place(&(5..6)).is_err());
        assert!(drift.place(&(0..14)).is_err());
        // "one" becomes "first" in both.
        drift.edited(&(0..3), 2, 2);
        assert_eq!(drift.place(&(10..15)), Ok(19));
        // At the end of what is there, after what somebody added.
        let drift = Drift::between("a\n", "a\nb\n");
        assert_eq!(drift.place(&(2..2)), Ok(4));
    }
}
