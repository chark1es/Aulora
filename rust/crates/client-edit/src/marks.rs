//! Marks in a PDF: highlights, comments and drawings. On screen, places are in points from the
//! upper left corner of a page as it is shown, as in `PageText::boxes`. The file has its own
//! space, with its origin at the bottom left and before the page is turned.

use std::collections::HashMap;

use aulora_api::documents::{Annotation, Mark, Page, Pdf, Point, Quad, Rect};

/// A color that is offered, with its name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shade {
    pub key: &'static str,
    pub words: &'static str,
    /// Red, green and blue from 0 to 1.
    pub color: [f64; 3],
}

const fn shade(key: &'static str, words: &'static str, color: [f64; 3]) -> Shade {
    Shade { key, words, color }
}

/// Light enough to read black text through them.
pub const HIGHLIGHTS: [Shade; 4] = [
    shade("yellow", "Yellow", [1., 0.85, 0.]),
    shade("green", "Green", [0.4, 0.9, 0.4]),
    shade("blue", "Blue", [0.4, 0.75, 1.]),
    shade("pink", "Pink", [1., 0.5, 0.75]),
];
pub const PENS: [Shade; 3] = [
    shade("red", "Red", [0.85, 0.1, 0.1]),
    shade("blue", "Blue", [0.1, 0.3, 0.85]),
    shade("black", "Black", [0., 0., 0.]),
];
/// How much of the page a highlight covers.
const OPACITY: f64 = 0.5;
/// Points of a line that are closer than this say nothing more.
const APART: f32 = 0.5;
/// Lines that the server takes, in the units of the file.
const THINNEST: f64 = 0.05;
const THICKEST: f64 = 200.;
/// A side of a highlight, in the units of the file.
const SMALLEST: f64 = 0.1;
/// Of a comment, in bytes.
const LONGEST: usize = 16 * 1024;

/// How a page as it is shown lies in the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    crop: Rect,
    /// Quarter turns clockwise, 0 to 3.
    turns: u16,
    /// Units of the file for each point on the page, along the file's own width and height.
    /// They come from the size that the page is shown with, whatever its `user_unit` says.
    unit: (f64, f64),
}

impl Space {
    /// `size` is that of the page as it is shown, from `Pages::sizes`. Nothing for a page that
    /// can't be read.
    pub fn new(page: &Page, size: (f32, f32)) -> Option<Self> {
        let crop = page.crop;
        let turns = page.rotate / 90 % 4;
        let (wide, high) = (f64::from(size.0), f64::from(size.1));
        // A page that lies on its side is as wide as the file's is high.
        let (wide, high) = match turns % 2 {
            0 => (wide, high),
            _ => (high, wide),
        };
        let unit = (
            (crop.right - crop.left) / wide,
            (crop.top - crop.bottom) / high,
        );
        let sound = |unit: f64| unit.is_finite() && unit > 0.;
        (sound(unit.0) && sound(unit.1)).then_some(Self { crop, turns, unit })
    }

    /// Where a place of the page is in the file. One beside the page is moved to its edge.
    pub fn to_file(&self, (x, y): (f32, f32)) -> Point {
        let (x, y) = (f64::from(x), f64::from(y));
        let (crop, unit) = (self.crop, self.unit);
        let (x, y) = match self.turns {
            0 => (crop.left + x * unit.0, crop.top - y * unit.1),
            1 => (crop.left + y * unit.0, crop.bottom + x * unit.1),
            2 => (crop.right - x * unit.0, crop.bottom + y * unit.1),
            _ => (crop.right - y * unit.0, crop.top - x * unit.1),
        };
        Point {
            x: x.clamp(crop.left, crop.right),
            y: y.clamp(crop.bottom, crop.top),
        }
    }

    /// Where a place of the file is on the page.
    pub fn to_page(&self, Point { x, y }: Point) -> (f32, f32) {
        let (crop, unit) = (self.crop, self.unit);
        let from_left = (x - crop.left) / unit.0;
        let from_right = (crop.right - x) / unit.0;
        let from_top = (crop.top - y) / unit.1;
        let from_bottom = (y - crop.bottom) / unit.1;
        let (x, y) = match self.turns {
            0 => (from_left, from_top),
            1 => (from_bottom, from_left),
            2 => (from_right, from_bottom),
            _ => (from_top, from_right),
        };
        (x as f32, y as f32)
    }

