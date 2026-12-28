//! A highlight: its quadrilaterals and colour, and whether they can be drawn.

use crate::Refusal;
use crate::page::{Page, Rect};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub(crate) fn lies_in(self, page: Rect) -> bool {
        // Rounding in the caller's arithmetic, not a way off the page.
        let slack = 0.01;
        self.x >= page.left - slack
            && self.x <= page.right + slack
            && self.y >= page.bottom - slack
            && self.y <= page.top + slack
    }
}

/// One marked piece of a line, named as the text reads: `top_left` is where the
/// top of the first letter is, whichever way the page or the line is turned.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quad {
    pub top_left: Point,
    pub top_right: Point,
    pub bottom_left: Point,
    pub bottom_right: Point,
}

impl Quad {
    /// An upright rectangle.
    pub fn upright(rect: Rect) -> Self {
        let at = |x, y| Point { x, y };
        Self {
            top_left: at(rect.left, rect.top),
            top_right: at(rect.right, rect.top),
            bottom_left: at(rect.left, rect.bottom),
            bottom_right: at(rect.right, rect.bottom),
        }
    }

    /// The corners in the order `/QuadPoints` is read in: the specification
    /// says counterclockwise, and readers take top left, top right, bottom
    /// left, bottom right. See the README.
    pub(crate) fn listed(&self) -> [Point; 4] {
        [
            self.top_left,
            self.top_right,
            self.bottom_left,
            self.bottom_right,
        ]
    }

    /// The corners round the outside.
    pub(crate) fn outline(&self) -> [Point; 4] {
        [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
    }

    /// Twice the signed area: positive where the outline runs anticlockwise.
    pub(crate) fn turn(&self) -> f64 {
        let corners = self.outline();
        (0..4)
            .map(|i| cross(corners[i], corners[(i + 1) % 4]))
            .sum()
    }

    /// Four distinct corners going one way round without crossing, with area.
    fn is_sound(&self) -> bool {
        let c = self.outline();
        let turns = (0..4).map(|i| {
            let (a, b, next) = (c[i], c[(i + 1) % 4], c[(i + 2) % 4]);
            let edge = Point {
                x: b.x - a.x,
                y: b.y - a.y,
            };
            let after = Point {
                x: next.x - b.x,
                y: next.y - b.y,
            };
            cross(edge, after)
        });
        let turns: Vec<f64> = turns.collect();
        let one_way = turns.iter().all(|&t| t > 0.0) || turns.iter().all(|&t| t < 0.0);
        one_way && self.turn().abs() >= 0.02
    }

    fn lies_in(&self, page: Rect) -> bool {
        self.listed().iter().all(|p| p.lies_in(page))
    }
}

fn cross(a: Point, b: Point) -> f64 {
    a.x * b.y - a.y * b.x
}

/// A time in UTC, which the caller reads from its own clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl Date {
    pub(crate) fn is_sound(self) -> bool {
        let leap = self.year.is_multiple_of(4)
            && (!self.year.is_multiple_of(100) || self.year.is_multiple_of(400));
        let days = match self.month {
            2 => 28 + u8::from(leap),
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => 0,
        };
        (1..=9999).contains(&self.year)
            && (1..=days).contains(&self.day)
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Highlight {
    /// The page, from zero.
    pub page: usize,
    pub quads: Vec<Quad>,
    /// Red, green and blue from 0 to 1.
    pub color: [f64; 3],
    /// Above 0, at most 1.
    pub opacity: f64,
    pub author: String,
    pub note: Option<String>,
    pub date: Date,
    /// Told apart from every other annotation on the page: 1 to 128 printable
    /// ASCII characters without blanks.
    pub name: String,
}

/// How much white paper must darken in some channel for a highlight to be
/// seen.
const SEEN: f64 = 0.1;
/// The least relative luminance of the paper under it: black text then keeps a
/// contrast of 4.5 to 1.
const READABLE: f64 = 0.175;

/// A colour and an opacity that can be written down.
pub(crate) fn shades(color: [f64; 3], opacity: f64) -> Result<(), Refusal> {
    let shade = |value: &f64| (0.0..=1.0).contains(value);
    if !color.iter().all(shade) || !shade(&opacity) || opacity == 0.0 {
        return Err(Refusal("the colour or opacity isn't valid"));
    }
    Ok(())
}

/// The colour white paper takes, each channel multiplied by the highlight's at
/// its opacity, judged as a highlight.
fn colour(highlight: &Highlight) -> Result<(), Refusal> {
    let (color, opacity) = (highlight.color, highlight.opacity);
    shades(color, opacity)?;
    let tint = color.map(|channel| 1.0 - opacity * (1.0 - channel));
    if tint.iter().all(|&channel| 1.0 - channel < SEEN - 1e-9) {
        return Err(Refusal("the highlight would be too faint to see"));
    }
    // Relative luminance as WCAG defines it.
    let linear = |c: f64| match c <= 0.040_45 {
        true => c / 12.92,
        false => ((c + 0.055) / 1.055).powf(2.4),
    };
    let [red, green, blue] = tint.map(linear);
    if 0.2126 * red + 0.7152 * green + 0.0722 * blue < READABLE {
        return Err(Refusal("the highlight would hide the text"));
    }
    Ok(())
}

/// What is a highlight's own to check: where it is and its colour.
pub(crate) fn drawable(highlight: &Highlight, page: &Page) -> Result<(), Refusal> {
    let finite = highlight.quads.iter().all(|quad| {
        let points = quad.listed();
        points.iter().all(|p| p.x.is_finite() && p.y.is_finite())
    });
    if highlight.quads.is_empty() || !finite || !highlight.quads.iter().all(Quad::is_sound) {
        return Err(Refusal("the highlighted area isn't a quadrilateral"));
    }
    if !highlight.quads.iter().all(|quad| quad.lies_in(page.crop)) {
        return Err(Refusal("the highlighted area is outside the page"));
    }
    colour(highlight)
}
