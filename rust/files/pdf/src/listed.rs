//! The annotations a page has, for a client to list beside it. Drawing them is
//! the renderer's work.

use crate::objects::Reader;
use crate::page::Rect;
use crate::tree;
use crate::value::{Dict, Value};
use crate::{Document, Refusal, annot};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Annotation {
    /// Such as `Highlight`, `Ink` or `Text`, as the file names it.
    pub kind: String,
    pub rect: Option<Rect>,
    pub author: Option<String>,
    pub text: Option<String>,
    pub name: Option<String>,
    /// Not shown on a screen.
    pub hidden: bool,
}

/// Hidden, or not for viewing.
pub(crate) const UNSEEN: i64 = 2 | 32;

pub(crate) fn flags(dict: &Dict) -> i64 {
    match dict.get(b"F") {
        Some(Value::Int(flags)) => *flags,
        _ => 0,
    }
}

pub(crate) fn text(reader: &Reader, dict: &Dict, key: &[u8]) -> Option<String> {
    match reader.resolve(dict.get(key)?).ok()?.value() {
        Value::Text(text) => Some(annot::read_text(text)),
        _ => None,
    }
}

/// What a page's `/Annots` holds; nothing where it can't be read.
pub(crate) fn values(reader: &Reader, page: &Dict) -> Vec<Value> {
    let Some(value) = page.get(b"Annots") else {
        return Vec::new();
    };
    match reader.resolve(value) {
        Ok(found) => match found.value() {
            Value::Array(array) => array.items.iter().map(|i| i.value.clone()).collect(),
            _ => Vec::new(),
        },
        Err(_) => Vec::new(),
    }
}

impl Document<'_> {
    /// The annotations of a page, from zero, in the order they are drawn.
    pub fn annotations(&self, page: usize) -> Result<Vec<Annotation>, Refusal> {
        let page = self.pages.get(page).ok_or(Refusal("no such page"))?;
        let reader = &self.reader;
        reader.budget.reset();
        let Some(object) = reader.object(page.id)? else {
            return Ok(Vec::new());
        };
        let Value::Dict(page) = &object.value else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        for value in values(reader, page) {
            let resolved = reader.resolve(&value)?;
            let Value::Dict(dict) = resolved.value() else {
                continue;
            };
            let kind = dict.name(b"Subtype").unwrap_or_default();
            found.push(Annotation {
                kind: String::from_utf8_lossy(kind).into_owned(),
                rect: tree::rect(reader, dict, b"Rect").unwrap_or_default(),
                author: text(reader, dict, b"T"),
                text: text(reader, dict, b"Contents"),
                name: text(reader, dict, b"NM"),
                hidden: flags(dict) & UNSEEN != 0,
            });
        }
        Ok(found)
    }
}
