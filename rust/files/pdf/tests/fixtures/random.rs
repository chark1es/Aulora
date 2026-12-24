//! Random documents and edits.

use crate::fixtures::document::{Sheet, file};
use crate::fixtures::{FORMS, File, Form, amend, newest, shortened};
use aulora_pdf::{Highlight, Page, Point, Quad};
use rand::{Rng, rngs::StdRng};

const NOTE: &str =
    "<< /Type /Annot /Subtype /Text /Rect [50 50 70 70] /NM (kept) /Contents (before) >>";

fn sheet(random: &mut StdRng) -> Sheet {
    let low = |random: &mut StdRng| f64::from(random.random_range(-200..100));
    let (left, bottom) = (low(random), low(random));
    let width = f64::from(random.random_range(300..900));
    let height = f64::from(random.random_range(300..900));
    let mut media = [left, bottom, left + width, bottom + height];
    if random.random_bool(0.2) {
        media = [media[2], media[3], media[0], media[1]];
    }
    let inner = [
        left + 20.0,
        bottom + 30.0,
        left + width - 10.0,
        bottom + height - 40.0,
    ];
    let crop = random.random_bool(0.3).then_some(inner);
    Sheet {
        media,
        crop,
        rotate: [0, 0, 90, 180, 270, -90, 450][random.random_range(0..7)],
        unit: random.random_bool(0.2).then_some(2.5),
        scanned: random.random_bool(0.25),
        extra: match random.random_range(0..4) {
            0 => String::new(),
            1 => format!("/Annots [{NOTE}]"),
            2 => "/Annots 100 0 R".into(),
            _ => "/Annots 101 0 R".into(),
        },
    }
}

fn made(random: &mut StdRng) -> (File, Form) {
    let sheets: Vec<Sheet> = (0..random.random_range(1..5))
        .map(|_| sheet(random))
        .collect();
    let mut made = file(&sheets);
    made.set(100, "[102 0 R]");
    made.set(101, "[]");
    made.set(102, NOTE);
    (made, FORMS[random.random_range(0..3)])
}

pub fn document(random: &mut StdRng) -> Vec<u8> {
    let (made, form) = made(random);
    made.build(form)
}

/// The first page's object in every document.
const PAGE: u32 = 4;

/// The ways `varied` can bend a document.
pub const KINDS: usize = 11;

fn pick<'a>(random: &mut StdRng, from: &[&'a str]) -> &'a str {
    from[random.random_range(0..from.len())]
}

/// Adds to the first page, after any `/Annots` it had is taken out.
fn annotated(made: &mut File, entry: &str) {
    let mut body = made.body(PAGE).to_owned();
    for had in [format!("/Annots [{NOTE}]"), "/Annots 100 0 R".into()] {
        body = body.replace(&had, "");
    }
    made.set(PAGE, body.replace("/Annots 101 0 R", ""));
    made.add(PAGE, entry);
}

/// What can be changed before the file is written: references of another
/// generation, a `/Parent` of its own, strays and names held apart.
fn bend(random: &mut StdRng, made: &mut File, kind: usize) {
    match kind {
        0 => {
            let asked = random.random_range(0..3);
            annotated(made, &format!("/Annots 100 {asked} R"));
            made.objects.get_mut(&100).unwrap().generation = random.random_range(0..3);
        }
        1 => {
            let body = made.body(PAGE).replace("/Parent 2 0 R", "/Parent 103 0 R");
            made.set(PAGE, body);
            let said = pick(
                random,
                &["", "/Rotate 90", "/Rotate null", "/CropBox [0 0 250 250]"],
            );
            made.set(
                103,
                format!("<< /Type /Pages /Kids [4 0 R] /Count 1 {said} >>"),
            );
        }
        2 => {
            let entry = pick(
                random,
                &[
                    "/Extra << \u{f}Font << /A 1 >> >>",
                    "/Extra << /Rotate 90<< >> >>",
                    "/Extra [<< /A 1 ) >>]",
                    "/Extra << /Sound [1 2] >>",
                ],
            );
            made.add(PAGE, entry);
        }
        _ => held_apart(random, made, kind),
    }
}

