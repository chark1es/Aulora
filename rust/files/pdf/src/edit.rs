//! Works out which objects are new and which page objects are rewritten. A
//! page is rewritten as it was but for `/Annots`; an array it referred to is
//! left alone, since other pages may refer to it too. A mark that is taken off
//! goes from the array, and its objects stay where they are.

use crate::Refusal;
use crate::annot;
use crate::lex::Lexer;
use crate::limits::TOO_MUCH;
use crate::listed;
use crate::mark::{Gone, Mark, NAME_TAKEN};
use crate::objects::{Object, Reader};
use crate::page::Page;
use crate::parse::{DAMAGED, Parser};
use crate::value::{Array, Dict, ObjectId, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

pub(crate) const STRAY: Refusal = Refusal("the page holds something that readers take differently");

const MISSING: Refusal = Refusal("the mark isn't there any more");
const OTHER: Refusal = Refusal("somebody changed the mark");
const FIXED: Refusal = Refusal("this can't be taken off the page");
const ANSWERED: Refusal = Refusal("somebody has answered this comment");

/// What people put on a page to say something about it. Links, form fields and the like belong to
/// the document.
const MARKS: [&[u8]; 14] = [
    b"Text",
    b"Highlight",
    b"Ink",
    b"Underline",
    b"StrikeOut",
    b"Squiggly",
    b"FreeText",
    b"Line",
    b"Square",
    b"Circle",
    b"Polygon",
    b"PolyLine",
    b"Stamp",
    b"Caret",
];
/// The flags for one that is read only or locked.
const HELD: i64 = 64 | 128;

/// An annotation whose name was asked for.
struct Named {
    /// Its place in the array.
    at: usize,
    name: String,
    text: Option<String>,
    /// Nothing says that it has to stay.
    may_go: bool,
    /// The window that it opens in.
    popup: Option<ObjectId>,
}

/// A page's annotations as they are.
#[derive(Default)]
struct Annotations {
    /// The bytes between the brackets.
    inner: Vec<u8>,
    /// Where each stands in them, and its object if it has one.
    items: Vec<(Range<usize>, Option<ObjectId>)>,
    named: Vec<Named>,
    /// Those that another one answers.
    answered: HashSet<ObjectId>,
}

impl Annotations {
    /// The bytes between the brackets without these, and how many are left.
    fn without(&self, gone: &[&Gone]) -> Result<(Vec<u8>, usize), Refusal> {
        let mut cut = BTreeSet::new();
        for gone in gone {
            let mut found = self.named.iter().filter(|own| own.name == gone.name);
            // Nobody can say which of two was meant.
            let (Some(own), None) = (found.next(), found.next()) else {
                return Err(MISSING);
            };
            if own.text != gone.text {
                return Err(OTHER);
            }
            if !own.may_go {
                return Err(FIXED);
            }
            let id = self.items[own.at].1;
            if id.is_some_and(|id| self.answered.contains(&id)) {
                return Err(ANSWERED);
            }
            cut.insert(own.at);
            // Without its comment the window would stand there empty.
            let window = |popup: ObjectId| {
                let mut items = self.items.iter();
                items.position(|(_, id)| *id == Some(popup))
            };
            cut.extend(own.popup.and_then(window));
        }
        let mut inner = Vec::with_capacity(self.inner.len());
        let mut from = 0;
        for at in &cut {
            let span = &self.items[*at].0;
            inner.extend_from_slice(&self.inner[from..span.start]);
            // What stood on both sides doesn't grow together.
            inner.push(b' ');
            from = span.end;
        }
        inner.extend_from_slice(&self.inner[from..]);
        Ok((inner, self.items.len() - cut.len()))
    }
}

pub(crate) struct PageChange {
    pub page: ObjectId,
    /// Which one it is, from zero.
    pub number: usize,
    /// What is left of the array between its brackets, and so many annotations.
    pub kept: Vec<u8>,
    pub count: usize,
    /// The names of those that are taken off.
    pub gone: Vec<String>,
    /// Indices into the marks, with the annotation made for each.
    pub added: Vec<(usize, ObjectId)>,
}

pub(crate) struct Changes {
    pub objects: Vec<(ObjectId, Vec<u8>)>,
    pub pages: Vec<PageChange>,
    pub added: Vec<ObjectId>,
    /// The first object number still free.
    pub next: u32,
}

struct Planner<'r, 'a, 'h> {
    reader: &'r Reader<'a>,
    /// The names asked for; an annotation's own is kept only if it is one.
    wanted: HashSet<&'h str>,
    /// Arrays already read, since pages may share one.
    shared: HashMap<ObjectId, Rc<Annotations>>,
    changes: Changes,
    appended: u64,
}

