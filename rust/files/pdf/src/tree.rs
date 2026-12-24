//! The pages in order, with what they inherit resolved. Readers find a page by
//! the counts in the tree, so the counts have to be true.

use crate::Refusal;
use crate::limits::TOO_MUCH;
use crate::objects::Reader;
use crate::page::{Page, Rect};
use crate::value::{Dict, ObjectId, Value};
use std::collections::HashSet;

const TREE: Refusal = Refusal("the file's page tree is damaged or ambiguous");
const SIZE: Refusal = Refusal("a page's size or rotation can't be read");

/// The attributes a page may take from the nodes above it.
#[derive(Clone, Copy, Default)]
struct Inherited {
    media: Option<Rect>,
    crop: Option<Rect>,
    rotate: Option<i64>,
}

struct Node {
    kids: std::vec::IntoIter<ObjectId>,
    passed_on: Inherited,
    declared: u64,
    before: usize,
}

pub(crate) fn pages(reader: &Reader, root: ObjectId) -> Result<Vec<Page>, Refusal> {
    let mut pages = Vec::new();
    let mut visited = HashSet::new();
    let mut open: Vec<Node> = Vec::new();
    let mut next = Some((root, Inherited::default()));
    loop {
        if let Some((id, inherited)) = next.take() {
            // A second visit is a loop, or one page standing in two places.
            if !visited.insert(id) {
                return Err(TREE);
            }
            if let Some(node) = enter(reader, id, inherited, &mut pages)? {
                open.push(node);
            }
            if open.len() > reader.limits.tree_depth || pages.len() > reader.limits.pages {
                return Err(TOO_MUCH);
            }
        }
        let Some(node) = open.last_mut() else {
            return Ok(pages);
        };
        match node.kids.next() {
            Some(kid) => next = Some((kid, node.passed_on)),
            None if node.declared == (pages.len() - node.before) as u64 => {
                open.pop();
            }
            None => return Err(TREE),
        }
    }
}

/// Reads one node: a page is added to `pages`, a branch is returned.
fn enter(
    reader: &Reader,
    id: ObjectId,
    mut inherited: Inherited,
    pages: &mut Vec<Page>,
) -> Result<Option<Node>, Refusal> {
    let object = reader.object(id)?.ok_or(TREE)?;
    let dict = match &object.value {
        Value::Dict(dict) if dict.sound() && !object.is_stream => dict,
        _ => return Err(TREE),
    };
    if let Some(found) = rect(reader, dict, b"MediaBox")? {
        inherited.media = Some(found);
    }
    if let Some(found) = rect(reader, dict, b"CropBox")? {
        inherited.crop = Some(found);
    }
    if let Some(found) = number(reader, dict.get(b"Rotate"))? {
        inherited.rotate = Some(whole(found)?);
    }
    let kind = dict.name(b"Type");
    let Some(kids) = dict.get(b"Kids") else {
        if kind.is_some_and(|kind| kind != b"Page") {
            return Err(TREE);
        }
        pages.push(leaf(reader, id, dict, inherited, pages.len())?);
        return Ok(None);
    };
    if kind == Some(b"Page") {
        return Err(TREE);
    }
    Ok(Some(Node {
        kids: references(reader, kids)?.into_iter(),
        passed_on: inherited,
        declared: dict.count(b"Count").ok_or(TREE)?,
        before: pages.len(),
    }))
}

fn references(reader: &Reader, kids: &Value) -> Result<Vec<ObjectId>, Refusal> {
    let resolved = reader.resolve(kids)?;
    let Value::Array(array) = resolved.value() else {
        return Err(TREE);
    };
    let ids = array.items.iter().map(|item| match item.value {
        Value::Ref(id) => Ok(id),
        _ => Err(TREE),
    });
    ids.collect()
}

fn leaf(
    reader: &Reader,
    id: ObjectId,
    dict: &Dict,
    inherited: Inherited,
    number_of: usize,
) -> Result<Page, Refusal> {
    let media = inherited.media.ok_or(SIZE)?;
    let crop = match inherited.crop {
        Some(crop) => crop.within(media).ok_or(SIZE)?,
        None => media,
    };
    if !media.has_area() {
        return Err(SIZE);
    }
    let rotate = inherited.rotate.unwrap_or(0).rem_euclid(360);
    let user_unit = number(reader, dict.get(b"UserUnit"))?.unwrap_or(1.0);
    if rotate % 90 != 0 || !(user_unit > 0.0 && user_unit <= 1e6) {
        return Err(SIZE);
    }
    Ok(Page {
        number: number_of,
        id,
        media,
        crop,
        rotate: rotate as u16,
        user_unit,
    })
}

fn whole(value: f64) -> Result<i64, Refusal> {
    let whole = value.fract() == 0.0 && value.abs() < 1e9;
    whole.then_some(value as i64).ok_or(SIZE)
}

/// A finite number, direct or referred to. `None` where absent or null.
fn number(reader: &Reader, value: Option<&Value>) -> Result<Option<f64>, Refusal> {
    let Some(value) = value else { return Ok(None) };
    let resolved = reader.resolve(value)?;
    let number = match *resolved.value() {
        Value::Null => return Ok(None),
        Value::Int(number) => number as f64,
        Value::Real(number) => number,
        _ => return Err(SIZE),
    };
    // Far beyond any page, and small enough to write out in full.
    (number.abs() < 1e7).then_some(Some(number)).ok_or(SIZE)
}

fn rect(reader: &Reader, dict: &Dict, key: &[u8]) -> Result<Option<Rect>, Refusal> {
    let Some(value) = dict.get(key) else {
        return Ok(None);
    };
    let resolved = reader.resolve(value)?;
    let array = match resolved.value() {
        Value::Null => return Ok(None),
        Value::Array(array) if array.items.len() == 4 => array,
        _ => return Err(SIZE),
    };
    let mut corners = [0.0; 4];
    for (corner, item) in corners.iter_mut().zip(&array.items) {
        *corner = number(reader, Some(&item.value))?.ok_or(SIZE)?;
    }
    Ok(Some(Rect::between(corners)))
}
