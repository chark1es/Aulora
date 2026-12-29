//! What somebody did, in plain words. Steps that didn't get to the server are shown with these,
//! beside the file as it is now, so that nobody loses a change without knowing it.

use aulora_api::documents::{
    CellContent, Edits, GridEdit, Mark, PictureEdit, SheetEdit, SlideEdit, WordEdit,
};

fn said(new: &str) -> String {
    if new.is_empty() {
        "You deleted some text".to_owned()
    } else {
        format!("You wrote “{new}”")
    }
}

fn held(content: &CellContent) -> String {
    match content {
        CellContent::Empty | CellContent::Unreadable => String::new(),
        CellContent::Number(number) => number.to_string(),
        CellContent::Text(text) | CellContent::Error(text) => text.clone(),
        CellContent::Bool(is) => if *is { "TRUE" } else { "FALSE" }.to_owned(),
        CellContent::Formula(formula) => format!("={formula}"),
    }
}

fn into_cell(cell: &str, new: &str) -> String {
    if new.is_empty() {
        format!("You emptied {cell}")
    } else {
        format!("You wrote “{new}” into {cell}")
    }
}

fn word(edit: &WordEdit) -> String {
    match edit {
        WordEdit::Type { new, .. } => said(new),
        WordEdit::FormatText { .. } => "You changed how some text looks".into(),
        WordEdit::Link { target, .. } if target.is_empty() => "You took a link away".into(),
        WordEdit::Link { target, .. } => format!("You let some text lead to {target}"),
        WordEdit::FormatParagraph { .. } => "You changed how a paragraph looks".into(),
        WordEdit::SplitParagraph { .. } => "You began a new paragraph".into(),
        WordEdit::JoinParagraphs { .. } => "You joined two paragraphs".into(),
        WordEdit::RemoveParagraph { seen, .. } => format!("You deleted the paragraph “{seen}”"),
        WordEdit::InsertTable { rows, columns, .. } => {
            format!("You added a table with {rows} rows and {columns} columns")
        }
        WordEdit::InsertRow { row, .. } => format!("You added row {} to a table", row + 1),
        WordEdit::RemoveRow { row, .. } => format!("You deleted row {} of a table", row + 1),
        WordEdit::InsertColumn { column, .. } => {
            format!("You added column {} to a table", column + 1)
        }
        WordEdit::RemoveColumn { column, .. } => {
            format!("You deleted column {} of a table", column + 1)
        }
    }
}

fn sheet(edit: &SheetEdit) -> String {
    match edit {
        SheetEdit::Set { cell, content, .. } => into_cell(cell, &held(content)),
        SheetEdit::FormatCells { range, .. } => format!("You changed how {range} looks"),
        SheetEdit::SetColumnWidth { columns, .. } => {
            format!("You changed the width of columns {columns}")
        }
        SheetEdit::SetRowHeight { rows, .. } => format!("You changed the height of rows {rows}"),
        SheetEdit::InsertRows { sheet, rows } => format!("You added rows {rows} in {sheet}"),
        SheetEdit::RemoveRows { sheet, rows } => format!("You deleted rows {rows} of {sheet}"),
        SheetEdit::InsertColumns { sheet, columns } => {
            format!("You added columns {columns} in {sheet}")
        }
        SheetEdit::RemoveColumns { sheet, columns } => {
            format!("You deleted columns {columns} of {sheet}")
        }
        SheetEdit::MergeCells { range, .. } => format!("You joined the cells {range}"),
        SheetEdit::UnmergeCells { range, .. } => format!("You separated the cells {range}"),
        SheetEdit::AddSheet { name, .. } => format!("You added the sheet {name}"),
        SheetEdit::RenameSheet { sheet, name } => {
            format!("You renamed the sheet {sheet} to {name}")
        }
        SheetEdit::MoveSheet { sheet, .. } => format!("You moved the sheet {sheet}"),
        SheetEdit::RemoveSheet { sheet } => format!("You deleted the sheet {sheet}"),
    }
}

fn slide(edit: &SlideEdit) -> String {
    match edit {
        SlideEdit::Type { new, .. } => said(new),
        SlideEdit::MoveSlide { from, to, .. } => {
            format!("You moved slide {} to place {}", from + 1, to + 1)
        }
        SlideEdit::AddSlide { at, .. } => format!("You added a slide as number {}", at + 1),
        SlideEdit::DuplicateSlide { slide, .. } => format!("You copied slide {}", slide + 1),
        SlideEdit::RemoveSlide { slide, .. } => format!("You deleted slide {}", slide + 1),
        SlideEdit::PlaceShape { slide, .. } => {
            format!("You moved something on slide {}", slide + 1)
        }
        SlideEdit::StyleShape { slide, .. } => {
            format!("You changed how something on slide {} looks", slide + 1)
        }
        SlideEdit::FormatText { slide, .. } | SlideEdit::FormatParagraph { slide, .. } => {
            format!("You changed how text on slide {} looks", slide + 1)
        }
        SlideEdit::SplitParagraph { slide, .. } => {
            format!("You began a new paragraph on slide {}", slide + 1)
        }
        SlideEdit::JoinParagraphs { slide, .. } => {
            format!("You joined two paragraphs on slide {}", slide + 1)
        }
    }
}

