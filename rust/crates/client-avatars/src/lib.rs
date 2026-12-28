//! The picture of everybody who hasn't uploaded one, and of a workspace without a logo.
//!
//! It is drawn from a text that never changes, such as the ID of an account. So nobody has to
//! store or load it, and it is the same in every app and in 1.x. Each picture is a body in one
//! of ten shapes with two eyes, in one colour.
//!
//! The rules are those of [Blobatar](https://blobatar.dev) 2.7.0, which 1.x uses. Its licence is
//! in `LICENSE-blobatar.txt`. None of the numbers here can change, or people would get another
//! picture.

mod color;
mod shape;
mod svg;
mod traits;

use color::Colors;
use shape::{Command, Figure, Path, Point};
use traits::Traits;

/// What the picture of an account is drawn from. Never take a name: it can change.
pub fn person(user: &str) -> String {
    format!("aulora:user:{user}")
}

/// An SVG file of 100 by 100 units without a background. Its text has nothing of the seed in it.
///
/// A seed counts the same in capital and small letters. Without the feature `unicode` that is
/// only so for ASCII. Such an app brings other seeds into the form NFC and small letters first.
pub fn svg(seed: &str) -> String {
    let traits = Traits::of(seed);
    svg::write(&Colors::of(&traits), &Figure::of(&traits))
}

/// The same picture as [`svg`], as shapes on 100 by 100 units, for an app that can't draw SVG.
pub fn drawing(seed: &str) -> Drawing {
    let traits = Traits::of(seed);
    let (colors, figure) = (Colors::of(&traits), Figure::of(&traits));
    let circles = figure.circles.iter().map(|circle| Circle {
        x: rounded(circle.x),
        y: rounded(circle.y),
        r: rounded(circle.r),
    });
    Drawing {
        body: Part {
            color: colors.body,
            circles: circles.collect(),
            paths: figure.body.iter().map(steps).collect(),
        },
        eyes: Part {
            color: colors.eyes,
            circles: vec![],
            paths: figure.eyes.iter().map(steps).collect(),
        },
    }
}

/// Draw the eyes over the body.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub body: Part,
    pub eyes: Part,
}

/// Everything in it has one colour. Draw the circles and the paths over each other.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// Red, green and blue in sRGB.
    pub color: [u8; 3],
    pub circles: Vec<Circle>,
    /// Each is closed.
    pub paths: Vec<Vec<Step>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    pub x: f64,
    pub y: f64,
    pub r: f64,
}

/// What a path does next. Every place is absolute, with x first. The last one of a step is where
/// it ends, and the ones before bend it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Move([f64; 2]),
    Line([f64; 2]),
    Quad([[f64; 2]; 2]),
    Cubic([[f64; 2]; 3]),
    Close,
}

/// A number has two digits behind the point, in the file and in a drawing.
fn hundredths(value: f64) -> i64 {
    (value * 100.0 + 0.5).floor() as i64
}

fn rounded(value: f64) -> f64 {
    hundredths(value) as f64 / 100.0
}

fn steps(path: &Path) -> Vec<Step> {
    let place = |(x, y): Point| [rounded(x), rounded(y)];
    // Where it is, for a line that names only one of the two.
    let mut here = [0.0, 0.0];
    let steps = path.iter().map(|command| {
        let step = match *command {
            Command::Move([to]) => Step::Move(place(to)),
            Command::Line([to]) => Step::Line(place(to)),
            Command::Across(x) => Step::Line([rounded(x), here[1]]),
            Command::Down(y) => Step::Line([here[0], rounded(y)]),
            Command::Quad(places) => Step::Quad(places.map(place)),
            Command::Cubic(places) => Step::Cubic(places.map(place)),
            Command::Close => Step::Close,
        };
        match step {
            Step::Move(to) | Step::Line(to) | Step::Quad([_, to]) | Step::Cubic([.., to]) => {
                here = to;
            }
            Step::Close => {}
        }
        step
    });
    steps.collect()
}
