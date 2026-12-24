//! What makes a file one that mustn't be edited. A signature counts wherever it
//! stands, so every object the cross-reference lists is read.

use crate::Refusal;
use crate::limits::TOO_MUCH;
use crate::objects::Reader;
use crate::parse::DAMAGED;
use crate::value::{Dict, ObjectId, Value};
use std::collections::HashSet;

const SIGNED: Refusal = Refusal("the file is digitally signed");
const XFA: Refusal = Refusal("the file is an XFA form whose pages are drawn by the form itself");

/// References past this are never reached by numbering objects upwards.
const FAR: u32 = 100_000_000;

/// Reads every object, refusing a signature, and returns the first number no
/// object has and nothing refers to.
pub(crate) fn sweep(reader: &Reader) -> Result<u32, Refusal> {
    let mut next = reader.xref.size;
    for &number in reader.xref.entries.keys() {
        if let Some((_, object)) = reader.listed(number)? {
            look(reader, &object.value, &mut next)?;
        }
    }
    for (_, item) in &reader.xref.trailer.entries {
        look(reader, &item.value, &mut next)?;
    }
    Ok(next)
}

fn look(reader: &Reader, value: &Value, next: &mut u32) -> Result<(), Refusal> {
    match value {
        Value::Ref(id) if id.number < FAR => *next = (*next).max(id.number + 1),
        Value::Array(array) => {
            for item in &array.items {
                look(reader, &item.value, next)?;
            }
        }
        Value::Dict(dict) => {
            if signature(reader, dict) {
                return Err(SIGNED);
            }
            for (_, item) in &dict.entries {
                look(reader, &item.value, next)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Whether an entry of this key holds something: null, or a reference to an
/// object written as null, is the same as absent.
fn set(reader: &Reader, dict: &Dict, key: &[u8]) -> bool {
    let mut entries = dict.entries.iter();
    entries.any(|(k, item)| {
        k == key
            && match item.value {
                Value::Null => false,
                Value::Ref(id) => !reader.written_null(id),
                _ => true,
            }
    })
}

/// A signature's dictionary, or a signature field that has been given a value.
/// Every entry is looked at, so a repeated key hides neither.
fn signature(reader: &Reader, dict: &Dict) -> bool {
    let named = |key: &[u8], names: &[&[u8]]| {
        dict.entries.iter().any(|(k, item)| {
            k == key && matches!(&item.value, Value::Name(n) if names.contains(&n.as_slice()))
        })
    };
    // Where something was passed over, keys and values may be out of step.
    let out_of_step = dict.stray
        && dict.entries.iter().any(
            |(_, item)| matches!(&item.value, Value::Name(n) if n == b"ByteRange" || n == b"Sig"),
        );
    out_of_step
        || dict.has(b"ByteRange")
        || named(b"Type", &[b"Sig", b"DocTimeStamp"])
        || (named(b"FT", &[b"Sig"]) && set(reader, dict, b"V"))
}

/// The catalog's own say: permissions, and the form.
pub(crate) fn catalog(reader: &Reader, catalog: &Dict) -> Result<(), Refusal> {
    if set(reader, catalog, b"Perms") {
        return Err(SIGNED);
    }
    let Some(form) = catalog.get(b"AcroForm") else {
        return Ok(());
    };
    let resolved = reader.resolve(form)?;
    let form = match resolved.value() {
        Value::Null => return Ok(()),
        Value::Dict(form) if form.sound() => form,
        _ => return Err(DAMAGED),
    };
    let fields = match form.get(b"Fields") {
        None => Vec::new(),
        Some(fields) => references(reader, fields)?,
    };
    let renders = !matches!(
        catalog.get(b"NeedsRendering"),
        None | Some(Value::Bool(false))
    );
    if form.has(b"XFA") && (renders || fields.is_empty()) {
        return Err(XFA);
    }
    field_tree(reader, fields)
}

/// The references in an array, or in the array referred to.
fn references(reader: &Reader, value: &Value) -> Result<Vec<ObjectId>, Refusal> {
    let resolved = reader.resolve(value)?;
    let array = match resolved.value() {
        Value::Null => return Ok(Vec::new()),
        Value::Array(array) => array,
        _ => return Err(DAMAGED),
    };
    let ids = array.items.iter().filter_map(|item| match item.value {
        Value::Ref(id) => Some(id),
        _ => None,
    });
    Ok(ids.collect())
}

/// A field takes its type from its parents, so a value may sit below the
/// `/FT /Sig` that makes it a signature.
fn field_tree(reader: &Reader, fields: Vec<ObjectId>) -> Result<(), Refusal> {
    // Each field is queued once, however many arrays name it.
    let mut queued = HashSet::new();
    let mut left: Vec<(ObjectId, bool)> = Vec::new();
    let mut queue = |left: &mut Vec<_>, ids: Vec<ObjectId>, signs: bool| {
        let new = ids.into_iter().filter(|&id| queued.insert((id, signs)));
        left.extend(new.map(|id| (id, signs)));
    };
    queue(&mut left, fields, false);
    while let Some((id, inherited)) = left.pop() {
        if left.len() > reader.limits.objects {
            return Err(TOO_MUCH);
        }
        let Some(object) = reader.object(id)? else {
            continue;
        };
        let Value::Dict(field) = &object.value else {
            continue;
        };
        let signs = match field.name(b"FT") {
            Some(kind) => kind == b"Sig",
            None => inherited,
        };
        if signs && set(reader, field, b"V") {
            return Err(SIGNED);
        }
        if let Some(kids) = field.get(b"Kids") {
            let kids = references(reader, kids)?;
            queue(&mut left, kids, signs);
        }
    }
    Ok(())
}