/// Names, nulls and generations kept in objects of their own.
fn held_apart(random: &mut StdRng, made: &mut File, kind: usize) {
    match kind {
        3 => {
            annotated(made, "/Annots [104 0 R]");
            let name = pick(random, &["(kept)", "(0-0)", "(1-0)"]);
            made.set(
                104,
                "<< /Type /Annot /Subtype /Text /Rect [1 1 9 9] /NM 105 0 R >>",
            );
            made.set(105, name);
        }
        4 => {
            let entry = pick(
                random,
                &["/Rotate null", "/CropBox null", "/Rotate 106 0 R"],
            );
            made.add(
                2,
                pick(random, &["", "/Rotate 90", "/CropBox [0 0 250 250]"]),
            );
            made.set(106, "null");
            made.add(PAGE, entry);
        }
        5 => {
            made.add(PAGE, "/Rotate 107 1 R");
            made.set(107, "90");
            made.objects.get_mut(&107).unwrap().generation = random.random_range(0..3);
        }
        _ => {}
    }
}

/// What is changed by writing after the file: freed objects, further words
/// that look like `startxref`, loose tables and older generations.
fn extend(random: &mut StdRng, made: &File, bytes: Vec<u8>, kind: usize) -> Vec<u8> {
    let free = |random: &mut StdRng| {
        let generation = pick(random, &["00000", "00001", "00003"]);
        format!("0000000000 {generation} f ")
    };
    match kind {
        6 => {
            let number = [100, 102, 5][random.random_range(0..3)];
            let line = free(random);
            amend(&bytes, &[], &[(number, &line)])
        }
        7 => {
            let old = newest(&bytes);
            let word = pick(
                random,
                &["oldstartxref", "%startxref", "/startxref", "startxref"],
            );
            let line = free(random);
            let mut later = amend(&bytes, &[], &[(102, &line)]);
            later.extend(format!("{word}\n{old}\n%%EOF\n").bytes());
            later
        }
        8 => {
            let mut loose = shortened(&made.build(Form::Table));
            if random.random_bool(0.5) {
                let page = made
                    .body(PAGE)
                    .replace("/MediaBox", "/Rotate 180 /MediaBox");
                loose.extend(format!("4 0 obj\n{page}\nendobj\n").bytes());
            }
            loose
        }
        9 => {
            let line = free(random);
            let freed = amend(&bytes, &[], &[(PAGE, &line)]);
            amend(&freed, &[(PAGE, 0, made.body(PAGE))], &[])
        }
        10 => {
            let line = free(random);
            let freed = amend(&bytes, &[], &[(102, &line)]);
            amend(&freed, &[(102, 0, NOTE)], &[])
        }
        _ => bytes,
    }
}

/// A random document bent towards what two readers might take differently.
pub fn varied(random: &mut StdRng, kind: usize) -> Vec<u8> {
    let (mut made, form) = made(random);
    bend(random, &mut made, kind);
    let bytes = made.build(form);
    extend(random, &made, bytes, kind)
}

/// A quadrilateral inside the page's shown box, turned by some angle.
fn quad(random: &mut StdRng, page: &Page) -> Quad {
    let shown = page.crop;
    let (width, height) = (shown.right - shown.left, shown.top - shown.bottom);
    let x = shown.left + width * random.random_range(0.3..0.7);
    let y = shown.bottom + height * random.random_range(0.3..0.7);
    let angle: f64 = match random.random_range(0..3) {
        0 => 0.0,
        1 => std::f64::consts::FRAC_PI_2 * f64::from(random.random_range(0..4)),
        _ => random.random_range(0.0..6.3),
    };
    let long = width.min(height) * random.random_range(0.05..0.25);
    let tall = width.min(height) * random.random_range(0.01..0.05);
    let at = |along: f64, up: f64| Point {
        x: x + along * angle.cos() - up * angle.sin(),
        y: y + along * angle.sin() + up * angle.cos(),
    };
    Quad {
        top_left: at(0.0, tall),
        top_right: at(long, tall),
        bottom_left: at(0.0, 0.0),
        bottom_right: at(long, 0.0),
    }
}

pub fn edits(random: &mut StdRng, pages: &[Page], name: &str) -> Vec<Highlight> {
    (0..random.random_range(1..4))
        .map(|i| {
            let page = random.random_range(0..pages.len());
            let mut made =
                crate::common::highlight(page, [0.0, 0.0, 1.0, 1.0], &format!("{name}-{i}"));
            made.quads = (0..random.random_range(1..4))
                .map(|_| quad(random, &pages[page]))
                .collect();
            // Any colour that darkens white enough to be seen and not so far
            // that text is lost.
            made.color = [(); 3].map(|()| f64::from(random.random_range(5..=10)) / 10.0);
            made.color[random.random_range(0..3)] = f64::from(random.random_range(5..=7)) / 10.0;
            made.opacity = f64::from(random.random_range(4..=10)) / 10.0;
            made
        })
        .collect()
}
