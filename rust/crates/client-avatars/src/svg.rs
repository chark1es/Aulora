//! A figure as an SVG file, exactly as 1.x writes it.

use crate::{
    color::Colors,
    hundredths,
    shape::{Command, Figure, Path, Point},
};

pub fn write(colors: &Colors, figure: &Figure) -> String {
    let mut all = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><g fill=\"",
    );
    color(&mut all, colors.body);
    for circle in &figure.circles {
        for (name, value) in [
            ("<circle cx=\"", circle.x),
            ("\" cy=\"", circle.y),
            ("\" r=\"", circle.r),
        ] {
            all.push_str(name);
            number(&mut all, value);
        }
        all.push_str("\"/>");
    }
    for one in &figure.body {
        path(&mut all, one);
    }
    all.push_str("</g><g fill=\"");
    color(&mut all, colors.eyes);
    for one in &figure.eyes {
        path(&mut all, one);
    }
    all.push_str("</g></svg>");
    all
}

/// Such as `#e8976e`, and the end of its tag.
fn color(all: &mut String, color: [u8; 3]) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    all.push('#');
    for byte in color {
        for digit in [byte >> 4, byte & 15] {
            all.push(char::from(DIGITS[usize::from(digit)]));
        }
    }
    all.push_str("\">");
}

/// Without zeros at the end, as JavaScript does.
fn number(all: &mut String, value: f64) {
    let hundredths = hundredths(value);
    if hundredths < 0 {
        all.push('-');
    }
    let hundredths = hundredths.unsigned_abs();
    all.push_str(&(hundredths / 100).to_string());
    let rest = hundredths % 100;
    if rest > 0 {
        all.push('.');
        all.push(char::from(b'0' + (rest / 10) as u8));
        if !rest.is_multiple_of(10) {
            all.push(char::from(b'0' + (rest % 10) as u8));
        }
    }
}

fn path(all: &mut String, path: &Path) {
    all.push_str("<path d=\"");
    for command in path {
        match command {
            Command::Move(to) => places(all, 'M', to),
            Command::Line(to) => places(all, 'L', to),
            Command::Quad(to) => places(all, 'Q', to),
            Command::Cubic(to) => places(all, 'C', to),
            Command::Across(x) => {
                all.push('H');
                number(all, *x);
            }
            Command::Down(y) => {
                all.push('V');
                number(all, *y);
            }
            Command::Close => all.push('Z'),
        }
    }
    all.push_str("\"/>");
}

fn places(all: &mut String, letter: char, places: &[Point]) {
    all.push(letter);
    for (at, (x, y)) in places.iter().enumerate() {
        if at > 0 {
            all.push(' ');
        }
        number(all, *x);
        all.push(' ');
        number(all, *y);
    }
}