    /// So many units of the file in points of the page, such as the width of a line.
    pub fn points(&self, units: f64) -> f32 {
        (units / self.unit.0) as f32
    }

    /// A line of text, named as it reads.
    fn quad(&self, [left, top, right, bottom]: [f32; 4]) -> Quad {
        Quad {
            top_left: self.to_file((left, top)),
            top_right: self.to_file((right, top)),
            bottom_left: self.to_file((left, bottom)),
            bottom_right: self.to_file((right, bottom)),
        }
    }
}

/// Without what a PDF can't hold.
fn written(text: &str) -> String {
    let kept = |c: &char| !c.is_control() || matches!(c, '\t' | '\n');
    text.trim().chars().filter(kept).collect()
}

/// Highlights these lines of a page: left, top, right and bottom of each. Nothing if none of
/// them has a size. `name` is a new ID.
pub fn highlight(
    space: &Space,
    page: usize,
    lines: &[[f32; 4]],
    shade: Shade,
    name: String,
) -> Option<Mark> {
    let has_size = |line: &&[f32; 4]| line[2] > line[0] && line[3] > line[1];
    let lines = lines.iter().filter(has_size);
    // One beside the page has shrunk to its edge, and the server would refuse all for it.
    let lies_there = |quad: &Quad| {
        let far = |a: Point, b: Point| (a.x - b.x).abs() + (a.y - b.y).abs() > SMALLEST;
        far(quad.top_left, quad.top_right) && far(quad.top_left, quad.bottom_left)
    };
    let quads = lines.map(|line| space.quad(*line)).filter(lies_there);
    let quads: Vec<Quad> = quads.collect();
    (!quads.is_empty()).then_some(Mark::Highlight {
        page,
        quads,
        color: shade.color,
        opacity: OPACITY,
        note: None,
        name,
    })
}

/// Lines that somebody drew on a page, `width` points thick. Nothing if there are none.
pub fn ink(
    space: &Space,
    page: usize,
    strokes: &[Vec<(f32, f32)>],
    width: f32,
    shade: Shade,
    name: String,
) -> Option<Mark> {
    let thinned = |stroke: &Vec<(f32, f32)>| {
        let mut kept: Vec<(f32, f32)> = vec![];
        for (at, point) in stroke.iter().enumerate() {
            let far = kept.last().is_none_or(|last| {
                (last.0 - point.0).abs() >= APART || (last.1 - point.1).abs() >= APART
            });
            // The last one says where the line ends.
            if far || at + 1 == stroke.len() {
                kept.push(*point);
            }
        }
        kept.into_iter().map(|point| space.to_file(point)).collect()
    };
    let strokes: Vec<Vec<Point>> = strokes.iter().map(thinned).collect();
    let strokes: Vec<_> = strokes.into_iter().filter(|it| !it.is_empty()).collect();
    let width = (f64::from(width) * space.unit.0).clamp(THINNEST, THICKEST);
    (!strokes.is_empty()).then_some(Mark::Ink {
        page,
        strokes,
        width,
        color: shade.color,
        opacity: 1.,
        note: None,
        name,
    })
}

/// A comment at a place of a page.
///
/// # Errors
///
/// Words for the person.
pub fn comment(
    space: &Space,
    page: usize,
    at: (f32, f32),
    text: &str,
    name: String,
) -> Result<Mark, &'static str> {
    let text = written(text);
    if text.is_empty() {
        return Err("Write something first.");
    }
    if text.len() > LONGEST {
        return Err("This comment is too long.");
    }
    Ok(Mark::Comment {
        page,
        at: space.to_file(at),
        text,
        color: HIGHLIGHTS[0].color,
        name,
    })
}

/// Something that somebody has put on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Noted {
    pub page: usize,
    /// How far down it is on the page, in points, if the file says.
    pub top: Option<f32>,
    pub author: Option<String>,
    /// Empty for one without words.
    pub text: String,
    /// What it is, such as "Highlight".
    pub what: &'static str,
    /// What takes it off the page. Nothing if it can't be told from another one there, or isn't
    /// a mark.
    pub remove: Option<Mark>,
}

