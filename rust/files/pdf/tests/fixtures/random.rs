//! Random documents and edits.

use crate::fixtures::document::{Sheet, file};
use crate::fixtures::{FORMS, Form};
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

pub fn document(random: &mut StdRng) -> Vec<u8> {
    let sheets: Vec<Sheet> = (0..random.random_range(1..5))
        .map(|_| sheet(random))
        .collect();
    let mut made = file(&sheets);
    made.set(100, "[102 0 R]");
    made.set(101, "[]");
    made.set(102, NOTE);
    let form: Form = FORMS[random.random_range(0..3)];
    made.build(form)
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
            made.color = [(); 3].map(|()| f64::from(random.random_range(0..=10)) / 10.0);
            made.opacity = f64::from(random.random_range(1..=10)) / 10.0;
            made
        })
        .collect()
}
