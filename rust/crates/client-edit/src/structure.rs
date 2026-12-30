//! Paragraphs, rows, columns, slides and sheets: what can be added, moved and deleted where
//! somebody is, and which step that is. Each of them moves the places of others, so send one
//! only when everything before it is saved, and show the version that it made before the next.

use aulora_api::documents::{
    Block, CellContent, Content, Edits, GridEdit, Paragraph, SheetEdit, SlideEdit, Word, WordEdit,
    Workbook,
};

use crate::look::{Spot, Table, letters};

/// Something that can be done here. Every one keeps the version before it in the history.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// For the ID of a button.
    pub key: &'static str,
    pub words: &'static str,
    pub edits: Edits,
}

const LONGEST_SHEET: usize = 31;
const SHEET_LETTERS: [char; 7] = ['[', ']', ':', '*', '?', '/', '\\'];

/// Where a paragraph stands, if it is in a table: the table, and how many rows and columns it
/// has, and the row and the column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stands {
    table: usize,
    size: (usize, usize),
    at: (usize, usize),
}

pub(crate) fn find(
    blocks: &[Block],
    wanted: usize,
    stands: Option<Stands>,
) -> Option<(&Paragraph, Option<Stands>)> {
    blocks.iter().find_map(|block| match block {
        Block::Paragraph(own) => (own.index == wanted).then_some((own, stands)),
        Block::Table(table) => {
            let width = |cells: &[aulora_api::documents::TableCell]| {
                cells.iter().map(|cell| cell.span as usize).sum::<usize>()
            };
            let wide = table.rows.iter().map(|row| width(&row.cells)).max();
            table.rows.iter().enumerate().find_map(|(row, own)| {
                own.cells.iter().enumerate().find_map(|(place, cell)| {
                    let stands = Stands {
                        table: table.index,
                        size: (table.rows.len(), wide.unwrap_or(0)),
                        at: (row, width(&own.cells[..place])),
                    };
                    find(&cell.blocks, wanted, Some(stands))
                })
            })
        }
        Block::Other => None,
    })
}

fn at_paragraph(word: &Word, wanted: usize) -> Vec<Offer> {
    let Some((own, stands)) = find(&word.blocks, wanted, None) else {
        return vec![];
    };
    let (paragraph, seen) = (own.index, own.text.clone());
    let offer = |key, words, edit| Offer {
        key,
        words,
        edits: Edits::Word(vec![edit]),
    };
    let mut all = vec![
        offer(
            "paragraph.add",
            "Add a paragraph below",
            WordEdit::SplitParagraph {
                paragraph,
                seen: seen.clone(),
                at: seen.chars().count(),
            },
        ),
        offer(
            "paragraph.join",
            "Join with the next one",
            WordEdit::JoinParagraphs {
                paragraph,
                seen: seen.clone(),
            },
        ),
        offer(
            "paragraph.remove",
            "Delete this paragraph",
            WordEdit::RemoveParagraph {
                paragraph,
                seen: seen.clone(),
            },
        ),
    ];
    let Some(Stands { table, size, at }) = stands else {
        all.push(offer(
            "table.add",
            "Add a table below",
            WordEdit::InsertTable {
                paragraph,
                seen,
                rows: 3,
                columns: 3,
            },
        ));
        return all;
    };
    all.push(offer(
        "row.add",
        "Add a row below",
        WordEdit::InsertRow {
            table,
            seen: size.0,
            row: at.0 + 1,
        },
    ));
    all.push(offer(
        "column.add",
        "Add a column to the right",
        WordEdit::InsertColumn {
            table,
            seen: size.1,
            column: at.1 + 1,
        },
    ));
    if size.0 > 1 {
        all.push(offer(
            "row.remove",
            "Delete this row",
            WordEdit::RemoveRow {
                table,
                seen: size.0,
                row: at.0,
            },
        ));
    }
    if size.1 > 1 {
        all.push(offer(
            "column.remove",
            "Delete this column",
            WordEdit::RemoveColumn {
                table,
                seen: size.1,
                column: at.1,
            },
        ));
    }
    all
}

