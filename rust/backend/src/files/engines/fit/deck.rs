//! Presentations. A slide is known by what the presentation keeps for it, see [`Names`]: two that
//! look the same are still two.
use super::super::super::edit::Refusal;
use super::{LOOK, LOST, Names, PARAGRAPH, certain, look, moved, open, placed, says, stand};
use aulora_documents::{
    DeckModel, Edit, Format as Office, ShapeKind, ShapeModel, SlideEdit, SlideModel,
    SlideParagraph, TextChange, TextFormat,
};
use std::collections::HashSet;

const SLIDE: &str = "somebody changed or removed that slide";
const SLIDES: &str = "somebody added, moved or removed slides";
const SHAPE: &str = "somebody changed or removed that shape";

pub(super) fn fit(
    names: &mut Names,
    own: &[u8],
    theirs: &[u8],
    edits: &[Edit],
) -> Result<Vec<Edit>, Refusal> {
    let read = |bytes: &[u8]| Ok::<_, Refusal>(open(Office::Pptx, bytes)?.deck()?);
    let (own, theirs) = (read(own)?, read(theirs)?);
    if (own.slides.len(), theirs.slides.len()) != names.count() {
        return moved(SLIDES);
    }
    let mut found = Vec::with_capacity(edits.len());
    for edit in edits {
        let mut edit = edit.clone();
        let decks = Decks {
            names: &*names,
            own: &own,
            theirs: &theirs,
        };
        match &mut edit {
            Edit::Slide {
                slide,
                shape,
                paragraph,
                change,
            } => decks.typed(slide, shape, paragraph, change)?,
            Edit::SlideStructure(change) => decks.fit(change)?,
            _ => return moved(SLIDE),
        }
        found.push(edit);
    }
    for (edit, there) in edits.iter().zip(&found) {
        if let (Edit::SlideStructure(edit), Edit::SlideStructure(there)) = (edit, there) {
            follow(names, edit, there);
        }
    }
    Ok(found)
}

/// The slides after the edit is made to both.
fn follow(names: &mut Names, edit: &SlideEdit, there: &SlideEdit) {
    match (edit, there) {
        (SlideEdit::AddSlide { at: own, .. }, SlideEdit::AddSlide { at: theirs, .. }) => {
            names.add(*own, *theirs);
        }
        (
            SlideEdit::DuplicateSlide { slide: own, .. },
            SlideEdit::DuplicateSlide { slide: theirs, .. },
        ) => names.add(own + 1, theirs + 1),
        (
            SlideEdit::RemoveSlide { slide: own, .. },
            SlideEdit::RemoveSlide { slide: theirs, .. },
        ) => names.remove(*own, *theirs),
        (
            SlideEdit::MoveSlide { from, to, .. },
            SlideEdit::MoveSlide {
                from: other,
                to: there,
                ..
            },
        ) => names.shift((*from, *other), (*to, *there)),
        _ => {}
    }
}

/// Whether a slide still has any of what it said. Other programs give a number again, or count
/// all slides anew.
fn is_same(own: &SlideModel, theirs: &SlideModel) -> bool {
    let words = |slide: &SlideModel| -> HashSet<String> {
        let texts = slide.shapes.iter().flat_map(|shape| &shape.paragraphs);
        let texts = texts.filter(|text| says(&text.text));
        texts.map(|text| text.text.clone()).collect()
    };
    let (own, theirs) = (words(own), words(theirs));
    own.is_empty() || !own.is_disjoint(&theirs)
}

struct Decks<'a> {
    names: &'a Names,
    own: &'a DeckModel,
    theirs: &'a DeckModel,
}

type Texts<'a> = (&'a SlideParagraph, &'a SlideParagraph);

/// The one that fits, if there is no other.
fn only<T>(mut all: impl Iterator<Item = T>) -> Option<T> {
    let first = all.next()?;
    all.next().is_none().then_some(first)
}

impl<'a> Decks<'a> {
    fn slide(&self, at: usize) -> Result<usize, Refusal> {
        match self.names.place(at) {
            Some(there) if is_same(&self.own.slides[at], &self.theirs.slides[there]) => Ok(there),
            _ => moved(SLIDE),
        }
    }

    /// Where something goes that was to stand in front of slide `at`, or after the last.
    fn before(&self, at: usize) -> Result<usize, Refusal> {
        if at == self.own.slides.len() {
            return Ok(self.theirs.slides.len());
        }
        self.slide(at)
    }

