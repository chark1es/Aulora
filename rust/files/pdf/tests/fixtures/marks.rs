//! Ink and a comment that fit any page of the fixtures.
#![allow(dead_code)]

use aulora_pdf::{Comment, Ink, Point};

fn at(x: f64, y: f64) -> Point {
    Point { x, y }
}

pub fn ink(page: usize, name: &str) -> Ink {
    let like = super::common::highlight(page, [0.0, 0.0, 1.0, 1.0], name);
    Ink {
        page,
        strokes: vec![
            vec![at(100.0, 100.0), at(120.0, 130.0), at(140.0, 100.0)],
            vec![at(150.0, 150.0)],
        ],
        width: 3.0,
        color: [0.8, 0.1, 0.1],
        opacity: 1.0,
        author: like.author,
        note: None,
        date: like.date,
        name: like.name,
    }
}

pub fn comment(page: usize, name: &str) -> Comment {
    let like = super::common::highlight(page, [0.0, 0.0, 1.0, 1.0], name);
    Comment {
        page,
        at: at(200.0, 200.0),
        text: "Is this “right”?".into(),
        color: [1.0, 0.9, 0.3],
        author: like.author,
        date: like.date,
        name: like.name,
    }
}