/// Where somebody changes a line of a document or of a slide.
pub fn at_line(content: &Content, spot: Spot) -> Vec<Offer> {
    match (content, spot) {
        (Content::Word(word), Spot::Paragraph(paragraph)) => at_paragraph(word, paragraph),
        (
            Content::Deck(deck),
            Spot::Slide {
                slide,
                text,
                paragraph,
            },
        ) => {
            let shapes = deck.slides.get(slide).map(|slide| slide.shapes.as_slice());
            let shape = shapes
                .unwrap_or_default()
                .iter()
                .find(|shape| shape.text == Some(text));
            let Some(shape) = shape else { return vec![] };
            let Some(own) = shape.paragraphs.get(paragraph) else {
                return vec![];
            };
            let seen = own.text.clone();
            let add = Offer {
                key: "paragraph.add",
                words: "Add a paragraph below",
                edits: Edits::Deck(vec![SlideEdit::SplitParagraph {
                    slide,
                    text,
                    paragraph,
                    at: seen.chars().count(),
                    seen: seen.clone(),
                }]),
            };
            let join = (paragraph + 1 < shape.paragraphs.len()).then(|| Offer {
                key: "paragraph.join",
                words: "Join with the next one",
                edits: Edits::Deck(vec![SlideEdit::JoinParagraphs {
                    slide,
                    text,
                    paragraph,
                    seen,
                }]),
            });
            std::iter::once(add).chain(join).collect()
        }
        _ => vec![],
    }
}

