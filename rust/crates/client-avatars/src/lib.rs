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
mod traits;

use color::Colors;
use shape::Figure;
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
    let colors = Colors::of(&traits);
    let figure = Figure::of(&traits);
    let mut all = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><g fill=\"",
    );
    all.push_str(&colors.body);
    all.push_str("\">");
    for circle in &figure.circles {
        for (name, value) in [
            ("<circle cx=\"", circle.x),
            ("cy=\"", circle.y),
            ("r=\"", circle.r),
        ] {
            all.push_str(name);
            shape::number(&mut all, value);
            all.push_str("\" ");
        }
        all.pop();
        all.push_str("/>");
    }
    for path in &figure.body {
        draw(&mut all, path);
    }
    all.push_str("</g><g fill=\"");
    all.push_str(&colors.eyes);
    all.push_str("\">");
    for path in &figure.eyes {
        draw(&mut all, path);
    }
    all.push_str("</g></svg>");
    all
}

fn draw(all: &mut String, path: &str) {
    all.push_str("<path d=\"");
    all.push_str(path);
    all.push_str("\"/>");
}
