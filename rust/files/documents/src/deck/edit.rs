//! Works out a structural edit twice: as changes to the package, and as what
//! the model must then be.

use super::model::{
    self, DeckModel, Line, Paint, ShapeKind, ShapeModel, SlideModel, SlideParagraph,
};
use super::text::{self, Look};
use super::{SlideEdit, order, props, shapes};
use crate::{Expected, ListKind, Plan, Refusal, draft::Draft, parts::Parts, shown::Shown, slides};
use std::ops::Range;

const NO_SLIDE: Refusal = Refusal("no such slide");
const NO_SHAPE: Refusal = Refusal("no such shape");
const NO_PARAGRAPH: Refusal = Refusal("no such paragraph");

pub(crate) fn plan(parts: &Parts, main: usize, edit: &SlideEdit) -> Result<Option<Plan>, Refusal> {
    let mut expected = model::read(parts, main)?;
    let (slides, guarded) = slides::order(parts, main)?;
    let mut draft = Draft::new(parts);
    make(&mut draft, main, &slides, edit)?;
    let fresh = expect(&mut expected, edit)?;
    let plan = draft.plan(Vec::new(), Expected::Deck(expected, fresh))?;
    if plan.replace.is_empty() && plan.add.is_empty() && plan.remove.is_empty() {
        return Ok(None);
    }
    if guarded {
        return Err(Refusal("the presentation is protected"));
    }
    Ok(Some(plan))
}

/// What the caller saw of the slides' number.
fn counted(slides: &[usize], seen: usize) -> Result<(), Refusal> {
    let same = slides.len() == seen;
    let why = "the slides changed since they were read";
    same.then_some(()).ok_or(Refusal(why))
}

fn listing(list: Option<ListKind>, no_list: bool) -> Result<Option<Option<ListKind>>, Refusal> {
    match (list, no_list) {
        (Some(_), true) => Err(Refusal("a paragraph is either in a list or not")),
        (None, false) => Ok(None),
        (list, _) => Ok(Some(list)),
    }
}

fn make(draft: &mut Draft, main: usize, slides: &[usize], edit: &SlideEdit) -> Result<(), Refusal> {
    let part = |slide: usize| slides.get(slide).copied().ok_or(NO_SLIDE);
    let parts = draft.parts;
    let name = |slide: usize| Ok::<_, Refusal>(parts.name(part(slide)?));
    match edit {
        SlideEdit::MoveSlide { seen, from, to } => {
            counted(slides, *seen)?;
            order::shift(draft, &parts.name(main), *from, *to)
        }
        SlideEdit::AddSlide { seen, at, layout } => {
            counted(slides, *seen)?;
            order::add(draft, main, *at, *layout)
        }
        SlideEdit::DuplicateSlide { seen, slide } => {
            counted(slides, *seen)?;
            order::duplicate(draft, main, *slide)
        }
        SlideEdit::RemoveSlide { seen, slide } => {
            counted(slides, *seen)?;
            order::remove(draft, main, *slide)
        }
        SlideEdit::PlaceShape {
            slide,
            shape,
            seen,
            geometry,
        } => {
            let name = name(*slide)?;
            draft.change(&name, |xml, out| {
                shapes::place(xml, *shape, *seen, geometry, out)
            })
        }
        SlideEdit::StyleShape {
            slide,
            shape,
            fill,
            line,
        } => {
            let name = name(*slide)?;
            draft.change(&name, |xml, out| {
                shapes::style(xml, *shape, fill.as_ref(), line.as_ref(), out)
            })
        }
        SlideEdit::FormatText { slide, .. }
        | SlideEdit::FormatParagraph { slide, .. }
        | SlideEdit::SplitParagraph { slide, .. }
        | SlideEdit::JoinParagraphs { slide, .. } => {
            let name = name(*slide)?;
            worded(draft, &name, edit)
        }
    }
}

fn worded(draft: &mut Draft, name: &str, edit: &SlideEdit) -> Result<(), Refusal> {
    draft.change(name, |xml, out| {
        let found = slides::shapes(xml)?;
        let at = |text: usize, paragraph: usize, seen: &str| {
            text::paragraph(&found, text, paragraph, seen)
        };
        match edit {
            SlideEdit::FormatText {
                text,
                paragraph,
                seen,
                start,
                end,
                format,
                clear,
                ..
            } => {
                let (_, runs) = at(*text, *paragraph, seen)?;
                text::format(xml, runs, &(*start..*end), (format, *clear), out)
            }
            SlideEdit::FormatParagraph {
                text,
                paragraph,
                seen,
                align,
                level,
                list,
                no_list,
                ..
            } => {
                let (node, _) = at(*text, *paragraph, seen)?;
                let look = Look {
                    align: *align,
                    level: *level,
                    list: listing(*list, *no_list)?,
                };
                text::look(xml, node, &look, out)
            }
            SlideEdit::SplitParagraph {
                text,
                paragraph,
                seen,
                at: place,
                ..
            } => {
                let (node, runs) = at(*text, *paragraph, seen)?;
                text::split(xml, node, runs, *place, out)
            }
            SlideEdit::JoinParagraphs {
                text,
                paragraph,
                seen,
                ..
            } => {
                let (node, _) = at(*text, *paragraph, seen)?;
                let next = found[*text].nodes.get(paragraph + 1);
                let next = next.ok_or(Refusal("no paragraph follows that one directly"))?;
                text::join(xml, node, *next, out)
            }
            _ => Ok(()),
        }
    })
}

// What the model must be after an edit.

fn slide(model: &mut DeckModel, at: usize) -> Result<&mut SlideModel, Refusal> {
    model.slides.get_mut(at).ok_or(NO_SLIDE)
}

