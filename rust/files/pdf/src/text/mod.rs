//! The text a page shows, glyph by glyph, with where each stands. It reads
//! what the content draws in the order it draws it, as a selection does.

pub(crate) mod decode;
mod encoding;
mod font;
pub(crate) mod interpret;
pub(crate) mod matrix;
mod widths;

use crate::highlight::{Point, Quad};
use crate::{Document, Refusal};
use matrix::Matrix;
use serde::Serialize;
use std::ops::Range;

/// One glyph. Ligatures and the like can stand for several characters.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Glyph {
    /// The bytes of [`PageText::text`] it stands for.
    pub start: usize,
    pub end: usize,
    /// From the start of its advance to the end, and from below the line to
    /// above it, in the page's own space.
    pub quad: Quad,
    /// Lines count from zero in the order they are drawn.
    pub line: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PageText {
    /// Blanks and line breaks that no glyph stands for are added where the gap
    /// between two glyphs shows one.
    pub text: String,
    pub glyphs: Vec<Glyph>,
    /// Whether everything was read. If not, something on the page uses a font
    /// or a compression this doesn't know, or is damaged; a glyph whose
    /// character can't be told reads U+FFFD.
    pub complete: bool,
}

impl PageText {
    /// What to highlight to mark some bytes of the text: one quadrilateral for
    /// each stretch of a line.
    pub fn quads(&self, range: Range<usize>) -> Vec<Quad> {
        let inside = self
            .glyphs
            .iter()
            .filter(|g| g.start < range.end && g.end > range.start);
        let mut found: Vec<(usize, Quad)> = Vec::new();
        for glyph in inside {
            match found.last_mut().filter(|last| last.0 == glyph.line) {
                Some((_, quad)) => *quad = joined(quad, &glyph.quad),
                None => found.push((glyph.line, glyph.quad)),
            }
        }
        found.into_iter().map(|(_, quad)| quad).collect()
    }
}

/// One quadrilateral over two of the same line, as tall as the taller.
fn joined(a: &Quad, b: &Quad) -> Quad {
    let along = (
        a.bottom_right.x - a.bottom_left.x + b.bottom_right.x - b.bottom_left.x,
        a.bottom_right.y - a.bottom_left.y + b.bottom_right.y - b.bottom_left.y,
    );
    let length = along.0.hypot(along.1);
    if length == 0.0 {
        return *a;
    }
    let (ux, uy) = (along.0 / length, along.1 / length);
    // Across is a quarter turn from along, on the side the glyphs' tops are.
    let tops = a.top_left.x * -uy + a.top_left.y * ux;
    let bottoms = a.bottom_left.x * -uy + a.bottom_left.y * ux;
    let side = if tops < bottoms { -1.0 } else { 1.0 };
    let (vx, vy) = (-uy * side, ux * side);
    let corners = [a.listed(), b.listed()].concat();
    let along = |p: &Point| p.x * ux + p.y * uy;
    let across = |p: &Point| p.x * vx + p.y * vy;
    let least = |f: &dyn Fn(&Point) -> f64| corners.iter().map(f).fold(f64::INFINITY, f64::min);
    let most = |f: &dyn Fn(&Point) -> f64| corners.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
    let (left, right) = (least(&along), most(&along));
    let (bottom, top) = (least(&across), most(&across));
    let at = |u: f64, v: f64| Point {
        x: u * ux + v * vx,
        y: u * uy + v * vy,
    };
    Quad {
        top_left: at(left, top),
        top_right: at(right, top),
        bottom_left: at(left, bottom),
        bottom_right: at(right, bottom),
    }
}

/// Collects glyphs as they are drawn, telling words and lines apart.
struct Collector {
    found: PageText,
    most: usize,
    /// The last glyph's end on its baseline, the way it ran and its height.
    last: Option<(Point, Point, f64)>,
    line: usize,
}

impl Collector {
    fn new(most: usize) -> Self {
        let found = PageText {
            complete: true,
            ..PageText::default()
        };
        Self {
            found,
            most,
            last: None,
            line: 0,
        }
    }

    /// What stands between the last glyph and one starting at `at`.
    fn gap(&self, at: Point, way: Point, height: f64) -> Option<char> {
        let (end, ran, tall) = self.last?;
        let size = height.max(tall);
        let (dx, dy) = (at.x - end.x, at.y - end.y);
        let along = dx * ran.x + dy * ran.y;
        let across = (dx * ran.y - dy * ran.x).abs();
        let turned = ran.x * way.x + ran.y * way.y < 0.9;
        if turned || across > size * 0.6 || along < -size {
            return Some('\n');
        }
        (along > size * 0.18).then_some(' ')
    }

    /// Adds a glyph that takes `width` ems from the origin of `space`, whose
    /// unit is an em.
    fn add(
        &mut self,
        text: Option<&str>,
        width: f64,
        heights: (f64, f64),
        space: &Matrix,
    ) -> Result<(), Refusal> {
        if self.found.glyphs.len() == self.most {
            return Err(crate::limits::TOO_MUCH);
        }
        let (descent, ascent) = heights;
        let quad = Quad {
            top_left: space.apply(0.0, ascent),
            top_right: space.apply(width, ascent),
            bottom_left: space.apply(0.0, descent),
            bottom_right: space.apply(width, descent),
        };
        let numbers = quad.listed();
        let (start, end) = (space.apply(0.0, 0.0), space.apply(width, 0.0));
        let step = space.apply(1.0, 0.0);
        let way = (step.x - start.x, step.y - start.y);
        let length = way.0.hypot(way.1);
        let drawn = numbers.iter().all(|p| p.x.abs() < 1e9 && p.y.abs() < 1e9);
        if !drawn || length.is_nan() || length <= 0.0 {
            return Ok(());
        }
        let way = Point {
            x: way.0 / length,
            y: way.1 / length,
        };
        let top = space.apply(0.0, 1.0);
        let height = (top.x - start.x).hypot(top.y - start.y);
        let own = text.unwrap_or("\u{fffd}");
        let blank = own.chars().all(char::is_whitespace);
        let spaced = self.found.text.ends_with(char::is_whitespace);
        match self.gap(start, way, height) {
            Some('\n') => {
                self.found.text.push('\n');
                self.line += 1;
            }
            Some(c) if !blank && !spaced => self.found.text.push(c),
            _ => {}
        }
        let from = self.found.text.len();
        self.found.text.push_str(own);
        self.found.complete &= text.is_some();
        self.found.glyphs.push(Glyph {
            start: from,
            end: self.found.text.len(),
            quad,
            line: self.line,
        });
        self.last = Some((end, way, height));
        Ok(())
    }
}

impl Document<'_> {
    /// The text of a page, from zero. What can't be read is left out and said
    /// so; only a page that would take too much work is refused.
    pub fn text(&self, page: usize) -> Result<PageText, Refusal> {
        let page = self.pages.get(page).ok_or(Refusal("no such page"))?;
        self.reader.budget.reset();
        let mut collector = Collector::new(self.reader.limits.glyphs);
        interpret::page(&self.reader, page.id, &mut collector)?;
        Ok(collector.found)
    }
}
