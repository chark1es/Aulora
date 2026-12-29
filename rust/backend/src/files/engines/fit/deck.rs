//! Presentations. A slide is known by the number that the presentation keeps for it: two that
//! look the same are still two.
use super::super::super::edit::Refusal;
use super::{LOOK, LOST, PARAGRAPH, certain, look, moved, open, placed, says, stand};
use aulora_documents::{
    DeckModel, Edit, Format as Office, ShapeKind, ShapeModel, SlideEdit, SlideModel, SlideParagraph,
};

const SLIDE: &str = "somebody changed or removed that slide";
const SLIDES: &str = "somebody added, moved or removed slides";
const SHAPE: &str = "somebody changed or removed that shape";

/// The slides of both versions, each by its name here. One that is in both has the same in both.
///
/// The names are the numbers in the files only at first. A slide that an edit adds is added to
/// both, and gets a number of its own in each, which another slide can have in the other.
pub(super) struct Slides {
    own: Vec<String>,
    theirs: Vec<String>,
    added: usize,
}

impl Slides {
    pub(super) fn read(own: &[u8], theirs: &[u8]) -> Result<Self, Refusal> {
        let ids = |bytes: &[u8]| Ok::<_, Refusal>(open(Office::Pptx, bytes)?.ids()?);
        Ok(Self {
            own: ids(own)?,
            theirs: ids(theirs)?,
            added: 0,
        })
    }

    pub(super) fn fit(
        &mut self,
        own: &[u8],
        theirs: &[u8],
        edits: &[Edit],
    ) -> Result<Vec<Edit>, Refusal> {
        let read = |bytes: &[u8]| Ok::<_, Refusal>(open(Office::Pptx, bytes)?.deck()?);
        let (own, theirs) = (read(own)?, read(theirs)?);
        if (own.slides.len(), theirs.slides.len()) != (self.own.len(), self.theirs.len()) {
            return moved(SLIDES);
        }
        let mut found = Vec::with_capacity(edits.len());
        for edit in edits {
            let mut edit = edit.clone();
            let decks = Decks {
                slides: self,
                own: &own,
                theirs: &theirs,
            };
            match &mut edit {
                Edit::Slide {
                    slide,
                    shape,
                    paragraph,
                    ..
                } => decks.text(slide, shape, paragraph).map(|_| ())?,
                Edit::SlideStructure(change) => decks.fit(change)?,
                _ => return moved(SLIDE),
            }
            found.push(edit);
        }
        for (edit, there) in edits.iter().zip(&found) {
            if let (Edit::SlideStructure(edit), Edit::SlideStructure(there)) = (edit, there) {
                self.follow(edit, there);
            }
        }
        Ok(found)
    }

    /// The slides after the edit is made to both.
    fn follow(&mut self, edit: &SlideEdit, there: &SlideEdit) {
        let new = format!("new {}", self.added);
        self.added += 1;
        for (slides, edit) in [(&mut self.own, edit), (&mut self.theirs, there)] {
            // A place that isn't there is refused when the edit is made.
            let count = slides.len();
            match *edit {
                SlideEdit::AddSlide { at, .. } if at <= count => slides.insert(at, new.clone()),
                SlideEdit::DuplicateSlide { slide, .. } if slide < count => {
                    slides.insert(slide + 1, new.clone());
                }
                SlideEdit::RemoveSlide { slide, .. } if slide < count => {
                    slides.remove(slide);
                }
                SlideEdit::MoveSlide { from, to, .. } if from < count && to < count => {
                    let slide = slides.remove(from);
                    slides.insert(to, slide);
                }
                _ => {}
            }
        }
    }
}

struct Decks<'a> {
    slides: &'a Slides,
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
        let Some(name) = self.slides.own.get(at).filter(|name| !name.is_empty()) else {
            return moved(SLIDE);
        };
        let place = |slides: &[String]| {
            let named = slides.iter().enumerate().filter(|(_, own)| *own == name);
            only(named.map(|(at, _)| at))
        };
        match (place(&self.slides.own), place(&self.slides.theirs)) {
            (Some(_), Some(there)) => Ok(there),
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

    fn fit(&self, edit: &mut SlideEdit) -> Result<(), Refusal> {
        let count = self.theirs.slides.len();
        match edit {
            // A slide that somebody else has moved would go back.
            SlideEdit::MoveSlide { .. } => {
                if self.slides.own != self.slides.theirs {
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
