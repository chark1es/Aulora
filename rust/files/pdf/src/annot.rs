//! A mark's two objects: the annotation, and the appearance drawn for
//! readers that don't draw their own.

use crate::highlight::{Highlight, Quad};
use crate::mark::{Ink, Mark};
use crate::page::Page;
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

pub(crate) fn points(quads: &[Quad]) -> impl Iterator<Item = f64> {
    let points = quads.iter().flat_map(Quad::listed);
    points.flat_map(|p| [p.x, p.y])
}

/// The entries that only this kind of mark has, its `/Subtype` first.
fn own(mark: &Mark) -> String {
    match mark {
        Mark::Highlight(mark) => format!(
            "/Subtype /Highlight /QuadPoints [{}]\n/CA {}",
            numbers(points(&mark.quads)),
            number(mark.opacity)
        ),
        Mark::Ink(mark) => {
            let strokes = mark.strokes.iter();
            let strokes =
                strokes.map(|s| format!("[{}]", numbers(s.iter().flat_map(|p| [p.x, p.y]))));
            let width = number(mark.width);
            format!(
                "/Subtype /Ink /InkList [{}]\n/BS << /W {width} /S /S >> /CA {}",
                strokes.collect::<Vec<_>>().join("\n"),
                number(mark.opacity)
            )
        }
        Mark::Comment(_) => "/Subtype /Text /Name /Note /Open false".to_owned(),
    }
}

pub(crate) fn annotation(mark: &Mark, page: &Page, appearance: ObjectId) -> Vec<u8> {
    let date = mark.date();
    let date = format!(
        "(D:{:04}{:02}{:02}{:02}{:02}{:02}Z)",
        date.year, date.month, date.day, date.hour, date.minute, date.second
    );
    let mut made = format!(
        "<< /Type /Annot {} /Rect [{}]\n\
         /C [{}] /F 4 /P {} /T {} /NM {}\n/M {date} /CreationDate {date}",
        own(mark),
        numbers(mark.bounds(page).corners()),
        numbers(mark.color()),
        reference(page.id),
        text(mark.author()),
        text(mark.name()),
    );
    if let Some(note) = mark.note() {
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

fn highlighted(mark: &Highlight) -> String {
    format!("/G gs {} rg\n{}f", numbers(mark.color), path(&mark.quads))
}

/// Round ends and corners, so that a stroke of one point is a dot.
fn drawn(mark: &Ink) -> String {
    let mut made = format!(
        "/G gs {} RG {} w 1 J 1 j\n",
        numbers(mark.color),
        number(mark.width)
    );
    for stroke in &mark.strokes {
        let first = stroke[0];
        let _ = write!(made, "{} m", numbers([first.x, first.y]));
        let rest = if stroke.len() == 1 {
            stroke
        } else {
            &stroke[1..]
        };
        for point in rest {
            let _ = write!(made, "\n{} l", numbers([point.x, point.y]));
        }
        // One at a time: strokes that cross darken alike in every reader.
        made.push_str(" S\n");
    }
    made
}

/// A sheet of paper with lines on it, 20 by 20.
fn sheet(color: [f64; 3]) -> String {
    format!(
        "/G gs {} rg 0.25 G 1 w 1 j\n2.5 2.5 15 15 re B\n\
         5.5 13.5 m 14.5 13.5 l 5.5 10 m 14.5 10 l 5.5 6.5 m 11 6.5 l S",
        numbers(color)
    )
}

pub(crate) fn appearance(mark: &Mark, page: &Page) -> Vec<u8> {
    let bounds = numbers(mark.bounds(page).corners());
    let (bounds, content, blend) = match mark {
        Mark::Highlight(mark) => (bounds, highlighted(mark), "Multiply"),
        Mark::Ink(mark) => (bounds, drawn(mark), "Normal"),
        // Turned back by what the page is turned, so that it stands upright.
        Mark::Comment(mark) => {
            let upright = match page.rotate {
                90 => "0 1 -1 0 0 0",
                180 => "-1 0 0 -1 0 0",
                270 => "0 -1 1 0 0 0",
                _ => "1 0 0 1 0 0",
            };
            let bounds = format!("0 0 20 20] /Matrix [{upright}");
            (bounds, sheet(mark.color), "Normal")
        }
    };
    let opacity = number(mark.opacity());
    format!(
        "<< /Type /XObject /Subtype /Form /BBox [{bounds}]\n\
         /Resources << /ExtGState << /G << /Type /ExtGState /BM /{blend} /ca {opacity} /CA {opacity} >> >> >>\n\
         /Length {} >>\nstream\n{content}\nendstream",
        content.len(),
    )
    .into_bytes()
}
