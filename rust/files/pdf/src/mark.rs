//! What a caller can add to a page, and whether it can be done.

use crate::Refusal;
use crate::highlight::{self, Date, Highlight, Point, Quad};
use crate::limits::{Limits, TOO_MUCH};
use crate::page::{Page, Rect};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Lines drawn by hand.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ink {
    /// The page, from zero.
    pub page: usize,
    /// Each stroke's points in the page's own space. One alone makes a dot.
    pub strokes: Vec<Vec<Point>>,
    /// The line's width in the page's units.
    pub width: f64,
    /// Red, green and blue from 0 to 1.
    pub color: [f64; 3],
    /// Above 0, at most 1.
    pub opacity: f64,
    pub author: String,
    pub note: Option<String>,
    pub date: Date,
    /// As a highlight's.
    pub name: String,
}

/// A note stuck to a place on a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    /// The page, from zero.
    pub page: usize,
    /// The middle of its picture, in the page's own space.
    pub at: Point,
    pub text: String,
    /// Red, green and blue from 0 to 1.
    pub color: [f64; 3],
    pub author: String,
    pub date: Date,
    /// As a highlight's.
    pub name: String,
}

/// One annotation to add.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Mark {
    Highlight(Highlight),
    Ink(Ink),
    Comment(Comment),
}

/// A mark that is in the file already, to be taken off its page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gone {
    /// The page, from zero.
    pub page: usize,
    /// From [`Annotation::name`](crate::Annotation::name).
    pub name: String,
    /// What the caller saw in [`Annotation::text`](crate::Annotation::text).
    pub text: Option<String>,
}

/// How wide a comment's picture is, in points.
const PICTURE: f64 = 20.0;

impl Mark {
    /// The page it goes on, from zero.
    pub fn page(&self) -> usize {
        match self {
            Self::Highlight(mark) => mark.page,
            Self::Ink(mark) => mark.page,
            Self::Comment(mark) => mark.page,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Highlight(mark) => &mark.name,
            Self::Ink(mark) => &mark.name,
            Self::Comment(mark) => &mark.name,
        }
    }

    pub(crate) fn author(&self) -> &str {
        match self {
            Self::Highlight(mark) => &mark.author,
            Self::Ink(mark) => &mark.author,
            Self::Comment(mark) => &mark.author,
        }
    }

    pub(crate) fn note(&self) -> Option<&str> {
        match self {
            Self::Highlight(mark) => mark.note.as_deref(),
            Self::Ink(mark) => mark.note.as_deref(),
            Self::Comment(mark) => Some(&mark.text),
        }
    }

    pub(crate) fn date(&self) -> Date {
        match self {
            Self::Highlight(mark) => mark.date,
            Self::Ink(mark) => mark.date,
            Self::Comment(mark) => mark.date,
        }
    }

    pub(crate) fn color(&self) -> [f64; 3] {
        match self {
            Self::Highlight(mark) => mark.color,
            Self::Ink(mark) => mark.color,
            Self::Comment(mark) => mark.color,
        }
    }

    pub(crate) fn opacity(&self) -> f64 {
        match self {
            Self::Highlight(mark) => mark.opacity,
            Self::Ink(mark) => mark.opacity,
            Self::Comment(_) => 1.0,
        }
    }

    /// The upright rectangle it takes on the page.
    pub fn bounds(&self, page: &Page) -> Rect {
        match self {
            Self::Highlight(mark) => around(mark.quads.iter().flat_map(Quad::listed)),
            Self::Ink(mark) => {
                let half = mark.width / 2.0;
                let line = around(mark.strokes.iter().flatten().copied());
                Rect {
                    left: line.left - half,
                    bottom: line.bottom - half,
                    right: line.right + half,
                    top: line.top + half,
                }
            }
            Self::Comment(mark) => {
                let half = PICTURE / 2.0 / page.user_unit;
                Rect {
                    left: mark.at.x - half,
                    bottom: mark.at.y - half,
                    right: mark.at.x + half,
                    top: mark.at.y + half,
                }
            }
        }
    }
}

/// The smallest upright rectangle round some points.
pub(crate) fn around(points: impl Iterator<Item = Point>) -> Rect {
    let none = Rect {
        left: f64::INFINITY,
        bottom: f64::INFINITY,
        right: f64::NEG_INFINITY,
        top: f64::NEG_INFINITY,
    };
    points.fold(none, |found, p| Rect {
        left: found.left.min(p.x),
        bottom: found.bottom.min(p.y),
        right: found.right.max(p.x),
        top: found.top.max(p.y),
    })
}

/// What the caller saw when the marks were placed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub page_count: usize,
    /// The pages that are marked, as they were.
    pub pages: Vec<Page>,
}

