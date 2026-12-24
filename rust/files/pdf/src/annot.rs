//! The highlight's two objects: the annotation, and the appearance drawn for
//! readers that don't draw their own.

use crate::highlight::{Highlight, Point, Quad};
use crate::page::Rect;
use crate::value::ObjectId;
use std::fmt::Write;

/// A number without an exponent, to five places.
pub(crate) fn number(value: f64) -> String {
    let mut text = format!("{value:.5}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text.remove(0);
    }
    text
}

fn numbers(values: impl IntoIterator<Item = f64>) -> String {
    let written: Vec<String> = values.into_iter().map(number).collect();
    written.join(" ")
}

pub(crate) fn reference(id: ObjectId) -> String {
    format!("{} {} R", id.number, id.generation)
}

/// A text string: printable ASCII as it is, anything else as UTF-16.
pub(crate) fn text(value: &str) -> String {
    if value.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        let escaped = value.replace('\\', "\\\\").replace('(', "\\(");
        return format!("({})", escaped.replace(')', "\\)"));
    }
    let mut hex = String::from("<FEFF");
    for unit in value.encode_utf16() {
        let _ = write!(hex, "{unit:04X}");
    }
    hex.push('>');
    hex
}

/// What `text` writes, read back; other readers' encodings as near as matters
/// for telling names apart.
pub(crate) fn read_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        let units = rest.as_chunks::<2>().0.iter();
        let units: Vec<u16> = units.map(|&p| u16::from_be_bytes(p)).collect();
        return without_language(&String::from_utf16_lossy(&units));
    }
    match bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        Some(rest) => without_language(&String::from_utf8_lossy(rest)),
        None => bytes.iter().copied().map(char::from).collect(),
    }
}

/// A Unicode text string may name its language between two escape characters:
/// a language code and perhaps a country, packed or a letter to each unit.
/// That is no part of the text. An escape that never closes so is kept.
fn without_language(text: &str) -> String {
    const ESCAPE: char = '\u{1b}';
    let mut parts = text.split(ESCAPE);
    let mut plain = parts.next().unwrap_or_default().to_owned();
    // Each part is looked at once: after a code comes what it was closed by.
    let mut rest = parts.peekable();
    while let Some(part) = rest.next() {
        let code = (1..=4).contains(&part.chars().take(5).count());
        match rest.peek() {
            Some(_) if code => plain.push_str(rest.next().unwrap_or_default()),
            _ => {
                plain.push(ESCAPE);
                plain.push_str(part);
            }
        }
    }
    plain
}

/// The smallest upright rectangle round every quadrilateral.
pub(crate) fn around(quads: &[Quad]) -> Rect {
    let points = || quads.iter().flat_map(Quad::listed);
    let least = |f: fn(Point) -> f64| points().map(f).fold(f64::INFINITY, f64::min);
    let most = |f: fn(Point) -> f64| points().map(f).fold(f64::NEG_INFINITY, f64::max);
    Rect {
        left: least(|p| p.x),
        bottom: least(|p| p.y),
        right: most(|p| p.x),
        top: most(|p| p.y),
    }
}

pub(crate) fn points(quads: &[Quad]) -> impl Iterator<Item = f64> {
    let points = quads.iter().flat_map(Quad::listed);
    points.flat_map(|p| [p.x, p.y])
}

pub(crate) fn annotation(highlight: &Highlight, page: ObjectId, appearance: ObjectId) -> Vec<u8> {
    let date = highlight.date;
    let date = format!(
        "(D:{:04}{:02}{:02}{:02}{:02}{:02}Z)",
        date.year, date.month, date.day, date.hour, date.minute, date.second
    );
    let mut made = format!(
        "<< /Type /Annot /Subtype /Highlight /Rect [{}] /QuadPoints [{}]\n\
         /C [{}] /CA {} /F 4 /P {} /T {} /NM {}\n/M {date} /CreationDate {date}",
        numbers(around(&highlight.quads).corners()),
        numbers(points(&highlight.quads)),
        numbers(highlight.color),
        number(highlight.opacity),
        reference(page),
        text(&highlight.author),
        text(&highlight.name),
    );
    if let Some(note) = &highlight.note {
        let _ = write!(made, " /Contents {}", text(note));
    }
    let _ = write!(made, " /AP << /N {} >> >>", reference(appearance));
    made.into_bytes()
}

/// Every quadrilateral as one path, filled once, multiplied onto the page so
/// that dark text stays dark. All go round the same way, or two that overlap
/// would cancel out.
fn path(quads: &[Quad]) -> String {
    let mut made = String::new();
    for quad in quads {
        let mut corners = quad.outline();
        if quad.turn() < 0.0 {
            corners.reverse();
        }
        let [a, b, c, d] = corners.map(|p| numbers([p.x, p.y]));
        let _ = writeln!(made, "{a} m {b} l {c} l {d} l h");
    }
    made
}

pub(crate) fn appearance(highlight: &Highlight) -> Vec<u8> {
    let content = format!(
        "/G gs {} rg\n{}f",
        numbers(highlight.color),
        path(&highlight.quads)
    );
    let opacity = number(highlight.opacity);
    format!(
        "<< /Type /XObject /Subtype /Form /BBox [{}]\n\
         /Resources << /ExtGState << /G << /Type /ExtGState /BM /Multiply /ca {opacity} /CA {opacity} >> >> >>\n\
         /Length {} >>\nstream\n{content}\nendstream",
        numbers(around(&highlight.quads).corners()),
        content.len(),
    )
    .into_bytes()
}
