//! Whether what an edit would write is something Excel can hold.

use super::{CellContent, LARGEST, SMALLEST, coded, formula, reference, resolve::Resolver, syntax};
use crate::{Refusal, xml::writable};

const MAX_TEXT: usize = 32_767;
const MAX_FORMULA: usize = 8_192;

fn storable(text: &str) -> Result<(), Refusal> {
    if text.chars().all(writable) && !text.contains('\r') {
        Ok(())
    } else {
        Err(Refusal(
            "the new text holds a character the file can't store",
        ))
    }
}

pub(crate) fn check_value(content: &CellContent) -> Result<(), Refusal> {
    match content {
        CellContent::Number(n) if !n.is_finite() => Err(Refusal("the number isn't finite")),
        CellContent::Number(n) if *n != 0.0 && !(SMALLEST..=LARGEST).contains(&n.abs()) => {
            Err(Refusal("the number is outside what Excel holds"))
        }
        CellContent::Text(text) if text.encode_utf16().count() > MAX_TEXT => {
            Err(Refusal("the text is too long for a cell"))
        }
        CellContent::Formula(f) if f.len() > MAX_FORMULA => Err(Refusal("the formula is too long")),
        CellContent::Text(text) | CellContent::Formula(text) => storable(text),
        CellContent::Error(_) => Err(Refusal("an error value can't be written")),
        CellContent::Unreadable => Err(Refusal("an unread formula can't be written")),
        _ => Ok(()),
    }
}

/// A new formula must read cleanly and name only what the workbook has.
pub(crate) fn check_formula(resolver: &Resolver, sheet: usize, text: &str) -> Result<(), Refusal> {
    if coded(text) {
        let why = "the formula holds a sequence Excel would read as a character";
        return Err(Refusal(why));
    }
    let tokens = formula::tokens(text).ok_or(Refusal("the formula isn't valid"))?;
    syntax::check(&tokens)?;
    reference::check(&tokens)?;
    let unsupported = Refusal("the formula uses something this editor can't write");
    for item in formula::scan(&tokens).ok_or(unsupported)? {
        let known = |name: &String| resolver.sheet(name).is_some();
        match item {
            formula::Item::Area(area) => {
                let sheets = area.sheets.as_ref();
                let found = sheets.is_none_or(|(a, b)| known(a) && b.as_ref().is_none_or(known));
                if !found {
                    let why = "the formula names a sheet the workbook doesn't have";
                    return Err(Refusal(why));
                }
            }
            formula::Item::Name { sheet: named, name } => {
                let scope = named.as_ref().map_or(Some(sheet), |n| resolver.sheet(n));
                if !scope.is_some_and(|s| resolver.defines(s, &name)) {
                    let why = "the formula uses a name the workbook doesn't define";
                    return Err(Refusal(why));
                }
            }
            formula::Item::Table { .. } => return Err(unsupported),
            formula::Item::Call { .. } => {}
        }
    }
    Ok(())
}