const AUTHOR: usize = 1_000;
const NOTE: usize = 65_536;
const MOVED: Refusal = Refusal("the file has changed since it was opened");
pub(crate) const NAME_TAKEN: Refusal = Refusal("an annotation of this name is already there");

fn few(marks: &[Mark], limits: &Limits) -> Result<(), Refusal> {
    let (mut quads, mut points) = (0, 0);
    for mark in marks {
        match mark {
            Mark::Highlight(mark) => quads += mark.quads.len(),
            // An empty stroke still takes room.
            Mark::Ink(mark) => points += mark.strokes.iter().map(|s| s.len() + 1).sum::<usize>(),
            Mark::Comment(_) => {}
        }
    }
    if marks.len() > limits.highlights || quads > limits.quads || points > limits.points {
        return Err(TOO_MUCH);
    }
    Ok(())
}

/// Everything that can be judged without reading further into the file.
pub(crate) fn check(
    marks: &[Mark],
    gone: &[Gone],
    seen: &Seen,
    pages: &[Page],
    limits: &Limits,
) -> Result<(), Refusal> {
    few(marks, limits)?;
    if gone.len() > limits.highlights {
        return Err(TOO_MUCH);
    }
    if seen.page_count != pages.len() {
        return Err(MOVED);
    }
    let mut saw = std::collections::HashMap::new();
    for page in &seen.pages {
        saw.insert(page.number, page);
    }
    let known = |number: usize| {
        let page = pages.get(number).ok_or(MOVED)?;
        let is_same = saw.get(&number).is_some_and(|saw| same(saw, page));
        is_same.then_some(page).ok_or(MOVED)
    };
    for gone in gone {
        known(gone.page)?;
    }
    let mut names = HashSet::new();
    for mark in marks {
        one(mark, known(mark.page())?)?;
        if !names.insert((mark.page(), mark.name())) {
            return Err(NAME_TAKEN);
        }
    }
    Ok(())
}

/// The same page: its object, and the space the mark was placed in.
fn same(saw: &Page, page: &Page) -> bool {
    let close = |a: f64, b: f64| (a - b).abs() < 0.001;
    let boxes = |a: Rect, b: Rect| {
        let pairs = a.corners().into_iter().zip(b.corners());
        pairs.into_iter().all(|(a, b)| close(a, b))
    };
    saw.id == page.id
        && saw.rotate == page.rotate
        && boxes(saw.media, page.media)
        && boxes(saw.crop, page.crop)
        && close(saw.user_unit, page.user_unit)
}

fn ink(mark: &Ink, page: &Page) -> Result<(), Refusal> {
    let points = || mark.strokes.iter().flatten();
    let finite = points().all(|p| p.x.is_finite() && p.y.is_finite());
    if mark.strokes.is_empty() || mark.strokes.iter().any(Vec::is_empty) || !finite {
        return Err(Refusal("the drawing has a stroke with no points"));
    }
    if !points().all(|p| p.lies_in(page.crop)) {
        return Err(Refusal("the drawing is outside the page"));
    }
    if !(0.05..=200.0).contains(&mark.width) {
        return Err(Refusal("the line's width isn't valid"));
    }
    highlight::shades(mark.color, mark.opacity)
}

fn comment(mark: &Comment, page: &Page) -> Result<(), Refusal> {
    let finite = mark.at.x.is_finite() && mark.at.y.is_finite();
    if !finite || !mark.at.lies_in(page.crop) {
        return Err(Refusal("the comment is outside the page"));
    }
    if mark.text.trim().is_empty() {
        return Err(Refusal("the comment is empty"));
    }
    highlight::shades(mark.color, 1.0)
}

/// One mark, wherever it is to go.
pub(crate) fn one(mark: &Mark, page: &Page) -> Result<(), Refusal> {
    match mark {
        Mark::Highlight(mark) => highlight::drawable(mark, page)?,
        Mark::Ink(mark) => ink(mark, page)?,
        Mark::Comment(mark) => comment(mark, page)?,
    }
    if !mark.date().is_sound() {
        return Err(Refusal("the date isn't valid"));
    }
    let name = mark.name();
    if name.is_empty() || name.len() > 128 || !name.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Refusal("the annotation's name isn't valid"));
    }
    let mut text = std::iter::once(mark.author()).chain(mark.note());
    let control = |c: char| c.is_control() && !matches!(c, '\t' | '\n' | '\r');
    // U+001B starts a language code in a PDF text string.
    if text.any(|text| text.chars().any(control)) {
        return Err(Refusal("the author or note holds a control character"));
    }
    if mark.author().len() > AUTHOR || mark.note().map_or(0, str::len) > NOTE {
        return Err(Refusal("the author or note is too long"));
    }
    Ok(())
}
