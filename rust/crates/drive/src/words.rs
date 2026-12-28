//! What is said about files, and what someone typed, in plain words.

use aulora_api::{
    Code, Failure,
    documents::{CellContent, Edits, GridEdit, Mark, SheetEdit, SlideEdit, WordEdit},
};

const GONE: &str = "This file is gone, or you can’t see it any more.";

/// Why something isn't there, for the person.
pub fn refusal(why: &Failure) -> String {
    match why.code {
        // The two are never told apart.
        Code::NotFound | Code::Denied => GONE.into(),
        _ => why.message.clone(),
    }
}

/// The words in these steps, in the order in which they were typed, for copying when they
/// can't be saved any more. Nothing of what was in the file before is in them.
pub fn typed(edits: &Edits) -> String {
    let words: Vec<String> = match edits {
        Edits::Word(all) => all
            .iter()
            .filter_map(|edit| match edit {
                WordEdit::Type { new, .. } => Some(new.clone()),
                _ => None,
            })
            .collect(),
        Edits::Workbook(all) => all
            .iter()
            .filter_map(|edit| match edit {
                SheetEdit::Set { content, .. } => cell(content),
                _ => None,
            })
            .collect(),
        Edits::Deck(all) => all
            .iter()
            .filter_map(|edit| match edit {
                SlideEdit::Type { new, .. } => Some(new.clone()),
                _ => None,
            })
            .collect(),
        Edits::Pdf(all) => all
            .iter()
            .filter_map(|mark| match mark {
                Mark::Comment { text, .. } => Some(text.clone()),
                Mark::Highlight { note, .. } | Mark::Ink { note, .. } => note.clone(),
                // Somebody else can have written that.
                Mark::Remove { .. } => None,
            })
            .collect(),
        Edits::Picture(_) => vec![],
        Edits::Text(all) => return all.iter().map(|edit| edit.new.as_str()).collect(),
        Edits::Grid(all) => all
            .iter()
            .filter_map(|edit| match edit {
                GridEdit::Set { value, .. } => Some(value.clone()),
                GridEdit::InsertRow { values, .. } => Some(values.join("\t")),
                _ => None,
            })
            .collect(),
    };
    let words: Vec<String> = words.into_iter().filter(|it| !it.is_empty()).collect();
    words.join("\n")
}

fn cell(content: &CellContent) -> Option<String> {
    match content {
        CellContent::Number(number) => Some(number.to_string()),
        CellContent::Text(text) => Some(text.clone()),
        CellContent::Bool(is) => Some(if *is { "TRUE" } else { "FALSE" }.to_owned()),
        CellContent::Formula(formula) => Some(format!("={formula}")),
        CellContent::Empty | CellContent::Unreadable | CellContent::Error(_) => None,
    }
}
