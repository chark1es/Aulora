//! A copy whose annotations are part of the pages: every reader shows them
//! alike and none can take them off by accident. Like an edit it is the file as
//! it was and an update after it, so the original can still be had from it.

use crate::limits::{Limits, TOO_MUCH};
use crate::listed::{self, UNSEEN, flags};
use crate::objects::{Object, Reader, Resolved};
use crate::page::{Page, Rect};
use crate::parse::{DAMAGED, Parser};
use crate::text::decode::{self, Room};
use crate::text::interpret::{Token, Tokens};
use crate::text::matrix::Matrix;
use crate::value::{Dict, ObjectId, Value};
use crate::{Document, Refusal, annot, lex, mark, tree, update, verify};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt::Write;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flatten {
    /// Draw the pictures of comments too, and marks that somebody has written
    /// something to or answered. Those words can then no longer be opened, so
    /// all of these are left as they are unless this is set.
    pub comments: bool,
}

#[derive(Debug)]
pub struct Flattened {
    pub bytes: Vec<u8>,
    /// Annotations drawn into the pages.
    pub drawn: usize,
    /// Annotations left as they were: links, form fields, hidden ones, comments
    /// and marks with words of their own unless asked for, and any that say
    /// nothing of how they look.
    pub kept: usize,
}

const UNEVEN: Refusal = Refusal("a page's content can't safely be added to");
const NO_ROTATE: i64 = 16;

/// An annotation's appearance and where it goes.
struct Drawing {
    form: ObjectId,
    place: Matrix,
}

fn matrix(reader: &Reader, dict: &Dict) -> Option<Matrix> {
    let Some(value) = dict.get(b"Matrix") else {
        return Some(Matrix::NONE);
    };
    let resolved = reader.resolve(value).ok()?;
    let Value::Array(array) = resolved.value() else {
        return None;
    };
    let mut found = [0.0; 6];
    if array.items.len() != found.len() {
        return None;
    }
    for (to, item) in found.iter_mut().zip(&array.items) {
        *to = match item.value {
            Value::Int(number) => number as f64,
            Value::Real(number) if number.is_finite() => number,
            _ => return None,
        };
    }
    Some(Matrix(found))
}

/// The form that shows an annotation as it is now.
fn normal(reader: &Reader, dict: &Dict) -> Option<ObjectId> {
    let resolved = reader.resolve(dict.get(b"AP")?).ok()?;
    let Value::Dict(appearances) = resolved.value() else {
        return None;
    };
    let normal = appearances.get(b"N")?;
    let resolved = reader.resolve(normal).ok()?;
    match (&resolved, normal) {
        (Resolved::Object(object), &Value::Ref(id)) if object.is_stream => return Some(id),
        _ => {}
    }
    // One for each state the annotation can be in.
    let Value::Dict(states) = resolved.value() else {
        return None;
    };
    match states.get(dict.name(b"AS")?)? {
        &Value::Ref(id) => Some(id),
        _ => None,
    }
}

/// Whether an annotation has words that its picture doesn't show, or is an
/// answer to another one.
fn speaks(reader: &Reader, dict: &Dict) -> bool {
    match dict.name(b"Subtype") {
        Some(b"Text") => true,
        // Its words are what it shows.
        Some(b"FreeText") => dict.has(b"IRT"),
        _ => {
            let words = listed::text(reader, dict, b"Contents");
            let said = words.is_some_and(|words| !words.trim().is_empty());
            said || dict.has(b"RC") || dict.has(b"IRT")
        }
    }
}

/// How to draw an annotation as readers do (the specification's algorithm for
/// appearance streams), or None to leave it.
fn drawing(reader: &Reader, page: &Page, dict: &Dict, asked: Flatten) -> Option<Drawing> {
    let kind = dict.name(b"Subtype")?;
    let left = matches!(kind, b"Widget" | b"Popup" | b"Link");
    let left = left || (!asked.comments && speaks(reader, dict));
    let turned = flags(dict) & NO_ROTATE != 0 && page.rotate != 0;
    if left || turned || flags(dict) & UNSEEN != 0 || dict.has(b"OC") {
        return None;
    }
    let form = normal(reader, dict)?;
    let object = reader.object(form).ok()??;
    let Value::Dict(stream) = &object.value else {
        return None;
    };
    if !object.is_stream || stream.name(b"Subtype") != Some(b"Form") {
        return None;
    }
    let own = matrix(reader, stream)?;
    let boxed = tree::rect(reader, stream, b"BBox").ok()??;
    let rect = tree::rect(reader, dict, b"Rect").ok()??;
    let corners = [
        (boxed.left, boxed.bottom),
        (boxed.right, boxed.bottom),
        (boxed.left, boxed.top),
        (boxed.right, boxed.top),
    ];
    let shown = mark::around(corners.iter().map(|&(x, y)| own.apply(x, y)));
    fits(shown, rect).map(|place| Drawing { form, place })
}

