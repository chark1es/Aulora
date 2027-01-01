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
    /// The cells, as far as they can be told.
    places: Vec<String>,
    /// Whether that is all that it reads. With `INDIRECT` nobody knows.
    pub is_told: bool,
    /// Whether it goes through a name or a table. Compare what those
    /// [stand for](crate::Document::defined), too: a name can also be a number, and then it is no place.
    pub by_name: bool,
}

/// What each name and each table of a workbook stands for. A table also says which of its rows are
/// headers and totals: a formula leaves those out, and nothing in the cells shows it.
pub(crate) fn defined(parts: &Parts, main: usize) -> Result<Vec<String>, Refusal> {
    let book = Book::load(parts, main)?;
    let tables = book::around(parts, &book)?.tables;
    let called = |sheet: usize| book.sheets.get(sheet).map_or("", |own| own.name.as_str());
    let names = book.names.iter().map(|name| {
        let of = name.sheet.map(called);
        format!("{of:?} {} = {}", name.name, name.formula)
    });
    let tables = tables.iter().map(|table| {
        let place = format!("{}!{}", called(table.sheet), table.area.name());
        let (headers, totals) = (table.headers, table.totals);
        let columns = &table.columns;
        format!(
            "{} {place} {columns:?}, headers: {headers}, totals: {totals}",
            table.name
        )
    });
    Ok(names.chain(tables).collect())
}

/// For each sheet, a row and a column in it and the formula there, without its `=`. None if there is
/// no such sheet.
pub(crate) fn reads(
    parts: &Parts,
    main: usize,
    formulas: &[(&str, (u32, u32), &str)],
) -> Result<Vec<Option<Reads>>, Refusal> {
    let book = Book::load(parts, main)?;
    let tables = book::around(parts, &book)?.tables;
    let mut resolver = Resolver::new(&book, &tables, parts.limits.references);
    resolver.is_free = true;
    let named = |sheet: usize| book.sheets[sheet].name.clone();
    let place = |sheet: usize, area: &Rect| format!("{}!{}", named(sheet), area.name());
    let each = formulas.iter().map(|(sheet, at, formula)| {
        let sheet = resolver.sheet(sheet)?;
        resolver.is_named = false;
        let Some(found) = resolver.resolve(formula, Some((sheet, at.0, at.1))) else {
            return Some(Reads {
                sheets: (0..book.sheets.len()).map(named).collect(),
                places: Vec::new(),
                is_told: false,
                by_name: true,
            });
        };
        let mut sheets: Vec<String> = found.iter().map(|(sheet, _)| named(*sheet)).collect();
        sheets.sort();
        sheets.dedup();
        let places = found.iter().map(|(sheet, area)| place(*sheet, area));
        Some(Reads {
            sheets,
            places: places.collect(),
            is_told: true,
            by_name: resolver.is_named,
        })
    });
    Ok(each.collect())
}
