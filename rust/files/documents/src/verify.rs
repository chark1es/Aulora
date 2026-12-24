//! The result is read again before anyone gets it: it must pass the type check,
//! hold every untouched entry as it was, differ in exactly the declared parts,
//! and read back as the edits meant.

use crate::{
    Document, Outline, Refusal,
    package::Entry,
    write::{Change, Changes, moved},
    xml::Xml,
};

const FAILED: Refusal = Refusal("the edited file failed its check");

/// A directory record without the one thing a move changes.
fn record(bytes: &[u8], entry: &Entry) -> Result<Vec<u8>, Refusal> {
    let mut record = bytes[entry.central.clone()].to_vec();
    moved(&mut record, 0)?;
    Ok(record)
}

fn same(old: &[u8], before: &Entry, new: &[u8], after: &Entry) -> Result<bool, Refusal> {
    Ok(old[before.local.clone()] == new[after.local.clone()]
        && record(old, before)? == record(new, after)?)
}

pub(crate) fn check(
    old: &Document,
    bytes: &[u8],
    changes: &Changes,
    expected: &Outline,
) -> Result<(), Refusal> {
    let new = Document::open(old.format, bytes, old.parts.limits).map_err(|_| FAILED)?;
    let before = &old.parts.archive.entries;
    let after = &new.parts.archive.entries;
    let kept = before.iter().enumerate();
    let kept: Vec<_> = kept
        .filter(|(i, _)| !matches!(changes.get(i), Some(Change::Remove)))
        .collect();
    if kept.len() != after.len() {
        return Err(FAILED);
    }
    for ((i, was), (j, is)) in kept.into_iter().zip(after.iter().enumerate()) {
        let untouched = same(old.parts.bytes, was, bytes, is)?;
        if was.name != is.name || untouched == changes.contains_key(&i) {
            return Err(FAILED);
        }
        if let Some(Change::Replace(content)) = changes.get(&i) {
            let found = new.parts.text(j).map_err(|_| FAILED)?;
            Xml::parse(&found, &new.parts).map_err(|_| FAILED)?;
            if found.as_bytes() != content {
                return Err(FAILED);
            }
        }
    }
    // A fresh count: the parts above were read once already.
    let again = Document::open(old.format, bytes, old.parts.limits).map_err(|_| FAILED)?;
    if again.outline().map_err(|_| FAILED)? != *expected {
        return Err(FAILED);
    }
    Ok(())
}
