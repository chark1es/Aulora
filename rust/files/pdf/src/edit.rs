//! Works out which objects are new and which page objects are rewritten. A
//! page is rewritten as it was but for `/Annots`; an array it referred to is
//! left alone, since other pages may refer to it too.

use crate::Refusal;
use crate::annot;
use crate::highlight::{Highlight, NAME_TAKEN};
use crate::lex::Lexer;
use crate::limits::TOO_MUCH;
use crate::objects::{Object, Reader};
use crate::page::Page;
use crate::parse::{DAMAGED, Parser};
use crate::value::{Array, Dict, ObjectId, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

const STRAY: Refusal = Refusal("the page holds something that readers take differently");

/// A page's annotations as they are.
#[derive(Default)]
pub(crate) struct Annotations {
    /// The bytes between the brackets.
    pub inner: Vec<u8>,
    pub count: usize,
    names: HashSet<String>,
}

pub(crate) struct PageChange {
    pub page: ObjectId,
    pub before: Rc<Annotations>,
    /// Indices into the highlights, with the annotation made for each.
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
    highlights: &[Highlight],
    next: u32,
) -> Result<Changes, Refusal> {
    let mut by_page: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, highlight) in highlights.iter().enumerate() {
        by_page.entry(highlight.page).or_default().push(i);
    }
    let mut planner = Planner {
        reader,
        wanted: highlights.iter().map(|h| h.name.as_str()).collect(),
        shared: HashMap::new(),
        changes: Changes {
            objects: Vec::new(),
            pages: Vec::new(),
            added: Vec::new(),
            next,
        },
        appended: 0,
    };
    for (page, wanted) in by_page {
        planner.page(&pages[page], &wanted, highlights)?;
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
        highlights: &[Highlight],
    ) -> Result<(), Refusal> {
        let object = self.reader.object(page.id)?.ok_or(DAMAGED)?;
        let Value::Dict(dict) = &object.value else {
            return Err(DAMAGED);
        };
        if object.value.strays() {
            return Err(STRAY);
        }
        let before = self.annotations(&object, dict)?;
        let mut added = Vec::with_capacity(wanted.len());
        for &i in wanted {
            let highlight = &highlights[i];
            if before.names.contains(&highlight.name) {
                return Err(NAME_TAKEN);
            }
            let (annotation, appearance) = (self.number()?, self.number()?);
            let made = annot::annotation(highlight, page.id, appearance);
            self.put(annotation, made)?;
            self.put(appearance, annot::appearance(highlight))?;
            self.changes.added.extend([annotation, appearance]);
            added.push((i, annotation));
        }
        let body = rewrite(self.reader.source(&object), dict, &before.inner, &added);
        // With the array inside it the page must still be one that opens.
        Parser::new(Lexer::new(&body, 0), &self.reader.limits).item()?;
        self.put(page.id, body)?;
        self.changes.pages.push(PageChange {
            page: page.id,
            before,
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
        let mut names = HashSet::new();
        for item in &array.items {
            // A direct annotation is copied into the page with the array.
            if item.value.strays() {
                return Err(STRAY);
            }
            let resolved = self.reader.resolve(&item.value)?;
            if let Value::Dict(annotation) = resolved.value()
                && let Some(name) = annotation.get(b"NM")
                && let Value::Text(name) = self.reader.resolve(name)?.value()
            {
                let name = annot::read_text(name);
                if self.wanted.contains(name.as_str()) {
                    names.insert(name);
                }
            }
        }
        let inner = &source[array.span.start + 1..array.span.end - 1];
        Ok(Annotations {
            inner: inner.to_vec(),
            count: array.items.len(),
            names,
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
