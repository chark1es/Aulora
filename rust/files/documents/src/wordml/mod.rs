//! A Word document as blocks, with the formatting a client shows and changes,
//! and the edits that change its structure: one at a time, each checked against
//! what the model says must come of it.

mod edit;
mod lists;
mod model;
mod props;
mod runs;
mod tables;

pub use model::{
    Align, Block, CellModel, ListItem, ListKind, ParagraphModel, RowModel, Style, TableModel,
    TextFormat, TextLink, TextRun, WordModel,
};

pub(crate) use edit::{gone, plan};
pub(crate) use model::read;

use serde::{Deserialize, Serialize};

/// A change to a document's structure or look. Paragraphs and tables are named
/// by their place in document order, those in tables included, and what the
/// caller saw there is checked first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum WordEdit {
    /// Set what `format` states for part of a paragraph's text.
    FormatText {
        paragraph: usize,
        seen: String,
        start: usize,
        end: usize,
        format: TextFormat,
        /// First take away what the text's runs set themselves, so that it looks
        /// as its style says.
        #[serde(default)]
        clear: bool,
    },
    /// Let part of a paragraph's text lead to an address: `https`, `http` or `mailto`. One link in
    /// which that part is gets the new address as a whole. "" takes away every link that the part
    /// touches, also as a whole.
    Link {
        paragraph: usize,
        seen: String,
        start: usize,
        end: usize,
        target: String,
    },
    /// Set what is stated and leave the rest.
    FormatParagraph {
        paragraph: usize,
        seen: String,
        /// A paragraph style's ID; "" goes back to the default style.
        #[serde(default)]
        style: Option<String>,
        #[serde(default)]
        align: Option<Align>,
        /// Put the paragraph in a list of this kind, at a level from 0 to 8.
        #[serde(default)]
        list: Option<ListItem>,
        /// Take the paragraph out of its list.
        #[serde(default)]
        no_list: bool,
    },
    /// End the paragraph at `at`; what follows becomes a new one like it.
    SplitParagraph {
        paragraph: usize,
        seen: String,
        at: usize,
    },
    /// Put the next paragraph's content at the end of this one.
    JoinParagraphs {
        paragraph: usize,
        seen: String,
    },
    RemoveParagraph {
        paragraph: usize,
        seen: String,
    },
    /// Add an empty table after a paragraph.
    InsertTable {
        paragraph: usize,
        seen: String,
        rows: usize,
        columns: usize,
    },
    /// Add an empty row in front of row `row`, or after the last.
    InsertRow {
        table: usize,
        /// The rows the table had.
        seen: usize,
        row: usize,
    },
    RemoveRow {
        table: usize,
        seen: usize,
        row: usize,
    },
    /// Add an empty column in front of column `column`, or after the last.
    InsertColumn {
        table: usize,
        /// The columns the table had.
        seen: usize,
        column: usize,
    },
    RemoveColumn {
        table: usize,
        seen: usize,
        column: usize,
    },
}
