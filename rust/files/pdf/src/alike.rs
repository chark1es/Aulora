//! Whether a page still shows what it did. A mark belongs to what was under it, and another
//! version of a file can have the same pages, by their objects and sizes, with other words on them.
//! The fields of a form are annotations as marks are, but what is filled in there belongs to the page.

use crate::objects::{Reader, Resolved};
use crate::value::{Dict, ObjectId, Value};
use crate::{Document, Refusal, limits::TOO_MUCH};
use std::collections::HashSet;

/// What a field has that doesn't show: where it belongs, and what it does. Some of it leads back to
/// the page, and so to its marks. `Parent` is followed on its own.
const UNSHOWN: [&[u8]; 5] = [b"P", b"Parent", b"Kids", b"A", b"AA"];
/// The lists of a form, which lead to the fields of all pages.
const LISTS: [&[u8]; 2] = [b"Fields", b"CO"];

/// Two versions, and the objects of both that were compared or are about to be.
struct Both<'r, 'a, 'b> {
    now: &'r Reader<'a>,
    before: &'r Reader<'b>,
    known: HashSet<(ObjectId, ObjectId)>,
    /// Fields, which are compared without what doesn't show.
    fields: HashSet<(ObjectId, ObjectId)>,
}

impl Both<'_, '_, '_> {
    /// Whether two values are the same with everything that they refer to.
    fn same(&mut self, now: Value, before: Value) -> Result<bool, Refusal> {
        let mut open = vec![(now, before)];
        while let Some((a, b)) = open.pop() {
            if let (Value::Ref(a), Value::Ref(b)) = (&a, &b)
                && !self.known.insert((*a, *b))
            {
                continue;
            }
            let (a, b) = (self.now.resolve(&a)?, self.before.resolve(&b)?);
            if streamed(&a, self.now)? != streamed(&b, self.before)? {
                return Ok(false);
            }
            match (a.value(), b.value()) {
                (Value::Array(a), Value::Array(b)) => {
                    if a.items.len() != b.items.len() {
                        return Ok(false);
                    }
                    let each = a.items.iter().zip(&b.items);
                    open.extend(each.map(|(a, b)| (a.value.clone(), b.value.clone())));
                }
                (Value::Dict(a), Value::Dict(b)) => {
                    if !a.sound() || !b.sound() || a.entries.len() != b.entries.len() {
                        return Ok(false);
                    }
                    for (key, item) in &a.entries {
                        let Some(other) = b.get(key) else {
                            return Ok(false);
                        };
                        open.push((item.value.clone(), other.clone()));
                    }
                }
                (a, b) if plain(a, b) => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Whether two dictionaries are the same but for these entries.
    fn same_but(&mut self, now: &Dict, before: &Dict, but: &[&[u8]]) -> Result<bool, Refusal> {
        if !now.sound() || !before.sound() {
            return Ok(false);
        }
        let counts = |key: &[u8]| !but.contains(&key);
        let count = |dict: &Dict| dict.entries.iter().filter(|(key, _)| counts(key)).count();
        if count(now) != count(before) {
            return Ok(false);
        }
        for (key, item) in now.entries.iter().filter(|(key, _)| counts(key)) {
            let Some(other) = before.get(key) else {
                return Ok(false);
            };
            if !self.same(item.value.clone(), other.clone())? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether a field shows the same in both. Its value, its kind and its font can stand in those
    /// above it.
    fn same_field(&mut self, now: &Value, before: &Value) -> Result<bool, Refusal> {
        let (mut now, mut before) = (now.clone(), before.clone());
        loop {
            // Many fields have the same one above them.
            if let (Value::Ref(a), Value::Ref(b)) = (&now, &before)
                && !self.fields.insert((*a, *b))
            {
                return Ok(true);
            }
            let above = {
                let (a, b) = (self.now.resolve(&now)?, self.before.resolve(&before)?);
                match (a.value(), b.value()) {
                    (Value::Null, Value::Null) => return Ok(true),
                    (Value::Dict(a), Value::Dict(b)) => {
                        if !self.same_but(a, b, &UNSHOWN)? {
                            return Ok(false);
                        }
                        let above = |own: &Dict| own.get(b"Parent").cloned().unwrap_or(Value::Null);
                        (above(a), above(b))
                    }
                    _ => return Ok(false),
                }
            };
            (now, before) = above;
        }
    }

    /// Whether both have the same form around their fields: without one readers show none of them,
    /// and it has fonts for those without a look of their own.
    fn same_form(&mut self) -> Result<bool, Refusal> {
        let (now, before) = (form(self.now)?, form(self.before)?);
        let (now, before) = (self.now.resolve(&now)?, self.before.resolve(&before)?);
        match (now.value(), before.value()) {
            (Value::Null, Value::Null) => Ok(true),
            (Value::Dict(now), Value::Dict(before)) => self.same_but(now, before, &LISTS),
            _ => Ok(false),
        }
    }
}

fn form(reader: &Reader) -> Result<Value, Refusal> {
    let catalog = reader.object(reader.xref.root)?;
    Ok(match catalog.as_ref().map(|object| &object.value) {
        Some(Value::Dict(catalog)) => catalog.get(b"AcroForm").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    })
}

/// The bytes of a stream, as they are stored. None for anything else.
fn streamed<'a>(found: &Resolved, reader: &Reader<'a>) -> Result<Option<&'a [u8]>, Refusal> {
    match found {
        Resolved::Object(object) if object.is_stream => reader.raw(object).map(Some),
        _ => Ok(None),
    }
}

fn plain(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::Real(a), Value::Real(b)) => a == b,
        (Value::Name(a), Value::Name(b)) | (Value::Text(a), Value::Text(b)) => a == b,
        _ => false,
    }
}

