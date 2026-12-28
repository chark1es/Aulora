//! Works out formulas that have no stored result, so that a client can show one
//! before the file is saved. **It never guesses:** where programs differ, a
//! function isn't known or a value depends on the time, the outcome is that the
//! result can't be told, and why. Nothing here is written to the file.

mod dates;
mod engine;
mod lookup;
mod math;
mod ops;
mod parse;
mod rules;
mod stats;
mod text;
mod value;

use super::{
    CellContent, address,
    book::{self, Book},
};
use crate::{
    Refusal,
    parts::Parts,
    xml::{Ns, Xml},
};
use engine::Engine;
use serde::Serialize;
use value::{Unknown, Value};

/// Which formulas to work out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Those without a stored result, taking the others' results as they are.
    Missing,
    /// All of them, stored or not. A stored result is used only where one can't
    /// be told.
    All,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", content = "is", rename_all = "snake_case")]
pub enum Outcome {
    Value(CellContent),
    /// Why it can't be told, for a person to read.
    Unknown(&'static str),
}

/// What one formula gives.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Calculated {
    pub sheet: String,
    pub cell: String,
    pub outcome: Outcome,
    /// The rules of Excel's behind the outcome that LibreOffice doesn't follow,
    /// so that it may show something else. Each is documented by Microsoft.
    pub differs: Vec<&'static str>,
}

/// Whether days are counted from 1904. Read otherwise, all dates would be four years out.
pub(crate) fn from_1904(parts: &Parts, main: usize) -> Result<bool, Refusal> {
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    let mut all = xml.descendants(0);
    Ok(all.any(|n| {
        let set = xml.attribute(n, "date1904");
        xml.is(n, Ns::Sheet, "workbookPr") && !matches!(set, None | Some("0" | "false"))
    }))
}

fn outcome(found: Result<Value, Unknown>) -> Outcome {
    Outcome::Value(match found {
        Ok(Value::Blank) => CellContent::Number(0.0),
        Ok(Value::Number(number)) => CellContent::Number(number),
        Ok(Value::Text(text)) => CellContent::Text(text),
        Ok(Value::Bool(on)) => CellContent::Bool(on),
        Ok(Value::Fault(fault)) => CellContent::Error(fault.name().to_owned()),
        Err(Unknown(why)) => return Outcome::Unknown(why),
    })
}

pub(crate) fn calculate(
    parts: &Parts,
    main: usize,
    scope: Scope,
) -> Result<Vec<Calculated>, Refusal> {
    let book = Book::load(parts, main)?;
    let around = book::around(parts, &book)?;
    let grids = book::grids(parts, &book)?;
    let grids: Vec<_> = grids.iter().map(|g| g.as_ref().map(|g| &g.1)).collect();
    let old = from_1904(parts, main)?;
    let limit = parts.limits.steps;
    let mut engine = Engine::new(&book, &around.tables, &grids, scope, (old, limit))?;
    let mut found = Vec::new();
    for (sheet, grid) in grids.iter().enumerate() {
        for cell in grid.iter().flat_map(|g| &g.cells) {
            let stored = cell.value.is_some() && scope == Scope::Missing;
            if cell.formula.is_none() || stored {
                continue;
            }
            let at = (sheet, cell.row, cell.col);
            let outcome = outcome(engine.settle(at));
            found.push(Calculated {
                sheet: book.sheets[sheet].name.clone(),
                cell: address::name(cell.row, cell.col),
                outcome,
                differs: engine.differs(at),
            });
        }
    }
    Ok(found)
}
