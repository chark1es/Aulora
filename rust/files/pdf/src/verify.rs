//! The result is read again before anyone gets it: the file as it was must be
//! its start, only the declared objects may differ, the pages must be the same
//! and the highlights must read back.

use crate::annot;
use crate::edit::{Changes, PageChange};
use crate::highlight::Highlight;
use crate::objects::Reader;
use crate::value::{Dict, ObjectId, Value};
use crate::{Document, Refusal};
use std::collections::HashSet;

const FAILED: Refusal = Refusal("the edited file failed its check");

pub(crate) fn check(
    old: &Document,
    bytes: &[u8],
    changes: &Changes,
    declared: &[ObjectId],
    highlights: &[Highlight],
) -> Result<(), Refusal> {
    if !bytes.starts_with(old.reader.data) {
        return Err(FAILED);
    }
    let mut limits = old.reader.limits;
    limits.input = bytes.len() as u64;
    limits.objects = limits.objects.saturating_add(declared.len());
    let new = Document::open(bytes, limits).map_err(|_| FAILED)?;
    if new.pages != old.pages {
        return Err(FAILED);
    }
    entries(&old.reader, &new.reader, declared)?;
    for change in &changes.pages {
        page(old, &new, change, highlights).map_err(|_| FAILED)?;
    }
    Ok(())
}

/// Every object but the declared ones is where it was.
fn entries(old: &Reader, new: &Reader, declared: &[ObjectId]) -> Result<(), Refusal> {
    let declared: HashSet<u32> = declared.iter().map(|id| id.number).collect();
    let (before, after) = (&old.xref.entries, &new.xref.entries);
    let kept = before
        .iter()
        .all(|(n, at)| declared.contains(n) || after.get(n) == Some(at));
    let none_new = after
        .keys()
        .all(|n| declared.contains(n) || before.contains_key(n));
    let written = declared.iter().all(|n| {
        let now = after.get(n);
        now.is_some() && now != before.get(n)
    });
    (kept && none_new && written).then_some(()).ok_or(FAILED)
}

/// Each entry of a dictionary but `/Annots`, as written.
fn others<'b>(source: &'b [u8], dict: &'b Dict) -> impl Iterator<Item = (&'b [u8], &'b [u8])> {
    let kept = dict.entries.iter().filter(|(key, _)| key != b"Annots");
    kept.map(|(key, item)| (key.as_slice(), &source[item.span.clone()]))
}

fn page(
    old: &Document,
    new: &Document,
    change: &PageChange,
    highlights: &[Highlight],
) -> Result<(), Refusal> {
    let was = old.reader.object(change.page)?.ok_or(FAILED)?;
    let is = new.reader.object(change.page)?.ok_or(FAILED)?;
    let (Value::Dict(before), Value::Dict(after)) = (&was.value, &is.value) else {
        return Err(FAILED);
    };
    let before = others(old.reader.source(&was), before);
    if !before.eq(others(new.reader.source(&is), after)) {
        return Err(FAILED);
    }
    let Some(Value::Array(annotations)) = after.get(b"Annots") else {
        return Err(FAILED);
    };
    let inner = &new.reader.source(&is)[annotations.span.start + 1..annotations.span.end - 1];
    let count = change.before.count + change.added.len();
    if !inner.starts_with(&change.before.inner) || annotations.items.len() != count {
        return Err(FAILED);
    }
    let added = annotations.items[change.before.count..].iter();
    for (item, &(i, id)) in added.zip(&change.added) {
        if !matches!(item.value, Value::Ref(found) if found == id) {
            return Err(FAILED);
        }
        annotation(&new.reader, id, &highlights[i])?;
    }
    Ok(())
}

/// The numbers of an array are `wanted`, as far as they are written.
fn close(value: Option<&Value>, wanted: impl Iterator<Item = f64>) -> bool {
    let Some(Value::Array(array)) = value else {
        return false;
    };
    let found = array.items.iter().map(|item| match item.value {
        Value::Int(number) => number as f64,
        Value::Real(number) => number,
        _ => f64::NAN,
    });
    let wanted: Vec<f64> = wanted.collect();
    wanted.len() == array.items.len() && found.zip(wanted).all(|(a, b)| (a - b).abs() < 1e-4)
}

#[cfg(test)]
#[path = "verify_tests.rs"]
mod tests;

fn says(dict: &Dict, key: &[u8], wanted: &str) -> bool {
    matches!(dict.get(key), Some(Value::Text(found)) if annot::read_text(found) == wanted)
}

fn annotation(reader: &Reader, id: ObjectId, wanted: &Highlight) -> Result<(), Refusal> {
    let object = reader.object(id)?.ok_or(FAILED)?;
    let Value::Dict(dict) = &object.value else {
        return Err(FAILED);
    };
    let rect = annot::around(&wanted.quads).corners();
    let said = says(dict, b"NM", &wanted.name)
        && says(dict, b"T", &wanted.author)
        && wanted
            .note
            .as_ref()
            .is_none_or(|note| says(dict, b"Contents", note));
    let drawn = dict.name(b"Subtype") == Some(b"Highlight")
        && close(dict.get(b"Rect"), rect.into_iter())
        && close(dict.get(b"QuadPoints"), annot::points(&wanted.quads))
        && close(dict.get(b"C"), wanted.color.into_iter());
    let Some(Value::Dict(appearance)) = dict.get(b"AP") else {
        return Err(FAILED);
    };
    let Some(&Value::Ref(normal)) = appearance.get(b"N") else {
        return Err(FAILED);
    };
    let form = reader.object(normal)?.ok_or(FAILED)?;
    (said && drawn && form.is_stream)
        .then_some(())
        .ok_or(FAILED)
}