/// What can be done with a slide, counted from zero.
pub fn at_slide(content: &Content, slide: usize) -> Vec<Offer> {
    let Content::Deck(deck) = content else {
        return vec![];
    };
    let Some(own) = deck.slides.get(slide) else {
        return vec![];
    };
    let (seen, last) = (deck.slides.len(), deck.slides.len() - 1);
    let offer = |key, words, edit| Offer {
        key,
        words,
        edits: Edits::Deck(vec![edit]),
    };
    let add = (!deck.layouts.is_empty()).then(|| {
        offer(
            "slide.add",
            "Add a slide after this one",
            SlideEdit::AddSlide {
                seen,
                at: slide + 1,
                layout: own.layout.unwrap_or(0),
            },
        )
    });
    let to = |to| SlideEdit::MoveSlide {
        seen,
        from: slide,
        to,
    };
    [
        add,
        Some(offer(
            "slide.copy",
            "Copy this slide",
            SlideEdit::DuplicateSlide { seen, slide },
        )),
        slide
            .checked_sub(1)
            .map(|before| offer("slide.earlier", "Move it one earlier", to(before))),
        (slide < last).then(|| offer("slide.later", "Move it one later", to(slide + 1))),
        (last > 0).then(|| {
            offer(
                "slide.remove",
                "Delete this slide",
                SlideEdit::RemoveSlide { seen, slide },
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What can be done with the row and the column of a cell, both counted from zero.
pub fn at_cell(content: &Content, table: &Table, (row, column): (usize, usize)) -> Vec<Offer> {
    let words = [
        ("row.above", "Add a row above"),
        ("row.below", "Add a row below"),
        ("row.remove", "Delete this row"),
        ("column.left", "Add a column to the left"),
        ("column.right", "Add a column to the right"),
        ("column.remove", "Delete this column"),
    ];
    let edits: [Edits; 6] = match content {
        Content::Workbook(_) => {
            let sheet = || table.name.clone();
            let rows = |row: usize| format!("{0}:{0}", row + 1);
            let columns = |column: usize| format!("{0}:{0}", letters(column));
            [
                SheetEdit::InsertRows {
                    sheet: sheet(),
                    rows: rows(row),
                },
                SheetEdit::InsertRows {
                    sheet: sheet(),
                    rows: rows(row + 1),
                },
                SheetEdit::RemoveRows {
                    sheet: sheet(),
                    rows: rows(row),
                },
                SheetEdit::InsertColumns {
                    sheet: sheet(),
                    columns: columns(column),
                },
                SheetEdit::InsertColumns {
                    sheet: sheet(),
                    columns: columns(column + 1),
                },
                SheetEdit::RemoveColumns {
                    sheet: sheet(),
                    columns: columns(column),
                },
            ]
            .map(|edit| Edits::Workbook(vec![edit]))
        }
        Content::Grid(_) => {
            let values = || vec![String::new(); table.columns.max(1)];
            [
                GridEdit::InsertRow {
                    row,
                    values: values(),
                },
                GridEdit::InsertRow {
                    row: row + 1,
                    values: values(),
                },
                GridEdit::RemoveRow { row },
                GridEdit::InsertColumn { column },
                GridEdit::InsertColumn { column: column + 1 },
                GridEdit::RemoveColumn { column },
            ]
            .map(|edit| Edits::Grid(vec![edit]))
        }
        _ => return vec![],
    };
    let all = words.into_iter().zip(edits);
    all.map(|((key, words), edits)| Offer { key, words, edits })
        .collect()
}

fn sheet_at(book: &Workbook, name: &str) -> Option<usize> {
    book.sheets.iter().position(|sheet| sheet.name == name)
}

/// What can be done with a sheet of a workbook as a whole. Only one that is seen can go, and
/// one has to stay.
pub fn at_sheet(content: &Content, name: &str) -> Vec<Offer> {
    let Content::Workbook(book) = content else {
        return vec![];
    };
    let Some(at) = sheet_at(book, name) else {
        return vec![];
    };
    let to = |to| SheetEdit::MoveSheet {
        sheet: name.to_owned(),
        to,
    };
    let seen = book.sheets.iter().filter(|sheet| !sheet.hidden).count();
    let gone = SheetEdit::RemoveSheet {
        sheet: name.to_owned(),
    };
    let offer = |key, words, edit| Offer {
        key,
        words,
        edits: Edits::Workbook(vec![edit]),
    };
    [
        at.checked_sub(1)
            .map(|before| offer("sheet.left", "Move the sheet to the left", to(before))),
        (at + 1 < book.sheets.len())
            .then(|| offer("sheet.right", "Move the sheet to the right", to(at + 1))),
        (seen > 1).then(|| offer("sheet.remove", "Delete this sheet", gone)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Why Excel takes no sheet with this name. `own` is the sheet that gets it, if there is one.
fn named(book: &Workbook, name: &str, own: Option<&str>) -> Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A sheet needs a name.");
    }
    // Excel counts as UTF-16 does.
    if name.encode_utf16().count() > LONGEST_SHEET {
        return Err("The name of a sheet can have 31 letters.");
    }
    if name.contains(SHEET_LETTERS) || name.starts_with('\'') || name.ends_with('\'') {
        return Err(
            "The name of a sheet can’t have any of [ ] : * ? / \\ in it, or begin or end with '.",
        );
    }
    if name.eq_ignore_ascii_case("history") {
        return Err("Excel keeps this name for itself. Choose another one.");
    }
    let same = |other: &str| other.to_lowercase() == name.to_lowercase();
    let mut others = book.sheets.iter().map(|sheet| sheet.name.as_str());
    if others.any(|other| Some(other) != own && same(other)) {
        return Err("There is a sheet with this name already.");
    }
    Ok(name.to_owned())
}

/// A new sheet behind the one called `after`.
///
/// # Errors
///
/// Words for the person.
pub fn add_sheet(content: &Content, after: &str, name: &str) -> Result<Edits, &'static str> {
    let Content::Workbook(book) = content else {
        return Err("Only a workbook has sheets.");
    };
    let at = sheet_at(book, after).map_or(book.sheets.len(), |at| at + 1);
    let name = named(book, name, None)?;
    Ok(Edits::Workbook(vec![SheetEdit::AddSheet { name, at }]))
}

/// Another name for a sheet. Nothing if it has that one.
///
/// # Errors
///
/// Words for the person.
pub fn rename_sheet(
    content: &Content,
    sheet: &str,
    name: &str,
) -> Result<Option<Edits>, &'static str> {
    let Content::Workbook(book) = content else {
        return Err("Only a workbook has sheets.");
    };
    let name = named(book, name, Some(sheet))?;
    Ok((name != sheet).then(|| {
        let sheet = sheet.to_owned();
        Edits::Workbook(vec![SheetEdit::RenameSheet { sheet, name }])
    }))
}

/// Why these steps can't be sent now, after those that aren't saved yet: one that moves the
/// places of others goes alone, because nobody has seen yet where things are after it.
pub fn waits(unsaved: Option<&Edits>, new: &Edits) -> Option<&'static str> {
    let unsaved = unsaved?;
    (is_structure(unsaved) || is_structure(new))
        .then_some("Wait a moment until your last change is saved.")
}

/// Whether these steps for a Google Sheet have a formula. That names cells by their places, so it only
/// means something in the version that somebody has read, or in one that is read again and says the
/// same. **For [`is_structure`] that isn't enough:** a column that goes takes along what is in it
/// further down, where nobody has looked. The server refuses that, and then only a person says it.
pub fn needs_version(edits: &Edits) -> bool {
    let is_formula = |step: &SheetEdit| {
        let content = match step {
            SheetEdit::Set { content, .. } => Some(content),
            _ => None,
        };
        matches!(content, Some(CellContent::Formula(_)))
    };
    match edits {
        Edits::Workbook(steps) => !is_structure(edits) && steps.iter().any(is_formula),
        _ => false,
    }
}

/// A step that moves the places of others.
pub fn is_structure(edits: &Edits) -> bool {
    match edits {
        Edits::Word(all) => all.iter().any(|edit| {
            !matches!(
                edit,
                WordEdit::Type { .. }
                    | WordEdit::FormatText { .. }
                    | WordEdit::Link { .. }
                    | WordEdit::FormatParagraph { .. }
            )
        }),
        Edits::Workbook(all) => all.iter().any(|edit| {
            !matches!(
                edit,
                SheetEdit::Set { .. }
                    | SheetEdit::FormatCells { .. }
                    | SheetEdit::SetColumnWidth { .. }
                    | SheetEdit::SetRowHeight { .. }
            )
        }),
        Edits::Deck(all) => all.iter().any(|edit| {
            !matches!(
                edit,
                SlideEdit::Type { .. }
                    | SlideEdit::FormatText { .. }
                    | SlideEdit::FormatParagraph { .. }
                    | SlideEdit::PlaceShape { .. }
                    | SlideEdit::StyleShape { .. }
            )
        }),
        Edits::Grid(all) => all.iter().any(|edit| !matches!(edit, GridEdit::Set { .. })),
        Edits::Pdf(_) | Edits::Picture(_) | Edits::Text(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::tables;
    use crate::region::Region;
    use aulora_api::documents::{Deck, Grid, Layout, Sheet, Slide, TableCell, TableRow};

    fn paragraph(index: usize, text: &str) -> Block {
        Block::Paragraph(Paragraph {
            index,
            text: text.into(),
            locked: vec![],
            runs: vec![],
            links: vec![],
            style: None,
            align: None,
            list: None,
        })
    }

    fn cell(span: u32, block: Block) -> TableCell {
        TableCell {
            span,
            continues: false,
            blocks: vec![block],
        }
    }

    fn keys(all: &[Offer]) -> Vec<&'static str> {
        all.iter().map(|offer| offer.key).collect()
    }

    fn edits(all: Vec<Offer>, key: &str) -> Edits {
        let found = all.into_iter().find(|offer| offer.key == key);
        found.expect("it is offered").edits
    }

    #[test]
    fn a_paragraph_knows_the_row_and_the_column_that_it_stands_in() {
        let rows = vec![
            TableRow {
                cells: vec![cell(2, paragraph(1, "both")), cell(1, paragraph(2, "c"))],
            },
            TableRow {
                cells: vec![
                    cell(1, paragraph(3, "a")),
                    cell(1, paragraph(4, "b")),
                    cell(1, paragraph(5, "c")),
                ],
            },
        ];
        let table = aulora_api::documents::Table { index: 0, rows };
        let content = Content::Word(Word {
            styles: vec![],
            blocks: vec![paragraph(0, "öne"), Block::Table(table)],
        });
        // The end counts letters, and not bytes.
        let add = edits(at_line(&content, Spot::Paragraph(0)), "paragraph.add");
        let split = WordEdit::SplitParagraph {
            paragraph: 0,
            seen: "öne".into(),
            at: 3,
        };
        assert_eq!(add, Edits::Word(vec![split]));
        // Behind a cell that takes two columns.
        let gone = edits(at_line(&content, Spot::Paragraph(2)), "column.remove");
        let remove = WordEdit::RemoveColumn {
            table: 0,
            seen: 3,
            column: 2,
        };
        assert_eq!(gone, Edits::Word(vec![remove]));
        let below = edits(at_line(&content, Spot::Paragraph(4)), "row.add");
        let insert = WordEdit::InsertRow {
            table: 0,
            seen: 2,
            row: 2,
        };
        assert_eq!(below, Edits::Word(vec![insert]));
        assert!(at_line(&content, Spot::Paragraph(9)).is_empty());
    }

    #[test]
    fn the_only_slide_stays_and_the_ends_go_no_further() {
        let slide = Slide {
            hidden: false,
            layout: Some(1),
            notes: false,
            background: None,
            shapes: vec![],
        };
        let deck = |count| {
            Content::Deck(Deck {
                layouts: vec![Layout { name: "A".into() }, Layout { name: "B".into() }],
                slides: vec![slide.clone(); count],
                ..Deck::default()
            })
        };
        assert_eq!(keys(&at_slide(&deck(1), 0)), ["slide.add", "slide.copy"]);
        let last = at_slide(&deck(3), 2);
        let wanted = ["slide.add", "slide.copy", "slide.earlier", "slide.remove"];
        assert_eq!(keys(&last), wanted);
        let add = SlideEdit::AddSlide {
            seen: 3,
            at: 3,
            layout: 1,
        };
        assert_eq!(edits(last, "slide.add"), Edits::Deck(vec![add]));
        assert!(at_slide(&deck(3), 3).is_empty());
    }

    fn book(names: &[&str]) -> Content {
        let sheet = |name: &&str| Sheet {
            name: (*name).to_owned(),
            hidden: false,
            cells: true,
            columns: vec![],
            rows: vec![],
            merged: vec![],
            frozen: (0, 0),
        };
        Content::Workbook(Workbook {
            sheets: names.iter().map(sheet).collect(),
            ..Workbook::default()
        })
    }

    #[test]
    fn rows_and_columns_are_named_as_excel_does() {
        let content = book(&["Costs"]);
        let table = tables(&content, Region::default()).remove(0);
        let all = at_cell(&content, &table, (4, 27));
        let wanted = SheetEdit::InsertRows {
            sheet: "Costs".into(),
            rows: "6:6".into(),
        };
        assert_eq!(
            edits(all.clone(), "row.below"),
            Edits::Workbook(vec![wanted])
        );
        let wanted = SheetEdit::RemoveColumns {
            sheet: "Costs".into(),
            columns: "AB:AB".into(),
        };
        let gone = edits(all, "column.remove");
        assert_eq!(gone, Edits::Workbook(vec![wanted]));
        let grid = Content::Grid(Grid {
            rows: vec![vec!["a".into(), "b".into()]],
        });
        let table = tables(&grid, Region::default()).remove(0);
        let wanted = GridEdit::InsertRow {
            row: 1,
            values: vec![String::new(); 2],
        };
        let below = edits(at_cell(&grid, &table, (0, 0)), "row.below");
        assert_eq!(below, Edits::Grid(vec![wanted]));
    }

    #[test]
    fn a_sheet_gets_only_a_name_that_excel_takes() {
        let content = book(&["Costs", "Plan"]);
        let named = |name| rename_sheet(&content, "Costs", name);
        let long = "x".repeat(32);
        for bad in ["", "  ", "PLAN", "a/b", "’x'", "History", long.as_str()] {
            assert!(named(bad).is_err(), "{bad}");
        }
        assert_eq!(named("Costs"), Ok(None));
        // Only another size of its letters.
        assert!(named("COSTS").unwrap().is_some());
        let added = add_sheet(&content, "Costs", " New ").unwrap();
        let wanted = SheetEdit::AddSheet {
            name: "New".into(),
            at: 1,
        };
        assert_eq!(added, Edits::Workbook(vec![wanted]));
        assert_eq!(
            keys(&at_sheet(&content, "Costs")),
            ["sheet.right", "sheet.remove"]
        );
        assert!(at_sheet(&book(&["Costs"]), "Costs").is_empty());
    }

    #[test]
    fn what_moves_the_places_of_others_is_known() {
        let content = book(&["Costs", "Plan"]);
        let table = tables(&content, Region::default()).remove(0);
        for offer in at_cell(&content, &table, (0, 0)) {
            assert!(is_structure(&offer.edits), "{}", offer.key);
        }
        let set = GridEdit::Set {
            row: 0,
            column: 0,
            seen: String::new(),
            value: "a".into(),
        };
        let set = Edits::Grid(vec![set]);
        assert!(!is_structure(&set));
        // One after another, but any number of plain ones together.
        let moves = Edits::Grid(vec![GridEdit::RemoveRow { row: 0 }]);
        assert_eq!(waits(None, &moves), None);
        assert_eq!(waits(Some(&set), &set), None);
        assert!(waits(Some(&set), &moves).is_some() && waits(Some(&moves), &set).is_some());
    }
}