/// A page's resources, which can be those of a node above it.
fn resources(reader: &Reader, page: &Dict) -> Result<Value, Refusal> {
    let mut node = page.clone();
    for _ in 0..reader.limits.tree_depth {
        match node.get(b"Resources") {
            None | Some(Value::Null) => {}
            Some(own) => return Ok(own.clone()),
        }
        let Some(parent) = node.get(b"Parent") else {
            return Ok(Value::Null);
        };
        let above = match reader.resolve(parent)?.value() {
            Value::Dict(above) => above.clone(),
            _ => return Ok(Value::Null),
        };
        node = above;
    }
    Err(TOO_MUCH)
}

/// The fields of a form among the annotations of a page, in their order. None if that can't be told.
fn fields(reader: &Reader, page: &Dict) -> Result<Option<Vec<Value>>, Refusal> {
    let mut found = Vec::new();
    let Some(annotations) = page.get(b"Annots") else {
        return Ok(Some(found));
    };
    let annotations = reader.resolve(annotations)?;
    let annotations = match annotations.value() {
        Value::Null => return Ok(Some(found)),
        Value::Array(annotations) => annotations,
        _ => return Ok(None),
    };
    for item in &annotations.items {
        let annotation = reader.resolve(&item.value)?;
        let Value::Dict(annotation) = annotation.value() else {
            continue;
        };
        if !annotation.sound() {
            return Ok(None);
        }
        let Some(kind) = annotation.get(b"Subtype") else {
            continue;
        };
        if matches!(reader.resolve(kind)?.value(), Value::Name(kind) if kind == b"Widget") {
            found.push(item.value.clone());
        }
    }
    Ok(Some(found))
}

/// What a page shows, but for its marks.
struct Shown {
    drawn: [Value; 3],
    fields: Vec<Value>,
}

fn shown(document: &Document, page: usize) -> Result<Option<Shown>, Refusal> {
    let reader = &document.reader;
    let Some(page) = document.pages.get(page) else {
        return Ok(None);
    };
    let Some(object) = reader.object(page.id)? else {
        return Ok(None);
    };
    let Value::Dict(dict) = &object.value else {
        return Ok(None);
    };
    let Some(fields) = fields(reader, dict)? else {
        return Ok(None);
    };
    let own = |key: &[u8]| dict.get(key).cloned().unwrap_or(Value::Null);
    Ok(Some(Shown {
        drawn: [own(b"Contents"), own(b"Group"), resources(reader, dict)?],
        fields,
    }))
}

impl Document<'_> {
    /// Whether these pages, from zero, show the same as in an earlier version of the file, by
    /// their contents and everything those use, and by the fields of a form on them, with what is
    /// filled in there and how it looks. Marks on them don't count. **Ask this before
    /// marks that were placed on that version are added here:** [`Seen`](crate::Seen) only says
    /// that the pages are the same objects of the same size.
    pub fn shows_same(&self, earlier: &Document, pages: &[usize]) -> Result<bool, Refusal> {
        self.reader.budget.reset();
        earlier.reader.budget.reset();
        let mut both = Both {
            now: &self.reader,
            before: &earlier.reader,
            known: HashSet::new(),
            fields: HashSet::new(),
        };
        let mut has_fields = false;
        for &page in pages {
            let (Some(now), Some(before)) = (shown(self, page)?, shown(earlier, page)?) else {
                return Ok(false);
            };
            if now.fields.len() != before.fields.len() {
                return Ok(false);
            }
            has_fields |= !now.fields.is_empty();
            for (now, before) in now.drawn.into_iter().zip(before.drawn) {
                if !both.same(now, before)? {
                    return Ok(false);
                }
            }
            for (now, before) in now.fields.iter().zip(&before.fields) {
                if !both.same_field(now, before)? {
                    return Ok(false);
                }
            }
        }
        Ok(!has_fields || both.same_form()?)
    }
}