pub(crate) fn plan(
    reader: &Reader,
    pages: &[Page],
    marks: &[Mark],
    gone: &[Gone],
    next: u32,
) -> Result<Changes, Refusal> {
    let mut by_page: BTreeMap<usize, (Vec<usize>, Vec<&Gone>)> = BTreeMap::new();
    for (i, mark) in marks.iter().enumerate() {
        by_page.entry(mark.page()).or_default().0.push(i);
    }
    for one in gone {
        by_page.entry(one.page).or_default().1.push(one);
    }
    let names = marks.iter().map(Mark::name);
    let mut planner = Planner {
        reader,
        wanted: names
            .chain(gone.iter().map(|one| one.name.as_str()))
            .collect(),
        shared: HashMap::new(),
        changes: Changes {
            objects: Vec::new(),
            pages: Vec::new(),
            added: Vec::new(),
            next,
        },
        appended: 0,
    };
    for (page, (wanted, gone)) in by_page {
        planner.page(&pages[page], &wanted, marks, &gone)?;
    }
    Ok(planner.changes)
}

impl Planner<'_, '_, '_> {
    fn number(&mut self) -> Result<ObjectId, Refusal> {
        let number = self.changes.next;
        self.changes.next = number.checked_add(1).ok_or(TOO_MUCH)?;
        Ok(ObjectId {
            number,
            generation: 0,
        })
    }

    fn put(&mut self, id: ObjectId, body: Vec<u8>) -> Result<(), Refusal> {
        self.appended = self.appended.saturating_add(body.len() as u64 + 64);
        if self.appended > self.reader.limits.appended {
            return Err(TOO_MUCH);
        }
        self.changes.objects.push((id, body));
        Ok(())
    }

    fn page(
        &mut self,
        page: &Page,
        wanted: &[usize],
        marks: &[Mark],
        gone: &[&Gone],
    ) -> Result<(), Refusal> {
        let object = self.reader.object(page.id)?.ok_or(DAMAGED)?;
        let Value::Dict(dict) = &object.value else {
            return Err(DAMAGED);
        };
        if object.value.strays() {
            return Err(STRAY);
        }
        let before = self.annotations(&object, dict)?;
        let (kept, count) = before.without(gone)?;
        let mut added = Vec::with_capacity(wanted.len());
        for &i in wanted {
            let mark = &marks[i];
            if before.named.iter().any(|own| own.name == mark.name()) {
                return Err(NAME_TAKEN);
            }
            let (annotation, appearance) = (self.number()?, self.number()?);
            let made = annot::annotation(mark, page, appearance);
            self.put(annotation, made)?;
            self.put(appearance, annot::appearance(mark, page))?;
            self.changes.added.extend([annotation, appearance]);
            added.push((i, annotation));
        }
        let body = rewrite(self.reader.source(&object), dict, &kept, &added);
        // With the array inside it the page must still be one that opens.
        Parser::new(Lexer::new(&body, 0), &self.reader.limits).item()?;
        self.put(page.id, body)?;
        self.changes.pages.push(PageChange {
            page: page.id,
            number: page.number,
            kept,
            count,
            gone: gone.iter().map(|one| one.name.clone()).collect(),
            added,
        });
        Ok(())
    }

    /// What `/Annots` holds now, wherever the array is.
    fn annotations(&mut self, page: &Object, dict: &Dict) -> Result<Rc<Annotations>, Refusal> {
        match dict.get(b"Annots") {
            None | Some(Value::Null) => Ok(Rc::default()),
            Some(Value::Array(array)) => {
                let source = self.reader.source(page);
                Ok(Rc::new(self.read(source, array)?))
            }
            Some(&Value::Ref(id)) => {
                if let Some(found) = self.shared.get(&id) {
                    return Ok(found.clone());
                }
                let found = match self.reader.object(id)? {
                    None => Annotations::default(),
                    Some(object) if !object.closed => return Err(STRAY),
                    Some(object) => match &object.value {
                        Value::Null => Annotations::default(),
                        Value::Array(array) => self.read(self.reader.source(&object), array)?,
                        _ => return Err(DAMAGED),
                    },
                };
                let found = Rc::new(found);
                self.shared.insert(id, found.clone());
                Ok(found)
            }
            Some(_) => Err(DAMAGED),
        }
    }

    fn read(&self, source: &[u8], array: &Array) -> Result<Annotations, Refusal> {
        let start = array.span.start + 1;
        let (mut items, mut named) = (Vec::with_capacity(array.items.len()), Vec::new());
        let mut answered = HashSet::new();
        for (at, item) in array.items.iter().enumerate() {
            // A direct annotation is copied into the page with the array.
            if item.value.strays() {
                return Err(STRAY);
            }
            let id = match item.value {
                Value::Ref(id) => Some(id),
                _ => None,
            };
            items.push((item.span.start - start..item.span.end - start, id));
            let resolved = self.reader.resolve(&item.value)?;
            let Value::Dict(annotation) = resolved.value() else {
                continue;
            };
            if let Some(&Value::Ref(id)) = annotation.get(b"IRT") {
                answered.insert(id);
            }
            if let Some(name) = annotation.get(b"NM")
                && let Value::Text(name) = self.reader.resolve(name)?.value()
            {
                let name = annot::read_text(name);
                if self.wanted.contains(name.as_str()) {
                    let kind = annotation.name(b"Subtype").unwrap_or_default();
                    let is_held = listed::flags(annotation) & HELD != 0;
                    named.push(Named {
                        at,
                        name,
                        text: listed::text(self.reader, annotation, b"Contents"),
                        may_go: MARKS.contains(&kind) && !is_held,
                        popup: match annotation.get(b"Popup") {
                            Some(&Value::Ref(id)) => Some(id),
                            _ => None,
                        },
                    });
                }
            }
        }
        Ok(Annotations {
            inner: source[start..array.span.end - 1].to_vec(),
            items,
            named,
            answered,
        })
    }
}

/// The page dictionary with `/Annots` holding what it held and the new
/// references; every other byte is as it was.
fn rewrite(source: &[u8], page: &Dict, inner: &[u8], added: &[(usize, ObjectId)]) -> Vec<u8> {
    let mut array = b"[".to_vec();
    array.extend_from_slice(inner);
    for (_, id) in added {
        // A new line, so that a comment at the end can't swallow it.
        array.extend_from_slice(b"\n");
        array.extend_from_slice(annot::reference(*id).as_bytes());
    }
    array.push(b']');
    let span = page.span.clone();
    let (cut, before, after) = match page.item(b"Annots") {
        Some(item) => (item.span.clone(), &b""[..], &b""[..]),
        None => (span.end - 2..span.end - 2, &b"\n/Annots "[..], &b"\n"[..]),
    };
    [
        &source[span.start..cut.start],
        before,
        &array,
        after,
        &source[cut.end..span.end],
    ]
    .concat()
}