/// What moves and scales one rectangle onto another.
fn fits(from: Rect, to: Rect) -> Option<Matrix> {
    if !from.has_area() || !to.has_area() {
        return None;
    }
    let across = (to.right - to.left) / (from.right - from.left);
    let up = (to.top - to.bottom) / (from.top - from.bottom);
    let place = [
        across,
        0.0,
        0.0,
        up,
        to.left - from.left * across,
        to.bottom - from.bottom * up,
    ];
    let sound = place.iter().all(|n| n.is_finite() && n.abs() < 1e7);
    // Written to five places, a smaller scale would be another.
    (sound && across > 1e-3 && up > 1e-3).then_some(Matrix(place))
}

/// A dictionary as it was but for the entries given.
fn with(source: &[u8], dict: &Dict, set: &[(&[u8], Vec<u8>)]) -> Vec<u8> {
    let end = dict.span.end - 2;
    let mut cuts: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    for (key, value) in set {
        match dict.item(key) {
            Some(item) => {
                // A blank in front: `/Contents[` may stand without one.
                let value = [&b" "[..], value.as_slice()].concat();
                cuts.push((item.span.start, item.span.end, value));
            }
            None => {
                let value = [&b"\n/"[..], *key, b" ", value.as_slice(), b"\n"].concat();
                cuts.push((end, end, value));
            }
        }
    }
    cuts.sort_by_key(|cut| (cut.0, cut.1));
    let (mut made, mut at) = (Vec::new(), dict.span.start);
    for (start, stop, value) in cuts {
        made.extend_from_slice(&source[at..start]);
        made.extend(value);
        at = stop;
    }
    made.extend_from_slice(&source[at..dict.span.end]);
    made
}

struct Writer<'r, 'a> {
    reader: &'r Reader<'a>,
    room: Room,
    next: u32,
    objects: Vec<(ObjectId, Vec<u8>)>,
    appended: u64,
}

impl Writer<'_, '_> {
    fn put(&mut self, id: ObjectId, body: Vec<u8>) -> Result<(), Refusal> {
        self.appended = self.appended.saturating_add(body.len() as u64 + 64);
        if self.appended > self.reader.limits.appended {
            return Err(TOO_MUCH);
        }
        self.objects.push((id, body));
        Ok(())
    }

    fn stream(&mut self, content: &str) -> Result<ObjectId, Refusal> {
        let id = ObjectId {
            number: self.next,
            generation: 0,
        };
        self.next = self.next.checked_add(1).ok_or(TOO_MUCH)?;
        let length = content.len();
        let body = format!("<< /Length {length} >>\nstream\n{content}\nendstream");
        self.put(id, body.into_bytes())?;
        Ok(id)
    }

    /// The page's content streams as an array's inside, and how many graphics
    /// states they leave saved.
    fn contents(&self, page: &Object, dict: &Dict) -> Result<(Vec<u8>, usize), Refusal> {
        let Some(value) = dict.get(b"Contents") else {
            return Ok((Vec::new(), 0));
        };
        let resolved = self.reader.resolve(value)?;
        let (inner, streams) = match resolved.value() {
            Value::Null => return Ok((Vec::new(), 0)),
            Value::Array(array) => {
                let source = match &resolved {
                    Resolved::Object(object) => self.reader.source(object),
                    Resolved::Direct(_) => self.reader.source(page),
                };
                let inner = source[array.span.start + 1..array.span.end - 1].to_vec();
                let streams = array.items.iter().map(|i| i.value.clone());
                (inner, streams.collect::<Vec<_>>())
            }
            _ => match value {
                &Value::Ref(id) => (annot::reference(id).into_bytes(), vec![value.clone()]),
                _ => return Err(DAMAGED),
            },
        };
        let mut content = Vec::new();
        for stream in &streams {
            let Resolved::Object(object) = self.reader.resolve(stream)? else {
                return Err(UNEVEN);
            };
            content.extend(decode::stream(self.reader, &object, &self.room).ok_or(UNEVEN)?);
            content.push(b'\n');
        }
        Ok((inner, left_open(&content, &self.reader.limits)?))
    }