fn shape(model: &mut DeckModel, at: usize, id: u32) -> Result<&mut ShapeModel, Refusal> {
    let mut shapes = slide(model, at)?.shapes.iter_mut();
    shapes.find(|s| s.id == id).ok_or(NO_SHAPE)
}

fn paragraphs(
    model: &mut DeckModel,
    at: usize,
    text: usize,
) -> Result<&mut Vec<SlideParagraph>, Refusal> {
    let mut shapes = slide(model, at)?.shapes.iter_mut();
    let found = shapes.find(|s| s.text == Some(text)).ok_or(NO_SHAPE)?;
    Ok(&mut found.paragraphs)
}

fn reshown<T>(found: &mut SlideParagraph, change: impl FnOnce(&mut Shown) -> T) -> T {
    let mut shown = Shown {
        text: std::mem::take(&mut found.text),
        locked: std::mem::take(&mut found.locked),
        runs: std::mem::take(&mut found.runs),
        ..Shown::default()
    };
    let made = change(&mut shown);
    (found.text, found.locked, found.runs) = (shown.text, shown.locked, shown.runs);
    made
}

fn painted(paint: &Paint) -> Result<Paint, Refusal> {
    Ok(match paint {
        Paint::None => Paint::None,
        Paint::Solid { color } => Paint::Solid {
            color: props::colour(color)?,
        },
    })
}

/// A range without the line breaks in it, which have no look of their own here.
fn unbroken(shown: &Shown, range: &Range<usize>) -> Vec<Range<usize>> {
    let (mut found, mut at) = (Vec::new(), range.start);
    for locked in &shown.locked {
        if locked.start < range.end && locked.end > at {
            found.push(at..locked.start.max(at));
            at = locked.end;
        }
    }
    found.push(at..range.end.max(at));
    found
}

/// Returns the slide a layout fills in, if the edit adds one.
fn expect(model: &mut DeckModel, edit: &SlideEdit) -> Result<Option<usize>, Refusal> {
    match edit {
        SlideEdit::MoveSlide { from, to, .. } => {
            let moved = model.slides.remove(*from);
            model.slides.insert(*to, moved);
        }
        SlideEdit::AddSlide { at, layout, .. } => {
            let made = SlideModel {
                hidden: false,
                layout: Some(*layout),
                notes: false,
                background: None,
                shapes: Vec::new(),
            };
            model.slides.insert(*at, made);
            return Ok(Some(*at));
        }
        SlideEdit::DuplicateSlide { slide: at, .. } => {
            let copy = slide(model, *at)?.clone();
            model.slides.insert(at + 1, copy);
        }
        SlideEdit::RemoveSlide { slide: at, .. } => drop(model.slides.remove(*at)),
        SlideEdit::PlaceShape {
            slide,
            shape: id,
            seen,
            geometry,
        } => {
            let found = shape(model, *slide, *id)?;
            if found.geometry != *seen {
                return Err(Refusal("the shape moved since it was read"));
            }
            if found.geometry != Some(*geometry) || found.inherited {
                found.geometry = Some(*geometry);
                found.inherited = false;
            }
        }
        SlideEdit::StyleShape {
            slide,
            shape: id,
            fill,
            line,
        } => {
            let found = shape(model, *slide, *id)?;
            if let Some(fill) = fill {
                found.fill = Some(painted(fill)?);
                // It takes the place of whatever the shape was filled with.
                found.shade = None;
                if found.kind != ShapeKind::Picture {
                    found.image = None;
                }
            }
            if let Some(line) = line {
                let paint = line.paint.as_ref().map(painted).transpose()?;
                found.line = Line {
                    paint: paint.or(found.line.paint.take()),
                    width: line.width.or(found.line.width),
                };
            }
        }
        _ => expect_text(model, edit)?,
    }
    Ok(None)
}

fn expect_text(model: &mut DeckModel, edit: &SlideEdit) -> Result<(), Refusal> {
    match edit {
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
            let found = paragraphs(model, *slide, *text)?;
            let found = found.get_mut(*paragraph).ok_or(NO_PARAGRAPH)?;
            reshown(found, |shown| {
                for range in unbroken(shown, &(*start..*end)) {
                    shown.format(&range, format, *clear);
                }
            });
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
            let found = paragraphs(model, *slide, *text)?;
            let found = found.get_mut(*paragraph).ok_or(NO_PARAGRAPH)?;
            found.align = align.or(found.align);
            found.level = level.unwrap_or(found.level);
            if let Some(list) = listing(*list, *no_list)? {
                found.list = list;
            }
        }
        SlideEdit::SplitParagraph {
            slide,
            text,
            paragraph,
            at,
            ..
        } => {
            let all = paragraphs(model, *slide, *text)?;
            let found = all.get_mut(*paragraph).ok_or(NO_PARAGRAPH)?;
            let rest = reshown(found, |shown| shown.split(*at));
            let after = SlideParagraph {
                text: rest.text,
                locked: rest.locked,
                runs: rest.runs,
                ..found.clone()
            };
            all.insert(paragraph + 1, after);
        }
        SlideEdit::JoinParagraphs {
            slide,
            text,
            paragraph,
            ..
        } => {
            let all = paragraphs(model, *slide, *text)?;
            let next = all.remove(paragraph + 1);
            let next = Shown {
                text: next.text,
                locked: next.locked,
                runs: next.runs,
                ..Shown::default()
            };
            reshown(&mut all[*paragraph], |shown| shown.join(next));
        }
        _ => {}
    }
    Ok(())
}