fn mark(mark: &Mark) -> String {
    let with = |note: &Option<String>| match note {
        Some(note) => format!(" and wrote “{note}”"),
        None => String::new(),
    };
    match mark {
        Mark::Highlight { page, note, .. } => {
            format!("You highlighted text on page {}{}", page + 1, with(note))
        }
        Mark::Ink { page, note, .. } => format!("You drew on page {}{}", page + 1, with(note)),
        Mark::Comment { page, text, .. } => {
            format!("You commented on page {}: “{text}”", page + 1)
        }
        Mark::Remove { page, text, .. } => match text.as_deref().map(str::trim) {
            Some(text) if !text.is_empty() => {
                format!("You removed “{text}” from page {}", page + 1)
            }
            _ => format!("You removed a mark from page {}", page + 1),
        },
    }
}

fn picture(edit: &PictureEdit) -> String {
    match edit {
        PictureEdit::RotateRight => "You turned the picture to the right".into(),
        PictureEdit::RotateLeft => "You turned the picture to the left".into(),
        PictureEdit::Crop { width, height, .. } => {
            format!("You kept a part of the picture, {width} by {height} pixels")
        }
    }
}

fn grid(edit: &GridEdit) -> String {
    match edit {
        GridEdit::Set {
            row, column, value, ..
        } => into_cell(&crate::look::name_of(*row, *column), value),
        GridEdit::InsertRow { row, .. } => format!("You added row {}", row + 1),
        GridEdit::RemoveRow { row } => format!("You deleted row {}", row + 1),
        GridEdit::InsertColumn { column } => {
            format!("You added column {}", crate::look::letters(*column))
        }
        GridEdit::RemoveColumn { column } => {
            format!("You deleted column {}", crate::look::letters(*column))
        }
    }
}

/// One line for each step, in the order in which they were made.
pub fn did(edits: &Edits) -> Vec<String> {
    match edits {
        Edits::Word(all) => all.iter().map(word).collect(),
        Edits::Workbook(all) => all.iter().map(sheet).collect(),
        Edits::Deck(all) => all.iter().map(slide).collect(),
        Edits::Pdf(all) => all.iter().map(mark).collect(),
        Edits::Picture(all) => all.iter().map(picture).collect(),
        Edits::Text(all) => all.iter().map(|edit| said(&edit.new)).collect(),
        Edits::Grid(all) => all.iter().map(grid).collect(),
    }
}

/// Whether these steps mean the same in a newer version, so that somebody who has looked at it
/// can have them made there. A part of a picture is a part of that picture only.
pub fn fits_anywhere(edits: &Edits) -> bool {
    match edits {
        Edits::Picture(all) => {
            let turns = |edit: &PictureEdit| !matches!(edit, PictureEdit::Crop { .. });
            all.iter().all(turns)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_is_named() {
        let edits = Edits::Workbook(vec![
            SheetEdit::Set {
                sheet: "Costs".into(),
                cell: "B2".into(),
                seen: CellContent::Empty,
                content: CellContent::Number(7.5),
                number: None,
            },
            SheetEdit::RemoveRows {
                sheet: "Costs".into(),
                rows: "3:4".into(),
            },
        ]);
        let words = ["You wrote “7.5” into B2", "You deleted rows 3:4 of Costs"];
        assert_eq!(did(&edits), words);
        let emptied = GridEdit::Set {
            row: 1,
            column: 27,
            seen: "x".into(),
            value: String::new(),
        };
        assert_eq!(did(&Edits::Grid(vec![emptied])), ["You emptied AB2"]);
    }

    #[test]
    fn a_turn_fits_another_picture_and_a_part_does_not() {
        let part = PictureEdit::Crop {
            left: 1,
            top: 1,
            width: 2,
            height: 2,
        };
        let turn = PictureEdit::RotateLeft;
        assert!(fits_anywhere(&Edits::Picture(vec![turn, turn])));
        assert!(!fits_anywhere(&Edits::Picture(vec![turn, part])));
        assert!(!fits_anywhere(&Edits::Text(vec![])));
    }
}