    /// The page's resources with the forms added, and the name each has.
    fn resources(
        &self,
        page: &Object,
        dict: &Dict,
        drawings: &[Drawing],
    ) -> Result<(Vec<u8>, Vec<String>), Refusal> {
        let held = found(self.reader, dict)?;
        let empty = b"<< >>".to_vec();
        let (source, own) = match &held {
            Some(Held::Object(object)) => (self.reader.source(object), object_dict(object)?),
            Some(Held::Inside(node)) => {
                let outer = object_dict(node)?;
                let inside = outer.get(b"Resources");
                let Some(Value::Dict(inside)) = inside else {
                    return Err(DAMAGED);
                };
                (self.reader.source(node), inside.clone())
            }
            Some(Held::Own) => {
                let Some(Value::Dict(inside)) = dict.get(b"Resources") else {
                    return Err(DAMAGED);
                };
                (self.reader.source(page), inside.clone())
            }
            None => (empty.as_slice(), parsed(&empty, &self.reader.limits)?),
        };
        if !own.sound() {
            return Err(DAMAGED);
        }
        let outside = match own.get(b"XObject") {
            Some(Value::Ref(id)) => self.reader.object(*id)?,
            _ => None,
        };
        let (forms_source, forms) = match (&outside, own.get(b"XObject")) {
            (Some(object), _) => (self.reader.source(object), object_dict(object)?),
            (None, Some(Value::Dict(forms))) => (source, forms.clone()),
            (None, None | Some(Value::Null | Value::Ref(_))) => {
                (empty.as_slice(), parsed(&empty, &self.reader.limits)?)
            }
            _ => return Err(DAMAGED),
        };
        if !forms.sound() {
            return Err(DAMAGED);
        }
        let taken: HashSet<&[u8]> = forms.entries.iter().map(|(k, _)| k.as_slice()).collect();
        let free = (0..).map(|n: u32| format!("Aulora{n}"));
        let free = free.filter(|name| !taken.contains(name.as_bytes()));
        let names: Vec<String> = free.take(drawings.len()).collect();
        let set: Vec<(&[u8], Vec<u8>)> = names
            .iter()
            .zip(drawings)
            .map(|(name, d)| (name.as_bytes(), annot::reference(d.form).into_bytes()))
            .collect();
        let forms = with(forms_source, &forms, &set);
        Ok((with(source, &own, &[(b"XObject", forms)]), names))
    }
}

fn object_dict(object: &Object) -> Result<Dict, Refusal> {
    match &object.value {
        Value::Dict(dict) => Ok(dict.clone()),
        _ => Err(DAMAGED),
    }
}

fn parsed(bytes: &[u8], limits: &Limits) -> Result<Dict, Refusal> {
    match Parser::new(lex::Lexer::new(bytes, 0), limits).item()?.value {
        Value::Dict(dict) => Ok(dict),
        _ => Err(DAMAGED),
    }
}

/// Where a page's resources are written.
enum Held {
    Object(Object),
    /// In the dictionary of a node above the page.
    Inside(Object),
    /// In the page itself.
    Own,
}

fn found(reader: &Reader, page: &Dict) -> Result<Option<Held>, Refusal> {
    let mut above: Option<Object> = None;
    for _ in 0..reader.limits.tree_depth {
        let node = match &above {
            Some(object) => object_dict(object)?,
            None => page.clone(),
        };
        match node.get(b"Resources") {
            None | Some(Value::Null) => {}
            Some(&Value::Ref(id)) => return Ok(reader.object(id)?.map(Held::Object)),
            Some(Value::Dict(_)) => {
                return Ok(Some(above.map_or(Held::Own, Held::Inside)));
            }
            Some(_) => return Err(DAMAGED),
        }
        let Some(&Value::Ref(parent)) = node.get(b"Parent") else {
            return Ok(None);
        };
        above = reader.object(parent)?;
        if above.is_none() {
            return Ok(None);
        }
    }
    Err(TOO_MUCH)
}

/// The graphics states some content leaves saved. Content that restores more
/// than it saved would undo what is put in front of it.
fn left_open(content: &[u8], limits: &Limits) -> Result<usize, Refusal> {
    let mut open = 0usize;
    let mut tokens = Tokens::new(content, limits);
    let mut steps = 0;
    while let Some(token) = tokens.next() {
        steps += 1;
        if steps > limits.steps {
            return Err(TOO_MUCH);
        }
        match token {
            Token::Word(b"q") => open += 1,
            Token::Word(b"Q") => open = open.checked_sub(1).ok_or(UNEVEN)?,
            Token::Word(b"ID") => tokens.picture(),
            Token::Damage => return Err(UNEVEN),
            _ => {}
        }
    }
    Ok(open)
}

/// What becomes of one page's annotations.
struct Sorted {
    drawings: Vec<Drawing>,
    /// The array as it must be written.
    left: Vec<u8>,
    kept: usize,
}

