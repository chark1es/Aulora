//! The form of a workbook, as opposed to what its cells hold: sheets, rows,
//! columns, merged cells and formats, and the edits that change them: one at a
//! time, each checked against what the model says must come of it.

mod beside;
mod book;
mod layout;
mod loss;
mod model;
mod plan;
mod shift;
mod styles;

pub use model::{BookModel, CellFormat, ColumnModel, Horizontal, RowModel, SheetModel};

pub(crate) use loss::loses;
pub(crate) use model::read;
pub(crate) use plan::{Shape, plan};

use serde::{Deserialize, Serialize};

/// A change to a workbook's form. Sheets are named, and ranges and rows and
/// columns are written as Excel writes them: `B2:C5`, `3:4`, `B:D`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum SheetEdit {
    /// Set what the format states for every cell of a range, blank ones too.
    FormatCells {
        sheet: String,
        range: String,
        format: CellFormat,
    },
    /// In characters of the default font; None goes back to the default.
    SetColumnWidth {
        sheet: String,
        columns: String,
        width: Option<f64>,
    },
    /// In points; None fits the row to what it holds.
    SetRowHeight {
        sheet: String,
        rows: String,
        height: Option<f64>,
    },
    /// Add as many empty rows as `rows` names in front of its first.
    InsertRows {
        sheet: String,
        rows: String,
    },
    RemoveRows {
        sheet: String,
        rows: String,
    },
    InsertColumns {
        sheet: String,
        columns: String,
    },
    RemoveColumns {
        sheet: String,
        columns: String,
    },
    /// Show a range as one cell. Only its first may hold something.
    MergeCells {
        sheet: String,
        range: String,
    },
    /// Take apart the merged cells that lie in a range.
    UnmergeCells {
        sheet: String,
        range: String,
    },
    /// Add an empty sheet as number `at`, from zero.
    AddSheet {
        name: String,
        at: usize,
    },
    RenameSheet {
        sheet: String,
        name: String,
    },
    /// Take a sheet out and put it back as number `to`.
    MoveSheet {
        sheet: String,
        to: usize,
    },
    /// Take away a sheet that nothing else in the workbook names.
    RemoveSheet {
        sheet: String,
    },
}
