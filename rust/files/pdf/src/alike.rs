//! Whether a page still shows what it did. A mark belongs to what was under it, and another
//! version of a file can have the same pages, by their objects and sizes, with other words on them.

use crate::objects::{Reader, Resolved};
use crate::value::{Dict, ObjectId, Value};
use crate::{Document, Refusal, limits::TOO_MUCH};
use std::collections::HashSet;

/// Two versions, and the objects of both that were compared or are about to be.
struct Both<'r, 'a, 'b> {
    now: &'r Reader<'a>,
    before: &'r Reader<'b>,
    known: HashSet<(ObjectId, ObjectId)>,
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

/// What a page shows, but for its marks.
fn shown(document: &Document, page: usize) -> Result<Option<[Value; 3]>, Refusal> {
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
    let own = |key: &[u8]| dict.get(key).cloned().unwrap_or(Value::Null);
    Ok(Some([
        own(b"Contents"),
        own(b"Group"),
        resources(reader, dict)?,
    ]))
}

impl Document<'_> {
    /// Whether these pages, from zero, show the same as in an earlier version of the file, by
    /// their contents and everything those use. Marks on them don't count. **Ask this before
    /// marks that were placed on that version are added here:** [`Seen`](crate::Seen) only says
    /// that the pages are the same objects of the same size.
    pub fn shows_same(&self, earlier: &Document, pages: &[usize]) -> Result<bool, Refusal> {
        self.reader.budget.reset();
        earlier.reader.budget.reset();
        let mut both = Both {
            now: &self.reader,
            before: &earlier.reader,
            known: HashSet::new(),
        };
        for &page in pages {
            let (Some(now), Some(before)) = (shown(self, page)?, shown(earlier, page)?) else {
                return Ok(false);
            };
            for (now, before) in now.into_iter().zip(before) {
                if !both.same(now, before)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}