fn sorted(
    reader: &Reader,
    page: &Page,
    object: &Object,
    dict: &Dict,
    asked: Flatten,
) -> Result<Option<Sorted>, Refusal> {
    let Some(value) = dict.get(b"Annots") else {
        return Ok(None);
    };
    let resolved = reader.resolve(value)?;
    let Value::Array(array) = resolved.value() else {
        return Ok(None);
    };
    let source = match &resolved {
        Resolved::Object(own) => reader.source(own),
        Resolved::Direct(_) => reader.source(object),
    };
    // What somebody has answered stays, or nobody would know what the answer is to.
    let mut answered = HashSet::new();
    for item in array.items.iter().filter(|_| !asked.comments) {
        if let Value::Dict(own) = reader.resolve(&item.value)?.value()
            && let Some(&Value::Ref(to)) = own.get(b"IRT")
        {
            answered.insert(to);
        }
    }
    let (mut drawings, mut gone) = (Vec::new(), HashSet::new());
    for (at, item) in array.items.iter().enumerate() {
        if matches!(&item.value, Value::Ref(id) if answered.contains(id)) {
            continue;
        }
        let annotation = reader.resolve(&item.value)?;
        let Value::Dict(annotation) = annotation.value() else {
            continue;
        };
        if let Some(drawing) = drawing(reader, page, annotation, asked) {
            drawings.push(drawing);
            gone.insert(at);
        }
    }
    if drawings.is_empty() {
        return Ok(None);
    }
    let taken: HashSet<ObjectId> = gone
        .iter()
        .filter_map(|&at| match array.items[at].value {
            Value::Ref(id) => Some(id),
            _ => None,
        })
        .collect();
    let (mut left, mut kept) = (b"[".to_vec(), 0);
    for (at, item) in array.items.iter().enumerate() {
        // The window that belonged to one goes with it.
        let popup = match reader.resolve(&item.value)?.value() {
            Value::Dict(dict) if dict.name(b"Subtype") == Some(b"Popup") => dict
                .get(b"Parent")
                .is_some_and(|p| matches!(p, Value::Ref(id) if taken.contains(id))),
            _ => false,
        };
        if !gone.contains(&at) && !popup {
            left.push(b'\n');
            left.extend_from_slice(&source[item.span.clone()]);
            kept += 1;
        }
    }
    left.push(b']');
    Ok(Some(Sorted {
        drawings,
        left,
        kept,
    }))
}

impl Document<'_> {
    /// The file with its annotations drawn into its pages. Nothing to draw
    /// gives it back as it is.
    pub fn flatten(&self, asked: Flatten) -> Result<Flattened, Refusal> {
        let reader = &self.reader;
        reader.budget.reset();
        let mut writer = Writer {
            reader,
            room: Room::new(reader),
            next: self.next,
            objects: Vec::new(),
            appended: 0,
        };
        let (mut drawn, mut kept, mut pages) = (0, 0, HashSet::new());
        for page in &self.pages {
            let object = reader.object(page.id)?.ok_or(DAMAGED)?;
            let dict = object_dict(&object)?;
            let Some(sorted) = sorted(reader, page, &object, &dict, asked)? else {
                kept += listed::values(reader, &dict).len();
                continue;
            };
            if object.value.strays() || !dict.sound() {
                return Err(crate::edit::STRAY);
            }
            drawn += sorted.drawings.len();
            kept += sorted.kept;
            let (inner, open) = writer.contents(&object, &dict)?;
            let (resources, names) = writer.resources(&object, &dict, &sorted.drawings)?;
            let mut after = "Q\n".repeat(open + 1);
            for (name, drawing) in names.iter().zip(&sorted.drawings) {
                let place = drawing.place.0.map(annot::number).join(" ");
                let _ = writeln!(after, "q {place} cm /{name} Do Q");
            }
            let (before, after) = (writer.stream("q")?, writer.stream(&after)?);
            let (before, after) = (annot::reference(before), annot::reference(after));
            let contents = [
                format!("[{before}\n").as_bytes(),
                &inner,
                format!("\n{after}]").as_bytes(),
            ]
            .concat();
            let set: [(&[u8], Vec<u8>); 3] = [
                (b"Contents", contents),
                (b"Resources", resources),
                (b"Annots", sorted.left),
            ];
            writer.put(page.id, with(reader.source(&object), &dict, &set))?;
            pages.insert(page.id);
        }
        if pages.is_empty() {
            return Ok(Flattened {
                bytes: reader.data.to_vec(),
                drawn,
                kept,
            });
        }
        let mut declared: Vec<ObjectId> = writer.objects.iter().map(|(id, _)| *id).collect();
        let written = update::append(reader, writer.objects, writer.next)?;
        declared.extend(written.xref_object);
        verify::flattened(self, &written.bytes, &pages, &declared, kept)?;
        Ok(Flattened {
            bytes: written.bytes,
            drawn,
            kept,
        })
    }
}
