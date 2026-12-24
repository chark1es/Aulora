//! What PDFium shows of a page: each attribute from the first dictionary up
//! `/Parent` that has the key at all, a null included. The page tree is read
//! through `/Kids`; where the two could differ, they are compared.

use crate::Refusal;
use crate::objects::Reader;
use crate::page::{Page, Rect};
use crate::tree::{TREE, rect};
use crate::value::{Dict, ObjectId, Value};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What one dictionary says: `None` where it hasn't the key, `Some(None)`
/// where what it has can't be used and ends the search.
struct Own {
    media: Option<Option<Rect>>,
    crop: Option<Option<Rect>>,
    rotate: Option<Option<f64>>,
    parent: Option<ObjectId>,
}

/// PDFium's size for a page whose box it can't use.
const LETTER: [f64; 4] = [0.0, 0.0, 612.0, 792.0];

/// For one attribute, what a search from each node above a page comes to and
/// how many dictionaries it reads. Pages share the nodes above them, and going
/// up from each anew would cost pages times depth.
type Memo<T> = HashMap<ObjectId, (Option<T>, usize)>;

#[derive(Default)]
pub(crate) struct Parents {
    read: Dictionaries,
    media: Memo<Rect>,
    crop: Memo<Rect>,
    rotate: Memo<f64>,
}

#[derive(Default)]
struct Dictionaries(HashMap<ObjectId, Rc<Own>>);

/// Whether `key` is present, and if so what `value` makes of it: `None` in the
/// inner place for a null, which ends PDFium's search. A value `value` can't
/// use is refused, since PDFium may still make something of it.
fn said<T>(
    reader: &Reader,
    dict: &Dict,
    key: &[u8],
    value: impl FnOnce(&Value) -> Option<T>,
) -> Result<Option<Option<T>>, Refusal> {
    let Some(found) = dict.get(key) else {
        return Ok(None);
    };
    if let Value::Ref(id) = found
        && reader.object(*id)?.is_none()
    {
        return Ok(None);
    }
    match reader.resolve(found)?.value() {
        Value::Null => Ok(Some(None)),
        found => value(found).map(|used| Some(Some(used))).ok_or(TREE),
    }
}

impl Dictionaries {
    fn own(&mut self, reader: &Reader, id: ObjectId) -> Result<Rc<Own>, Refusal> {
        if let Some(own) = self.0.get(&id) {
            return Ok(own.clone());
        }
        let object = reader.object(id)?.ok_or(TREE)?;
        let Value::Dict(dict) = &object.value else {
            return Err(TREE);
        };
        let boxed = |key| -> Result<_, Refusal> {
            said(reader, dict, key, |_| {
                rect(reader, dict, key).ok().flatten()
            })
        };
        let parent = match dict.get(b"Parent") {
            None | Some(Value::Null) => None,
            Some(&Value::Ref(parent)) => Some(parent),
            Some(_) => return Err(TREE),
        };
        let own = Rc::new(Own {
            media: boxed(b"MediaBox")?,
            crop: boxed(b"CropBox")?,
            rotate: said(reader, dict, b"Rotate", |value| match *value {
                Value::Int(turn) => Some(turn as f64),
                Value::Real(turn) => Some(turn),
                _ => None,
            })?,
            parent,
        });
        self.0.insert(id, own.clone());
        Ok(own)
    }

    fn find<T: Copy>(
        &mut self,
        reader: &Reader,
        page: ObjectId,
        memo: &mut Memo<T>,
        key: impl Fn(&Own) -> Option<Option<T>>,
    ) -> Result<Option<T>, Refusal> {
        let (mut path, mut visited) = (Vec::new(), HashSet::new());
        let (mut next, mut found, mut above) = (Some(page), None, 0);
        while let Some(id) = next.filter(|&id| visited.insert(id)) {
            if let Some(&(known, steps)) = memo.get(&id) {
                (found, above) = (known, steps);
                break;
            }
            path.push(id);
            if path.len() > reader.limits.tree_depth + 1 {
                return Err(TREE);
            }
            let own = self.own(reader, id)?;
            if let Some(said) = key(&own) {
                found = said;
                break;
            }
            next = own.parent;
        }
        if path.len() + above > reader.limits.tree_depth + 1 {
            return Err(TREE);
        }
        // The page itself is not asked about again.
        for (nth, &id) in path.iter().enumerate().skip(1) {
            memo.insert(id, (found, path.len() - nth + above));
        }
        Ok(found)
    }
}

impl Parents {
    /// Whether PDFium shows the page as the tree says it is.
    pub(crate) fn agree(&mut self, reader: &Reader, page: &Page) -> Result<bool, Refusal> {
        let usable = |found: Option<Rect>| found.filter(|r| r.has_area());
        let media = usable(
            self.read
                .find(reader, page.id, &mut self.media, |own| own.media)?,
        );
        let media = media.unwrap_or_else(|| Rect::between(LETTER));
        let crop = usable(
            self.read
                .find(reader, page.id, &mut self.crop, |own| own.crop)?,
        );
        let crop = crop.map_or(Some(media), |crop| crop.within(media));
        let turn = self
            .read
            .find(reader, page.id, &mut self.rotate, |own| own.rotate)?
            .unwrap_or(0.0);
        let turn = (turn as i64).rem_euclid(360);
        Ok(media == page.media && crop == Some(page.crop) && turn == i64::from(page.rotate))
    }
}
