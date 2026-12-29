//! Word documents: paragraphs and tables, and how they look.
use super::super::super::edit::Refusal;
use super::{LOOK, LOST, PARAGRAPH, Part, follow, look, moved, open, tree::Followed};
use aulora_documents::{
    Block, Edit, Format as Office, ParagraphModel, TextFormat, TextLink, WordEdit, WordModel,
};
use std::ops::Range;

const TABLE: &str = "somebody changed that table";
const LINK: &str = "somebody changed that link too";

fn parts(blocks: &[Block]) -> Vec<Part> {
    let each = blocks.iter().map(|block| match block {
        Block::Paragraph(own) => Part::Paragraph(own.index, own.text.clone()),
        Block::Table(own) => {
            let rows = own.rows.iter().map(|row| {
                let cells = row.cells.iter().map(|cell| parts(&cell.blocks));
                cells.collect()
            });
            Part::Table(own.index, rows.collect())
        }
        Block::Other => Part::Other,
    });
    each.collect()
}

/// The paragraph with this number.
fn numbered(blocks: &[Block], index: usize) -> Option<&ParagraphModel> {
    blocks.iter().find_map(|block| match block {
        Block::Paragraph(own) => (own.index == index).then_some(own),
        Block::Table(own) => {
            let mut cells = own.rows.iter().flat_map(|row| &row.cells);
            cells.find_map(|cell| numbered(&cell.blocks, index))
        }
        Block::Other => None,
    })
}

struct Texts {
    own: WordModel,
    theirs: WordModel,
    found: Followed,
}

impl Texts {
    fn read(own: &[u8], theirs: &[u8]) -> Result<Self, Refusal> {
        let read = |bytes: &[u8]| Ok::<_, Refusal>(open(Office::Docx, bytes)?.word()?);
        let (own, theirs) = (read(own)?, read(theirs)?);
        let found = follow(&parts(&own.blocks), &parts(&theirs.blocks));
        Ok(Self { own, theirs, found })
    }

    fn place(&self, at: usize) -> Result<usize, Refusal> {
        let found = self.found.paragraphs.get(&at).copied();
        found.map_or_else(|| moved(PARAGRAPH), Ok)
    }

    /// The paragraph as it was seen, and as it is.
    fn both(&self, at: usize) -> Result<(&ParagraphModel, &ParagraphModel), Refusal> {
        let own = numbered(&self.own.blocks, at);
        let theirs = numbered(&self.theirs.blocks, self.place(at)?);
        own.zip(theirs).map_or_else(|| moved(PARAGRAPH), Ok)
    }

    /// Letters that are typed over go with their look and their link.
    fn typed(&self, at: usize, range: &Range<usize>) -> Result<(), Refusal> {
        let (own, theirs) = self.both(at)?;
        if range.is_empty() {
            return Ok(());
        }
        let all = (&TextFormat::default(), true);
        if look(&own.runs, range, all) != look(&theirs.runs, range, all) {
            return moved(LOOK);
        }
        if touched(own, range) != touched(theirs, range) {
            return moved(LINK);
        }
        Ok(())
    }

    fn change(&self, change: &mut WordEdit) -> Result<(), Refusal> {
        match change {
            WordEdit::FormatText {
                paragraph,
                start,
                end,
                format,
                clear,
                ..
            } => {
                let (own, theirs) = self.both(*paragraph)?;
                let (range, set) = (*start..*end, (&*format, *clear));
                if look(&own.runs, &range, set) != look(&theirs.runs, &range, set) {
                    return moved(LOOK);
                }
                *paragraph = self.place(*paragraph)?;
            }
            WordEdit::Link {
                paragraph,
                start,
                end,
                target,
                ..
            } => {
                let (own, theirs) = self.both(*paragraph)?;
                linked(own, theirs, &(*start..*end), target)?;
                *paragraph = self.place(*paragraph)?;
            }
            WordEdit::FormatParagraph {
                paragraph,
                style,
                align,
                list,
                no_list,
                ..
            } => {
                let (own, theirs) = self.both(*paragraph)?;
                let same = (style.is_none() || own.style == theirs.style)
                    && (align.is_none() || own.align == theirs.align)
                    && (list.is_none() && !*no_list || own.list == theirs.list);
                if !same {
                    return moved(LOOK);
                }
                *paragraph = self.place(*paragraph)?;
            }
            WordEdit::JoinParagraphs { paragraph, .. } => {
                let there = self.place(*paragraph)?;
                if self.place(*paragraph + 1)? != there + 1 {
                    return moved(PARAGRAPH);
                }
                // Its look goes, and its text stays.
                let (own, theirs) = self.both(*paragraph + 1)?;
                let look = |own: &ParagraphModel| (own.style.clone(), own.align, own.list);
                if look(own) != look(theirs) {
                    return moved(LOST);
                }
                *paragraph = there;
            }
            // What a removed one takes with it is compared after this.
            WordEdit::SplitParagraph { paragraph, .. }
            | WordEdit::RemoveParagraph { paragraph, .. }
            | WordEdit::InsertTable { paragraph, .. } => *paragraph = self.place(*paragraph)?,
            WordEdit::InsertRow { table, .. }
            | WordEdit::RemoveRow { table, .. }
            | WordEdit::InsertColumn { table, .. }
            | WordEdit::RemoveColumn { table, .. } => {
                let found = self.found.tables.get(&*table).copied();
                *table = found.map_or_else(|| moved(TABLE), Ok)?;
            }
        }
        Ok(())
    }
}

/// The links that have some of these letters, whole.
fn touched(of: &ParagraphModel, range: &Range<usize>) -> Vec<TextLink> {
    let links = of.links.iter();
    let links = links.filter(|link| link.start < range.end && range.start < link.end);
    links.cloned().collect()
}

/// Whether the links that this would change lead where they did. It changes the whole of each,
/// and the look of the text with it.
fn linked(
    own: &ParagraphModel,
    theirs: &ParagraphModel,
    range: &Range<usize>,
    target: &str,
) -> Result<(), Refusal> {
    let links = touched(own, range);
    if links != touched(theirs, range) {
        return moved(LINK);
    }
    // Another address for a link leaves its look alone.
    if !links.is_empty() && !target.is_empty() {
        return Ok(());
    }
    let ends = links.iter().map(|link| (link.start, link.end));
    let whole = ends.fold(range.clone(), |all, (start, end)| {
        all.start.min(start)..all.end.max(end)
    });
    let set = TextFormat {
        underline: Some(true),
        color: Some(String::new()),
        ..TextFormat::default()
    };
    if look(&own.runs, &whole, (&set, false)) != look(&theirs.runs, &whole, (&set, false)) {
        return moved(LOOK);
    }
    Ok(())
}

pub(super) fn fit(own: &[u8], theirs: &[u8], edits: &[Edit]) -> Result<Vec<Edit>, Refusal> {
    let texts = Texts::read(own, theirs)?;
    let each = edits.iter().map(|edit| {
        let mut edit = edit.clone();
        match &mut edit {
            Edit::Word { paragraph, change } => {
                texts.typed(*paragraph, &(change.start..change.end))?;
                *paragraph = texts.place(*paragraph)?;
            }
            Edit::WordStructure(change) => texts.change(change)?,
            _ => return moved(PARAGRAPH),
        }
        Ok(edit)
    });
    each.collect()
}
