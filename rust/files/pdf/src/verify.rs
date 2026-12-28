//! The result is read again before anyone gets it: the file as it was must be
//! its start, only the declared objects may differ, the pages must be the same
//! and the marks must read back.

use crate::annot;
use crate::edit::{Changes, PageChange};
use crate::highlight::Quad;
use crate::mark::Mark;
use crate::objects::Reader;
use crate::value::{Dict, ObjectId, Value};
use crate::{Document, Refusal};
use std::collections::HashSet;

const FAILED: Refusal = Refusal("the edited file failed its check");

/// The result, if it begins with the file as it was, has the same pages and
/// differs in no object but the declared ones.
fn opened<'b>(
    old: &Document,
    bytes: &'b [u8],
    declared: &[ObjectId],
) -> Result<Document<'b>, Refusal> {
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
    Ok(new)
}

/// A flattened copy: the pages drawn on differ in three entries, and as many
/// annotations are left as were meant to be.
pub(crate) fn flattened(
    old: &Document,
    bytes: &[u8],
    pages: &HashSet<ObjectId>,
    declared: &[ObjectId],
    kept: usize,
) -> Result<(), Refusal> {
    const WRITTEN: [&[u8]; 3] = [b"Annots", b"Contents", b"Resources"];
    let new = opened(old, bytes, declared)?;
    let mut left = 0;
    for page in &old.pages {
        let was = old.reader.object(page.id)?.ok_or(FAILED)?;
        let is = new.reader.object(page.id)?.ok_or(FAILED)?;
        let (Value::Dict(before), Value::Dict(after)) = (&was.value, &is.value) else {
            return Err(FAILED);
        };
        left += crate::listed::values(&new.reader, after).len();
        if !pages.contains(&page.id) {
            continue;
        }
        let before = others(old.reader.source(&was), before, &WRITTEN);
        if !before.eq(others(new.reader.source(&is), after, &WRITTEN)) {
            return Err(FAILED);
        }
    }
    (left == kept).then_some(()).ok_or(FAILED)
}

pub(crate) fn check(
    old: &Document,
    bytes: &[u8],
    changes: &Changes,
    declared: &[ObjectId],
    marks: &[Mark],
) -> Result<(), Refusal> {
    let new = opened(old, bytes, declared)?;
    for change in &changes.pages {
        page(old, &new, change, marks).map_err(|_| FAILED)?;
        let left = new.annotations(change.number).map_err(|_| FAILED)?;
        let is_gone = |own: &crate::Annotation| {
            let name = own.name.as_ref();
            name.is_some_and(|name| change.gone.contains(name))
        };
        if left.iter().any(is_gone) {
            return Err(FAILED);
        }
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

/// Each entry of a dictionary but those of the page this crate writes, as
/// written.
fn others<'b>(
    source: &'b [u8],
    dict: &'b Dict,
    but: &'b [&'b [u8]],
) -> impl Iterator<Item = (&'b [u8], &'b [u8])> {
    let kept = dict.entries.iter();
    let kept = kept.filter(move |(key, _)| !but.contains(&key.as_slice()));
    kept.map(|(key, item)| (key.as_slice(), &source[item.span.clone()]))
}

fn page(
    old: &Document,
    new: &Document,
    change: &PageChange,
    marks: &[Mark],
) -> Result<(), Refusal> {
    let was = old.reader.object(change.page)?.ok_or(FAILED)?;
    let is = new.reader.object(change.page)?.ok_or(FAILED)?;
    let (Value::Dict(before), Value::Dict(after)) = (&was.value, &is.value) else {
        return Err(FAILED);
    };
    let before = others(old.reader.source(&was), before, &[b"Annots"]);
    if !before.eq(others(new.reader.source(&is), after, &[b"Annots"])) {
        return Err(FAILED);
    }
    let Some(Value::Array(annotations)) = after.get(b"Annots") else {
        return Err(FAILED);
    };
    let inner = &new.reader.source(&is)[annotations.span.start + 1..annotations.span.end - 1];
    let count = change.count + change.added.len();
    if !inner.starts_with(&change.kept) || annotations.items.len() != count {
        return Err(FAILED);
    }
    let added = annotations.items[change.count..].iter();
    for (item, &(i, id)) in added.zip(&change.added) {
        if !matches!(item.value, Value::Ref(found) if found == id) {
            return Err(FAILED);
        }
        annotation(new, id, &marks[i])?;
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

/// What the kind of mark says of itself.
fn drawn(dict: &Dict, mark: &Mark) -> bool {
    match mark {
        Mark::Highlight(mark) => {
            let quads = mark.quads.iter().flat_map(Quad::listed);
            dict.name(b"Subtype") == Some(b"Highlight")
                && close(dict.get(b"QuadPoints"), quads.flat_map(|p| [p.x, p.y]))
        }
        Mark::Ink(mark) => {
            let Some(Value::Array(strokes)) = dict.get(b"InkList") else {
                return false;
            };
            let each = strokes.items.iter().zip(&mark.strokes);
            let mut each = each.map(|(item, stroke)| {
                close(Some(&item.value), stroke.iter().flat_map(|p| [p.x, p.y]))
            });
            dict.name(b"Subtype") == Some(b"Ink")
                && strokes.items.len() == mark.strokes.len()
                && each.all(|same| same)
        }
        Mark::Comment(_) => dict.name(b"Subtype") == Some(b"Text"),
    }
}

fn annotation(new: &Document, id: ObjectId, wanted: &Mark) -> Result<(), Refusal> {
    let reader = &new.reader;
    let object = reader.object(id)?.ok_or(FAILED)?;
    let Value::Dict(dict) = &object.value else {
        return Err(FAILED);
    };
    let page = new.pages.get(wanted.page()).ok_or(FAILED)?;
    let said = says(dict, b"NM", wanted.name())
        && says(dict, b"T", wanted.author())
        && wanted.note().is_none_or(|n| says(dict, b"Contents", n));
    let drawn = drawn(dict, wanted)
        && close(dict.get(b"Rect"), wanted.bounds(page).corners().into_iter())
        && close(dict.get(b"C"), wanted.color().into_iter());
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
