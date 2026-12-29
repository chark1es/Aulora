//! What a new formula would read. Whoever writes one for an older version names places in it, and
//! those can be elsewhere by now.

use super::{
    address::Rect,
    book::{self, Book},
    resolve::Resolver,
};
use crate::{Refusal, parts::Parts};

/// Two that are equal, for two versions, read the same places by the same names. Whether those
/// places still hold the same rows and columns is another question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reads {
    /// The sheets, by name. All of them if it can't be told.
    pub sheets: Vec<String>,
    /// The cells. If they can't be told, what all names and tables stand for.
    places: Vec<String>,
}

/// For each sheet and a formula in it, without its `=`. None if there is no such sheet.
pub(crate) fn reads(
    parts: &Parts,
    main: usize,
    formulas: &[(&str, &str)],
) -> Result<Vec<Option<Reads>>, Refusal> {
    let book = Book::load(parts, main)?;
    let tables = book::around(parts, &book)?.tables;
    let mut resolver = Resolver::new(&book, &tables, parts.limits.references);
    let named = |sheet: usize| book.sheets[sheet].name.clone();
    let place = |sheet: usize, area: &Rect| format!("{}!{}", named(sheet), area.name());
    let mut unknown = None;
    let each = formulas.iter().map(|(sheet, formula)| {
        let sheet = resolver.sheet(sheet)?;
        // No table holds this cell, so a reference to "this row" can't be told.
        let Some(found) = resolver.resolve(formula, Some((sheet, 0, 0))) else {
            let all = unknown.get_or_insert_with(|| {
                let names = book.names.iter().map(|name| {
                    let of = name.sheet.map(|sheet| {
                        let found = book.sheets.get(sheet);
                        found.map_or("", |sheet| sheet.name.as_str())
                    });
                    format!("{of:?} {} = {}", name.name, name.formula)
                });
                let tables = tables.iter().map(|table| {
                    let place = place(table.sheet, &table.area);
                    format!("{} {place} {:?}", table.name, table.columns)
                });
                Reads {
                    sheets: (0..book.sheets.len()).map(named).collect(),
                    places: names.chain(tables).collect(),
                }
            });
            return Some(all.clone());
        };
        let mut sheets: Vec<String> = found.iter().map(|(sheet, _)| named(*sheet)).collect();
        sheets.sort();
        sheets.dedup();
        let places = found.iter().map(|(sheet, area)| place(*sheet, area));
        Some(Reads {
            sheets,
            places: places.collect(),
        })
    });
    Ok(each.collect())
}
