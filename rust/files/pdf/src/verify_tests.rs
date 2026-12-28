//! The check must refuse what a faulty writer would give it: each test writes
//! the update with one thing wrong.

use super::*;
use crate::edit::{self, Changes};
use crate::{Date, Highlight, Limits, Quad, Rect, update};

const PAGE: u32 = 3;

fn file() -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>",
        "<< /Type /Annot /Subtype /Text /Rect [0 0 1 1] >>",
        "<< /Unused true >>",
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut table = String::from("xref\n0 6\n0000000000 65535 f \n");
    for (i, body) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        out.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).bytes());
    }
    let at = out.len();
    out.extend(table.bytes());
    out.extend(format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n").bytes());
    out
}

fn asked() -> Highlight {
    let rect = Rect {
        left: 10.0,
        bottom: 10.0,
        right: 100.0,
        top: 30.0,
    };
    Highlight {
        page: 0,
        quads: vec![Quad::upright(rect)],
        color: [1.0, 1.0, 0.0],
        opacity: 1.0,
        author: "a".into(),
        note: Some("b".into()),
        date: Date {
            year: 2026,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        },
        name: "n".into(),
    }
}

/// Plan the edit, let `spoil` change what is to be written, and check it
/// against what was asked.
fn checked(
    spoil: impl FnOnce(&mut Vec<(ObjectId, Vec<u8>)>),
    after: impl FnOnce(&mut Vec<u8>),
    judged_as: impl FnOnce(&mut Highlight),
) -> Result<(), Refusal> {
    let bytes = file();
    let document = Document::open(&bytes, Limits::default()).unwrap();
    let mut highlight = asked();
    let mut changes: Changes = edit::plan(
        &document.reader,
        document.pages(),
        &[Mark::Highlight(highlight.clone())],
        &[],
        document.next,
    )
    .unwrap();
    let mut objects = std::mem::take(&mut changes.objects);
    let replaced = changes.pages.iter().map(|p| p.page);
    let declared: Vec<ObjectId> = changes.added.iter().copied().chain(replaced).collect();
    spoil(&mut objects);
    let mut written = update::append(&document.reader, objects, changes.next)?.bytes;
    after(&mut written);
    judged_as(&mut highlight);
    let asked = [Mark::Highlight(highlight)];
    check(&document, &written, &changes, &declared, &asked)
}

fn body(objects: &mut [(ObjectId, Vec<u8>)], number: u32) -> &mut Vec<u8> {
    let found = objects.iter_mut().find(|(id, _)| id.number == number);
    &mut found.unwrap().1
}

fn replace(body: &mut Vec<u8>, from: &str, to: &str) {
    let text = String::from_utf8(body.clone()).unwrap();
    assert!(text.contains(from), "{text}");
    *body = text.replacen(from, to, 1).into_bytes();
}

#[test]
fn the_sound_update_passes() {
    assert_eq!(checked(|_| {}, |_| {}, |_| {}), Ok(()));
}

#[test]
fn a_changed_prefix_is_refused() {
    let flipped = checked(|_| {}, |bytes| bytes[7] = b'6', |_| {});
    assert_eq!(flipped, Err(FAILED));
}

#[test]
fn a_page_that_lost_or_gained_something_is_refused() {
    let spoiled: [(&str, &str); 4] = [
        ("/MediaBox [0 0 612 792]", "/MediaBox [0 0 612 791]"),
        ("/Parent 2 0 R", "/Parent 2 0 R /More 1"),
        ("[4 0 R\n", "[\n"),
        ("6 0 R]", "5 0 R]"),
    ];
    for (from, to) in spoiled {
        let found = checked(|o| replace(body(o, PAGE), from, to), |_| {}, |_| {});
        assert_eq!(found, Err(FAILED), "{to}");
    }
}

#[test]
fn an_object_written_beyond_those_declared_is_refused() {
    let unused = ObjectId {
        number: 5,
        generation: 0,
    };
    let extra = |o: &mut Vec<_>| o.push((unused, b"<< /Unused false >>".to_vec()));
    assert_eq!(checked(extra, |_| {}, |_| {}), Err(FAILED));
    let missing = |o: &mut Vec<(ObjectId, Vec<u8>)>| o.retain(|(id, _)| id.number != 7);
    assert_eq!(checked(missing, |_| {}, |_| {}), Err(FAILED));
}

#[test]
fn an_annotation_that_reads_back_differently_is_refused() {
    let differs: [fn(&mut Highlight); 6] = [
        |h| h.name = "other".into(),
        |h| h.author = "other".into(),
        |h| h.note = Some("other".into()),
        |h| h.color = [0.0; 3],
        |h| h.quads[0].top_right.x += 1.0,
        |h| h.quads[0].bottom_left.y -= 1.0,
    ];
    for (i, differ) in differs.into_iter().enumerate() {
        assert_eq!(checked(|_| {}, |_| {}, differ), Err(FAILED), "{i}");
    }
}

/// What a page inherits can turn it without the page being touched, even by
/// an object that is declared.
#[test]
fn a_page_that_is_shown_differently_is_refused() {
    let bytes = file();
    let document = Document::open(&bytes, Limits::default()).unwrap();
    let asked = [Mark::Highlight(asked())];
    let mut changes = edit::plan(
        &document.reader,
        document.pages(),
        &asked,
        &[],
        document.next,
    )
    .unwrap();
    let mut objects = std::mem::take(&mut changes.objects);
    let tree = ObjectId {
        number: 2,
        generation: 0,
    };
    let turned = b"<< /Type /Pages /Kids [3 0 R] /Count 1 /Rotate 90 >>";
    objects.push((tree, turned.to_vec()));
    let replaced = changes.pages.iter().map(|p| p.page);
    let mut declared: Vec<ObjectId> = changes.added.iter().copied().chain(replaced).collect();
    declared.push(tree);
    let written = update::append(&document.reader, objects, changes.next).unwrap();
    let found = check(&document, &written.bytes, &changes, &declared, &asked);
    assert_eq!(found, Err(FAILED));
}
