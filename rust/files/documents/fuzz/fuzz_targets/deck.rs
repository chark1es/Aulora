//! Any slide, presentation and layout take any edit or refuse it for a reason:
//! see `package::judge`.
#![no_main]

mod package;

use aulora_documents::{
    Align, DeckModel, Document, Edit, Format, Geometry, Limits, Line, ListKind, Paint, SlideEdit,
    TextChange, TextFormat,
};
use libfuzzer_sys::fuzz_target;
use package::{BETWEEN, OPEN, judge, links, package};

const MAIN: &str = "ppt/presentation.xml";

fn root(name: &str, inner: &str) -> String {
    format!(
        "<p:{name} xmlns:p=\"{OPEN}/presentationml/2006/main\" \
         xmlns:a=\"{OPEN}/drawingml/2006/main\" \
         xmlns:r=\"{OPEN}/officeDocument/2006/relationships\">{inner}</p:{name}>"
    )
}

fn titled(name: &str, place: &str) -> String {
    let shape = format!(
        "<p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Title\"/><p:cNvSpPr/><p:nvPr>\
         <p:ph type=\"title\"/></p:nvPr></p:nvSpPr><p:spPr>{place}</p:spPr><p:txBody><a:bodyPr/>\
         <a:p><a:r><a:t>x</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld>"
    );
    root(name, &shape)
}

fn wrapped(slide: &str, presentation: &str, layout: Option<&str>) -> Vec<u8> {
    let place = "<a:xfrm><a:off x=\"1\" y=\"2\"/><a:ext cx=\"3\" cy=\"4\"/></a:xfrm>";
    let (second, notes) = (titled("sld", ""), titled("notes", ""));
    let (master, plain) = (titled("sldMaster", place), titled("sldLayout", ""));
    let slides = ["slides/s1.xml", "slides/s2.xml"];
    let main = links(&[
        ("rId1", "slideMaster", "m.xml"),
        ("rId2", "slide", slides[0]),
        ("rId3", "slide", slides[1]),
    ]);
    let first = links(&[
        ("rId1", "slideLayout", "../l.xml"),
        ("rId2", "notesSlide", "../n.xml"),
    ]);
    let other = links(&[("rId1", "slideLayout", "../l.xml")]);
    let back = links(&[("rId1", "slide", "slides/s1.xml")]);
    let laid = links(&[("rId1", "slideLayout", "l.xml")]);
    package(
        &[
            (MAIN, "presentationml.presentation.main"),
            ("ppt/slides/s1.xml", "presentationml.slide"),
            ("ppt/slides/s2.xml", "presentationml.slide"),
            ("ppt/n.xml", "presentationml.notesSlide"),
            ("ppt/m.xml", "presentationml.slideMaster"),
            ("ppt/l.xml", "presentationml.slideLayout"),
        ],
        &[
            (MAIN, presentation),
            ("ppt/_rels/presentation.xml.rels", &main),
            ("ppt/slides/s1.xml", slide),
            ("ppt/slides/_rels/s1.xml.rels", &first),
            ("ppt/slides/s2.xml", &second),
            ("ppt/slides/_rels/s2.xml.rels", &other),
            ("ppt/n.xml", &notes),
            ("ppt/_rels/n.xml.rels", &back),
            ("ppt/m.xml", &master),
            ("ppt/_rels/m.xml.rels", &laid),
            ("ppt/l.xml", layout.unwrap_or(&plain)),
        ],
    )
}

fn format(bits: usize) -> TextFormat {
    let on = |bit: usize| (bits & bit > 0).then_some(bits & 1 > 0);
    TextFormat {
        bold: on(2),
        italic: on(4),
        underline: on(8),
        strike: on(16),
        size: (bits & 32 > 0).then_some(40),
        color: (bits & 64 > 0).then(|| "c00000".into()),
        font: (bits & 128 > 0).then(|| "A & B".into()),
    }
}

