//! Highlights, ink and comments added to a PDF, or drawn into its pages, as an
//! incremental update: the output is the file given, byte for byte, followed by
//! the new objects and a cross-reference. It also reads a page's text.
//! Bytes in, bytes out. See `../../README.md`.
#![forbid(unsafe_code)]

mod alike;
mod annot;
mod blank;
mod checks;
mod edit;
mod filter;
mod flatten;
mod highlight;
mod history;
mod lex;
mod limits;
mod listed;
mod mark;
mod objects;
mod page;
mod parents;
mod parse;
mod scan;
mod section;
mod session;
mod text;
mod tree;
mod update;
mod value;
mod verify;
mod xref;

pub use blank::blank;
pub use flatten::{Flatten, Flattened};
pub use highlight::{Date, Highlight, Point, Quad};
pub use limits::Limits;
pub use listed::Annotation;
pub use mark::{Comment, Gone, Ink, Mark, Seen};
pub use page::{Page, Rect};
pub use session::Session;
pub use text::{Glyph, PageText};
pub use value::ObjectId;

use objects::Reader;
use value::Value;

/// Why something was not done. The message can be shown to a user: it is one
/// of a fixed set and carries nothing from the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Refusal(pub &'static str);

/// Writers have repeated a catalog's `/PageMode`; only what is read here has
/// to stand once.
fn unambiguous(catalog: &value::Dict) -> bool {
    let read: [&[u8]; 3] = [b"Pages", b"AcroForm", b"NeedsRendering"];
    !catalog.stray && !read.iter().any(|key| catalog.repeated(key))
}

/// The file must start with its header: every offset in it counts from there.
fn header(bytes: &[u8]) -> Result<(), Refusal> {
    let found = bytes.starts_with(b"%PDF-");
    found.then_some(()).ok_or(Refusal("not a PDF"))
}

#[derive(Debug)]
pub struct Applied {
    pub bytes: Vec<u8>,
    /// Objects the update adds, and those it writes anew: the marked
    /// pages.
    pub added: Vec<ObjectId>,
    pub replaced: Vec<ObjectId>,
}

/// A file that may be added to.
pub struct Document<'a> {
    reader: Reader<'a>,
    pages: Vec<Page>,
    /// The first object number that is free and nothing refers to.
    next: u32,
}

impl<'a> Document<'a> {
    /// Reads the cross-reference, every object and the page tree, and refuses
    /// a file that must not or can't safely be appended to.
    pub fn open(bytes: &'a [u8], limits: Limits) -> Result<Self, Refusal> {
        if bytes.len() as u64 > limits.input {
            return Err(Refusal("the file is too large to edit"));
        }
        let reader = Reader::open(bytes, limits)?;
        let next = checks::sweep(&reader)?;
        let root = {
            let object = reader.object(reader.xref.root)?;
            let object = object.ok_or(parse::DAMAGED)?;
            let catalog = match &object.value {
                Value::Dict(catalog) if unambiguous(catalog) && object.closed => catalog,
                _ => return Err(parse::DAMAGED),
            };
            checks::catalog(&reader, catalog)?;
            match catalog.get(b"Pages") {
                Some(&Value::Ref(pages)) => pages,
                _ => return Err(parse::DAMAGED),
            }
        };
        let pages = tree::pages(&reader, root)?;
        Ok(Self {
            reader,
            pages,
            next,
        })
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// `annotate` for highlights alone.
    pub fn highlight(&self, seen: &Seen, highlights: &[Highlight]) -> Result<Applied, Refusal> {
        let marks: Vec<Mark> = highlights.iter().cloned().map(Mark::Highlight).collect();
        self.annotate(seen, &marks)
    }

    /// All the marks or none. No marks give the file back as it is.
    pub fn annotate(&self, seen: &Seen, marks: &[Mark]) -> Result<Applied, Refusal> {
        self.change(seen, marks, &[])
    }

    /// `annotate`, and in the same update takes marks that are in the file off their pages. Their
    /// objects stay in its earlier part, as everything does.
    pub fn change(&self, seen: &Seen, marks: &[Mark], gone: &[Gone]) -> Result<Applied, Refusal> {
        if marks.is_empty() && gone.is_empty() {
            return Ok(Applied {
                bytes: self.reader.data.to_vec(),
                added: Vec::new(),
                replaced: Vec::new(),
            });
        }
        mark::check(marks, gone, seen, &self.pages, &self.reader.limits)?;
        self.reader.budget.reset();
        let mut changes = edit::plan(&self.reader, &self.pages, marks, gone, self.next)?;
        let objects = std::mem::take(&mut changes.objects);
        let written = update::append(&self.reader, objects, changes.next)?;
        // With the trailer copied into it.
        let appended = (written.bytes.len() - self.reader.data.len()) as u64;
        if appended > self.reader.limits.appended {
            return Err(limits::TOO_MUCH);
        }
        let replaced: Vec<ObjectId> = changes.pages.iter().map(|p| p.page).collect();
        let mut added = changes.added.clone();
        added.extend(written.xref_object);
        let declared = [added.as_slice(), &replaced].concat();
        verify::check(self, &written.bytes, &changes, &declared, marks)?;
        Ok(Applied {
            bytes: written.bytes,
            added,
            replaced,
        })
    }
}