/// What a kind of annotation is called, if it is a mark. The server removes no other ones.
fn called(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "Text" => "Comment",
        "Highlight" => "Highlight",
        "Ink" => "Drawing",
        "Underline" | "StrikeOut" | "Squiggly" | "FreeText" | "Line" | "Square" | "Circle"
        | "Polygon" | "PolyLine" | "Stamp" | "Caret" => "Mark",
        _ => return None,
    })
}

/// `names` says how often each name is on the page.
fn removal(page: usize, own: &Annotation, names: &HashMap<&str, usize>) -> Option<Mark> {
    called(&own.kind)?;
    let name = own.name.clone()?;
    (names.get(name.as_str()) == Some(&1)).then(|| Mark::Remove {
        page,
        name,
        text: own.text.clone(),
    })
}

/// Every mark in the file, and everything else with words, in the order of the pages and from the
/// top down. `sizes` are those of the pages as they are shown.
pub fn noted(pdf: &Pdf, sizes: &[(f32, f32)]) -> Vec<Noted> {
    let mut all = vec![];
    for (number, page) in pdf.pages.iter().enumerate() {
        let space = sizes.get(number).and_then(|size| Space::new(page, *size));
        let mut names = HashMap::new();
        for name in page
            .annotations
            .iter()
            .filter_map(|own| own.name.as_deref())
        {
            *names.entry(name).or_insert(0) += 1;
        }
        // The window of a comment repeats what the comment says.
        let shown = page.annotations.iter();
        let shown = shown.filter(|own| !own.hidden && own.kind != "Popup");
        let mut own: Vec<Noted> = shown
            .filter_map(|own| {
                let text = own.text.as_deref().unwrap_or_default().trim();
                let what = called(&own.kind);
                let corners = own.rect.zip(space).map(|(rect, space)| {
                    let at = |x, y| space.to_page(Point { x, y }).1;
                    at(rect.left, rect.top).min(at(rect.right, rect.bottom))
                });
                (what.is_some() || !text.is_empty()).then(|| Noted {
                    page: number,
                    top: corners,
                    author: own.author.clone().filter(|name| !name.trim().is_empty()),
                    text: text.to_owned(),
                    what: what.unwrap_or("Note"),
                    remove: removal(number, own, &names),
                })
            })
            .collect();
        let place = |own: &Noted| own.top.unwrap_or(0.);
        own.sort_by(|a, b| place(a).total_cmp(&place(b)));
        all.append(&mut own);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 200 wide and 100 high in the file, and not at its origin.
    fn page(rotate: u16) -> Page {
        Page {
            crop: Rect {
                left: 10.,
                bottom: 20.,
                right: 210.,
                top: 120.,
            },
            rotate,
            user_unit: 1.,
            annotations: vec![],
        }
    }

    fn space(rotate: u16) -> Space {
        let size = if rotate.is_multiple_of(180) {
            (200., 100.)
        } else {
            (100., 200.)
        };
        Space::new(&page(rotate), size).unwrap()
    }

    fn point(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn each_turn_has_its_own_corner_at_the_upper_left() {
        // The upper left corner, and a place 30 to the right of it and 5 further down.
        for (rotate, corner, near) in [
            (0, point(10., 120.), point(40., 115.)),
            (90, point(10., 20.), point(15., 50.)),
            (180, point(210., 20.), point(180., 25.)),
            (270, point(210., 120.), point(205., 90.)),
        ] {
            let space = space(rotate);
            assert_eq!(space.to_file((0., 0.)), corner, "{rotate}");
            assert_eq!(space.to_file((30., 5.)), near, "{rotate}");
            assert_eq!(space.to_page(near), (30., 5.), "{rotate}");
        }
    }

    #[test]
    fn a_line_is_named_as_it_reads_on_a_page_that_lies_on_its_side() {
        let shade = HIGHLIGHTS[0];
        let lines = [[10., 20., 40., 30.], [0.; 4], [10., 300., 40., 310.]];
        let mark = highlight(&space(90), 3, &lines, shade, "n1".into());
        let Some(Mark::Highlight { page, quads, .. }) = mark else {
            unreachable!()
        };
        // A space that isn't drawn has no box, and the last line lies below the page.
        assert_eq!((page, quads.len()), (3, 1));
        // Text that runs to the right on screen runs upwards in the file.
        assert_eq!(quads[0].top_left, point(30., 30.));
        assert_eq!(quads[0].top_right, point(30., 60.));
        assert_eq!(quads[0].bottom_left, point(40., 30.));
        assert_eq!(quads[0].bottom_right, point(40., 60.));
        let nothing = highlight(&space(0), 0, &[[0.; 4]], shade, "n2".into());
        assert_eq!(nothing, None);
    }

    #[test]
    fn the_size_on_screen_decides_how_large_a_unit_is() {
        // Shown twice as large as the file's numbers say.
        let twice = Space::new(&page(0), (400., 200.)).unwrap();
        assert_eq!(twice.to_file((60., 10.)), point(40., 115.));
        let stroke = vec![(0., 0.), (0.1, 0.1), (60., 10.), (60.1, 10.)];
        let mark = ink(&twice, 0, &[stroke, vec![]], 4., PENS[0], "n1".into());
        let Some(Mark::Ink { strokes, width, .. }) = mark else {
            unreachable!()
        };
        // The second point says nothing, and the last one always stays.
        assert_eq!((strokes.len(), strokes[0].len(), width), (1, 3, 2.));
        assert_eq!(twice.points(width), 4.);
        // Somebody drew on over the edge of the page.
        assert_eq!(twice.to_file((900., -9.)), point(210., 120.));
        assert_eq!(Space::new(&page(0), (0., 0.)), None);
        assert_eq!(ink(&twice, 0, &[vec![]], 4., PENS[0], "n2".into()), None);
    }

    #[test]
    fn a_comment_holds_only_what_a_pdf_takes() {
        let write = |text: &str| comment(&space(0), 0, (1., 1.), text, "n1".into());
        assert!(write(" \n ").is_err());
        assert!(write(&"x".repeat(LONGEST + 1)).is_err());
        let Ok(Mark::Comment { text, .. }) = write(" one\u{1b}\r\ntwo ") else {
            unreachable!()
        };
        assert_eq!(text, "one\ntwo");
    }

    #[test]
    fn comments_are_listed_from_the_top_down() {
        let note = |kind: &str, top: f64, text: &str| Annotation {
            kind: kind.into(),
            rect: Some(Rect {
                left: 20.,
                bottom: top - 10.,
                right: 30.,
                top,
            }),
            author: Some("Mira".into()),
            text: Some(text.into()),
            name: None,
            hidden: false,
        };
        let mut first = page(0);
        first.annotations = vec![
            note("Text", 50., "below"),
            note("Highlight", 110., "above"),
            note("Popup", 110., "above"),
            note("Ink", 115., " "),
        ];
        let pdf = Pdf {
            pages: vec![page(0), first],
        };
        let all = noted(&pdf, &[(200., 100.); 2]);
        let words: Vec<_> = all
            .iter()
            .map(|own| (own.what, own.text.as_str()))
            .collect();
        // A drawing says nothing, and is there to be removed.
        let wanted = [
            ("Drawing", ""),
            ("Highlight", "above"),
            ("Comment", "below"),
        ];
        assert_eq!(words, wanted);
        assert_eq!((all[1].page, all[1].top), (1, Some(10.)));
        // Without the size of the page it still says what there is.
        assert_eq!(noted(&pdf, &[])[1].top, None);
    }

    #[test]
    fn only_a_mark_that_can_be_found_again_can_be_removed() {
        let own = |kind: &str, name: Option<&str>| Annotation {
            kind: kind.into(),
            rect: None,
            author: None,
            text: Some(" Why? ".into()),
            name: name.map(Into::into),
            hidden: false,
        };
        let mut first = page(0);
        first.annotations = vec![
            own("Text", Some("a")),
            own("Text", None),
            own("Text", Some("twice")),
            own("Ink", Some("twice")),
            own("Link", Some("l")),
        ];
        let pdf = Pdf { pages: vec![first] };
        let all = noted(&pdf, &[]);
        assert_eq!(all.len(), 5);
        // It says what it saw just as it stands there.
        let wanted = Mark::Remove {
            page: 0,
            name: "a".into(),
            text: Some(" Why? ".into()),
        };
        assert_eq!(all[0].remove, Some(wanted));
        assert!(all[1..].iter().all(|own| own.remove.is_none()));
    }
}