    /// The same shape in both. A new one can have the number of one that is gone, so its name
    /// counts as well.
    fn same(
        &self,
        slide: usize,
        find: impl Fn(&ShapeModel) -> bool,
    ) -> Result<(&'a ShapeModel, &'a ShapeModel), Refusal> {
        let there = &self.theirs.slides[self.slide(slide)?];
        let own = &self.own.slides[slide];
        let shape = only(own.shapes.iter().filter(|shape| find(shape)));
        let Some(shape) = shape else {
            return moved(SHAPE);
        };
        let named = |slide: &'a SlideModel| {
            let all = slide.shapes.iter();
            only(all.filter(|other| other.id == shape.id))
        };
        let known = |other: &&ShapeModel| other.kind == shape.kind && other.name == shape.name;
        match (named(own), named(there).filter(known)) {
            (Some(_), Some(other)) => Ok((shape, other)),
            _ => moved(SHAPE),
        }
    }

    /// The same paragraph in the same shape's text, in both, and the one after it.
    fn text(
        &self,
        slide: &mut usize,
        text: &mut usize,
        paragraph: &mut usize,
    ) -> Result<(Texts<'a>, Option<Texts<'a>>), Refusal> {
        let (shape, other) = self.same(*slide, |shape| shape.text == Some(*text))?;
        let Some(place) = other.text else {
            return moved(SHAPE);
        };
        let texts = |shape: &ShapeModel| -> Vec<String> {
            shape.paragraphs.iter().map(|p| p.text.clone()).collect()
        };
        let (old, new) = (texts(shape), texts(other));
        // The cells of a table follow each other without a word of rows and columns.
        if shape.kind == ShapeKind::Table && !stand(&old, &new, |text| says(text)) {
            return moved(SHAPE);
        }
        let map = certain(&old, &new, |text| says(text));
        let found = placed(&map, *paragraph, PARAGRAPH)?;
        let both = |own: usize, there: usize| {
            Some((shape.paragraphs.get(own)?, other.paragraphs.get(there)?))
        };
        let Some(own) = both(*paragraph, found) else {
            return moved(PARAGRAPH);
        };
        let next = match map.get(*paragraph + 1) {
            Some(Some(next)) if *next == found + 1 => both(*paragraph + 1, *next),
            _ => None,
        };
        (*slide, *text, *paragraph) = (self.slide(*slide)?, place, found);
        Ok((own, next))
    }

    /// Letters that are typed over go with their look.
    fn typed(
        &self,
        slide: &mut usize,
        text: &mut usize,
        paragraph: &mut usize,
        change: &TextChange,
    ) -> Result<(), Refusal> {
        let ((own, theirs), _) = self.text(slide, text, paragraph)?;
        let range = change.start..change.end;
        let all = (&TextFormat::default(), true);
        if look(&own.runs, &range, all) != look(&theirs.runs, &range, all) {
            return moved(LOOK);
        }
        Ok(())
    }

    fn fit(&self, edit: &mut SlideEdit) -> Result<(), Refusal> {
        let count = self.theirs.slides.len();
        match edit {
            // A slide that somebody else has moved would go back.
            SlideEdit::MoveSlide { .. } => {
                if !self.names.agree() {
                    return moved(SLIDES);
                }
            }
            SlideEdit::AddSlide { seen, at, .. } => {
                if self.own.layouts != self.theirs.layouts {
                    return moved(SLIDES);
                }
                (*seen, *at) = (count, self.before(*at)?);
            }
            // What goes with a removed one is compared after this.
            SlideEdit::DuplicateSlide { seen, slide } | SlideEdit::RemoveSlide { seen, slide } => {
                (*seen, *slide) = (count, self.slide(*slide)?);
            }
            SlideEdit::PlaceShape { slide, shape, .. } => {
                let (own, theirs) = self.same(*slide, |one| one.id == *shape)?;
                if own.geometry != theirs.geometry {
                    return moved("somebody moved that shape");
                }
                *slide = self.slide(*slide)?;
            }
            SlideEdit::StyleShape {
                slide,
                shape,
                fill,
                line,
            } => {
                let (own, theirs) = self.same(*slide, |one| one.id == *shape)?;
                let filled = |of: &ShapeModel| (of.fill.clone(), of.shade.clone());
                let line = line.as_ref();
                let paints = line.is_some_and(|line| line.paint.is_some());
                let sizes = line.is_some_and(|line| line.width.is_some());
                let same = (fill.is_none() || filled(own) == filled(theirs))
                    && (!paints || own.line.paint == theirs.line.paint)
                    && (!sizes || own.line.width == theirs.line.width);
                if !same {
                    return moved(LOOK);
                }
                *slide = self.slide(*slide)?;
            }
            SlideEdit::JoinParagraphs {
                slide,
                text,
                paragraph,
                ..
            } => {
                let (_, next) = self.text(slide, text, paragraph)?;
                let Some((own, theirs)) = next else {
                    return moved(PARAGRAPH);
                };
                // Its look goes, and its text stays.
                let look = |own: &SlideParagraph| (own.align, own.level, own.list);
                if look(own) != look(theirs) {
                    return moved(LOST);
                }
            }
            SlideEdit::FormatText {
                slide,
                text,
                paragraph,
                start,
                end,
                format,
                clear,
                ..
            } => {
                let ((own, theirs), _) = self.text(slide, text, paragraph)?;
                let (range, set) = (*start..*end, (&*format, *clear));
                if look(&own.runs, &range, set) != look(&theirs.runs, &range, set) {
                    return moved(LOOK);
                }
            }
            SlideEdit::FormatParagraph {
                slide,
                text,
                paragraph,
                align,
                level,
                list,
                no_list,
                ..
            } => {
                let ((own, theirs), _) = self.text(slide, text, paragraph)?;
                let same = (align.is_none() || own.align == theirs.align)
                    && (level.is_none() || own.level == theirs.level)
                    && (list.is_none() && !*no_list || own.list == theirs.list);
                if !same {
                    return moved(LOOK);
                }
            }
            SlideEdit::SplitParagraph {
                slide,
                text,
                paragraph,
                ..
            } => {
                self.text(slide, text, paragraph)?;
            }
        }
        Ok(())
    }
}
