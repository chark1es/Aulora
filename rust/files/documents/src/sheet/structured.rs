//! The column names inside a structured reference such as
//! `[[#Headers],[Qty]:[Price]]`. Each inner `[...]` is one literal name, in
//! which `'` escapes the next character. None if it can't be read for certain,
//! and the caller then takes the whole table.

use std::{iter::Peekable, str::Chars};

/// The characters of a name up to `end`, and whether the first was escaped.
fn literal(chars: &mut Peekable<Chars>, end: Option<char>) -> Option<(String, bool)> {
    let (mut name, mut escaped) = (String::new(), false);
    loop {
        match chars.next() {
            None => return end.is_none().then_some((name, escaped)),
            Some(c) if Some(c) == end => return Some((name, escaped)),
            Some('[' | ']') => return None,
            Some('\'') => {
                escaped |= name.trim().is_empty();
                name.push(chars.next()?);
            }
            Some(c) => name.push(c),
        }
    }
}

/// The column a literal names, if it isn't an item such as `#All`.
fn column((name, escaped): (String, bool)) -> Option<String> {
    let start = name.trim_start();
    if !escaped && start.starts_with('#') {
        return None;
    }
    // `@` means this row; written `'@` it is part of the name.
    let name = match start.strip_prefix('@') {
        Some(rest) if !escaped => rest.to_owned(),
        _ => name,
    };
    (!name.is_empty()).then_some(name)
}

/// `[a],[b]:[c]`, each in its brackets.
fn nested(inside: &str) -> Option<Vec<String>> {
    let inside = inside.trim();
    let inside = inside.strip_prefix('@').unwrap_or(inside);
    let mut chars = inside.chars().peekable();
    let mut found = Vec::new();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        chars.next_if_eq(&'[')?;
        found.extend(column(literal(&mut chars, Some(']'))?));
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        match chars.next() {
            None => return Some(found),
            Some(',' | ':') => {}
            Some(_) => return None,
        }
    }
}

/// The columns named; none means the reference takes them all.
pub(crate) fn columns(spec: &str) -> Option<Vec<String>> {
    let inside = spec.strip_prefix('[')?.strip_suffix(']')?;
    let start = inside.trim_start();
    if start.starts_with('[') || start.starts_with("@[") {
        return nested(inside);
    }
    let found = literal(&mut inside.chars().peekable(), None)?;
    Some(column(found).into_iter().collect())
}