/// An edit of a paragraph, or None if the slide has no text.
fn worded(model: &DeckModel, slide: usize, [kind, _, b, c, d]: [usize; 5]) -> Option<Edit> {
    let shapes = model.slides.get(slide)?.shapes.iter();
    let shapes = shapes.filter_map(|s| Some((s.text?, &s.paragraphs)));
    let shapes: Vec<_> = shapes.filter(|s| !s.1.is_empty()).collect();
    let (text, paragraphs) = *shapes.get(b % shapes.len().max(1))?;
    let paragraph = c % paragraphs.len();
    let seen = paragraphs[paragraph].text.clone();
    let length = seen.chars().count();
    let at = d % (length + 1);
    Some(Edit::SlideStructure(match kind {
        6 => SlideEdit::FormatText {
            slide,
            text,
            paragraph,
            seen,
            start: at / 2,
            end: at,
            format: format(c),
            clear: d % 2 == 1,
        },
        7 => SlideEdit::FormatParagraph {
            slide,
            text,
            paragraph,
            seen,
            align: (d & 1 > 0).then_some(Align::Right),
            level: (d & 2 > 0).then_some(1),
            list: (d & 4 > 0).then_some(ListKind::Number),
            no_list: d & 12 == 8,
        },
        8 => SlideEdit::SplitParagraph {
            slide,
            text,
            paragraph,
            seen,
            at,
        },
        9 => SlideEdit::JoinParagraphs {
            slide,
            text,
            paragraph,
            seen,
        },
        _ => {
            let change = TextChange {
                seen,
                start: at,
                end: length.min(at + 1),
                text: " a & b".into(),
            };
            return Some(Edit::Slide {
                slide,
                shape: text,
                paragraph,
                change,
            });
        }
    }))
}

fn edit(model: &DeckModel, [kind, a, b, c, d]: [usize; 5]) -> Option<Edit> {
    let seen = model.slides.len();
    let slide = a % seen.max(1);
    let shape = || {
        let shapes = &model.slides.get(slide)?.shapes;
        shapes.get(b % shapes.len().max(1))
    };
    let red = || Paint::Solid {
        color: "c00000".into(),
    };
    let paint = |bits: usize| match bits % 3 {
        0 => None,
        1 => Some(Paint::None),
        _ => Some(red()),
    };
    Some(Edit::SlideStructure(match kind {
        0 => SlideEdit::MoveSlide {
            seen,
            from: slide,
            to: b % seen.max(1),
        },
        1 => SlideEdit::AddSlide {
            seen,
            at: a % (seen + 1),
            layout: 0,
        },
        2 => SlideEdit::DuplicateSlide { seen, slide },
        3 => SlideEdit::RemoveSlide { seen, slide },
        4 => {
            let shape = shape()?;
            let was = shape.geometry.unwrap_or_default();
            SlideEdit::PlaceShape {
                slide,
                shape: shape.id,
                seen: shape.geometry,
                geometry: Geometry {
                    x: c as i64,
                    rotation: (d % 3) as i64 * 5_400_000,
                    flip_horizontal: d % 2 == 1,
                    ..was
                },
            }
        }
        5 => SlideEdit::StyleShape {
            slide,
            shape: shape()?.id,
            fill: paint(c),
            line: (d % 2 == 1).then(|| Line {
                paint: paint(c / 3),
                width: (d & 2 > 0).then_some(12_700),
            }),
        },
        _ => return worded(model, slide, [kind, a, b, c, d]),
    }))
}

fuzz_target!(|data: &[u8]| {
    let [kind, a, b, c, d, parts @ ..] = data else {
        return;
    };
    let Ok(parts) = std::str::from_utf8(parts) else {
        return;
    };
    let mut parts = parts.split(BETWEEN);
    let (Some(slide), Some(presentation)) = (parts.next(), parts.next()) else {
        return;
    };
    let bytes = wrapped(slide, presentation, parts.next());
    let Ok(document) = Document::open(Format::Pptx, &bytes, Limits::default()) else {
        return;
    };
    let (Ok(model), Ok(_)) = (document.deck(), document.outline()) else {
        return;
    };
    let choices = [kind % 11, *a, *b, *c, *d].map(usize::from);
    if let Some(edit) = edit(&model, choices) {
        judge(Format::Pptx, &bytes, edit);
    }
});
