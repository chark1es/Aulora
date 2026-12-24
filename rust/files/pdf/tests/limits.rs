//! Each bound applies, none relies on what a file declares, and work stays
//! near linear.

mod common;
mod fixtures;

use aulora_pdf::{Document, Limits};
use common::*;
use fixtures::document::{PAGES, Sheet, file, page_number};
use fixtures::{FORMS, File, Form, deflate};
use std::time::{Duration, Instant};

const TOO_MUCH: &str = "the file is too complex to edit";
const LINE: [f64; 4] = [20.0, 728.0, 220.0, 746.0];

fn under(bytes: &[u8], limits: Limits) -> Option<&'static str> {
    Document::open(bytes, limits).err().map(|why| why.0)
}

fn three() -> File {
    file(&[Sheet::default(), Sheet::default(), Sheet::default()])
}

#[test]
fn each_limit_on_reading_applies() {
    let limits = Limits::default();
    for form in FORMS {
        let bytes = three().build(form);
        assert_eq!(under(&bytes, limits), None);
        let tight = [
            Limits {
                objects: 5,
                ..limits
            },
            Limits { pages: 2, ..limits },
            Limits {
                tree_depth: 0,
                ..limits
            },
            Limits { depth: 1, ..limits },
            Limits {
                values: 3,
                ..limits
            },
        ];
        for (i, tight) in tight.into_iter().enumerate() {
            assert_eq!(under(&bytes, tight), Some(TOO_MUCH), "{form:?} {i}");
        }
        let small = Limits {
            input: bytes.len() as u64 - 1,
            ..limits
        };
        assert_eq!(under(&bytes, small), Some("the file is too large to edit"));
    }
    let bytes = three().build(Form::Stream);
    for tight in [
        Limits {
            stream: 100,
            ..limits
        },
        Limits {
            inflated: 100,
            ..limits
        },
    ] {
        assert_eq!(under(&bytes, tight), Some(TOO_MUCH));
    }
}

#[test]
fn a_prev_chain_has_a_limit() {
    let mut bytes = three().build(Form::Table);
    for round in 0..3 {
        let name = format!("r{round}");
        bytes = apply(&bytes, &[highlight(0, LINE, &name)]).unwrap().bytes;
    }
    let limits = Limits::default();
    let four = Limits {
        sections: 4,
        ..limits
    };
    assert_eq!(under(&bytes, four), None);
    // Fewer objects than the chain lists together, more than any one section.
    let most = Limits {
        objects: 12,
        ..limits
    };
    assert_eq!(under(&bytes, most), Some(TOO_MUCH));
    let three = Limits {
        sections: 3,
        ..limits
    };
    assert_eq!(under(&bytes, three), Some(TOO_MUCH));
}

/// A stream that inflates to far more than the limit is stopped as it grows.
#[test]
fn a_decompression_bomb_is_stopped() {
    let mut made = three();
    let mut inner = b"40 0 ".to_vec();
    inner.resize(80 << 20, b' ');
    inner.extend(b"null");
    let mut data = deflate(&inner);
    assert!(data.len() < 1 << 20);
    // Cut short: read to its end it would be found damaged, so only stopping
    // at the limit answers that it is too much.
    data.truncate(data.len() - 10);
    let entries = "/Type /ObjStm /N 1 /First 5 /Filter /FlateDecode";
    made.stream(30, entries, &data);
    let whole = made.build(Form::Table);
    // Object 40 is listed as held in it by a stream laid over the table.
    let text = String::from_utf8_lossy(&whole);
    let at = text.rfind("startxref\n").unwrap() + 10;
    let old = text[at..].lines().next().unwrap();
    let mut bytes = whole.clone();
    let start = bytes.len();
    bytes.extend(
        format!("60 0 obj\n<< /Type /XRef /Size 61 /W [1 1 1] /Index [40 1] /Root 1 0 R /Prev {old} /Length 3 >>\nstream\n")
            .bytes(),
    );
    bytes.extend([2u8, 30, 0]);
    bytes.extend(format!("\nendstream\nendobj\nstartxref\n{start}\n%%EOF\n").bytes());
    let started = Instant::now();
    assert_eq!(under(&bytes, Limits::default()), Some(TOO_MUCH));
    assert!(started.elapsed() < Duration::from_secs(20));
}

/// Objects laid one inside another, each read to the far end, would be
/// quadratic work: the bytes parsed are counted.
#[test]
fn overlapping_objects_cannot_be_read_over_and_over() {
    let count = 4_000;
    let mut bytes = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    // Each object is a string that holds all that follow it.
    for number in 1..=count {
        offsets.push(bytes.len());
        bytes.extend(format!("{number} 0 obj (").bytes());
    }
    bytes.extend(vec![b' '; 1 << 18]);
    bytes.extend(b")".repeat(count));
    bytes.push(b'\n');
    let at = bytes.len();
    bytes.extend(format!("xref\n0 {}\n0000000000 65535 f \n", count + 1).bytes());
    for offset in offsets {
        bytes.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    bytes.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n",
            count + 1
        )
        .bytes(),
    );
    let limits = Limits {
        inflated: 0,
        ..Limits::default()
    };
    let started = Instant::now();
    assert_eq!(under(&bytes, limits), Some(TOO_MUCH));
    assert!(started.elapsed() < Duration::from_secs(60));
}

#[test]
fn each_limit_on_writing_applies() {
    let bytes = three().build(Form::Table);
    let asked = |limits| {
        let document = Document::open(&bytes, limits).unwrap();
        let mut one = highlight(0, LINE, "a");
        one.quads.push(one.quads[0]);
        let two = [one, highlight(1, LINE, "b")];
        document.highlight(&seen(&document), &two).map(|_| ())
    };
    let limits = Limits::default();
    asked(limits).unwrap();
    for tight in [
        Limits {
            highlights: 1,
            ..limits
        },
        Limits { quads: 2, ..limits },
        Limits {
            appended: 1_000,
            ..limits
        },
    ] {
        assert_eq!(asked(tight).unwrap_err().0, TOO_MUCH);
    }
}

/// An array every page shares is copied into each highlighted one, which the
/// limit on what is appended bounds.
#[test]
fn a_shared_array_cannot_multiply_without_bound() {
    let sheet = Sheet {
        extra: "/Annots 1000 0 R".into(),
        ..Sheet::default()
    };
    let mut made = file(&vec![sheet; 200]);
    made.set(1001, "<< /Type /Annot /Subtype /Text /Rect [0 0 1 1] >>");
    made.set(1000, format!("[{}]", "1001 0 R ".repeat(10_000)));
    let bytes = made.build(Form::Table);
    let asked: Vec<_> = (0..200).map(|p| highlight(p, LINE, "a")).collect();
    let limits = Limits {
        appended: 4 << 20,
        ..Limits::default()
    };
    let document = Document::open(&bytes, limits).unwrap();
    let why = document.highlight(&seen(&document), &asked).unwrap_err();
    assert_eq!(why.0, TOO_MUCH);
}

#[test]
fn ten_thousand_highlights_in_one_call() {
    let bytes = file(&vec![Sheet::default(); 10]).build(Form::Stream);
    let asked: Vec<_> = (0..10_000)
        .map(|i| highlight(i % 10, LINE, &format!("n{i}")))
        .collect();
    let started = Instant::now();
    let done = apply(&bytes, &asked).unwrap();
    let took = started.elapsed();
    println!("10,000 highlights: {took:?}, {} bytes", done.bytes.len());
    // Two objects each, and the cross-reference.
    assert_eq!(done.added.len(), 20_001);
    assert_eq!(done.replaced.len(), 10);
    assert!(took < Duration::from_secs(60), "{took:?}");
}

#[test]
fn a_file_of_a_hundred_thousand_pages() {
    let mut made = File::new();
    made.set(1, format!("<< /Type /Catalog /Pages {PAGES} 0 R >>"));
    let kids: String = (0..100_000)
        .map(|i| format!("{} 0 R ", page_number(i)))
        .collect();
    let tree = format!("<< /Type /Pages /Kids [{kids}] /Count 100000 /MediaBox [0 0 612 792] >>");
    made.set(PAGES, tree);
    for i in 0..100_000 {
        made.set(page_number(i), "<< /Type /Page /Parent 2 0 R >>");
    }
    for form in [Form::Table, Form::Stream] {
        let bytes = made.build(form);
        let started = Instant::now();
        let asked = [highlight(99_999, LINE, "a")];
        let done = apply(&bytes, &asked).unwrap();
        let took = started.elapsed();
        println!("100,000 pages, {form:?}: {took:?}");
        assert!(took < Duration::from_secs(90), "{took:?}");
        assert_eq!(open(&done.bytes).pages().len(), 100_000);
    }
}

/// The page takes its array into itself, and the two together may be more than
/// one object is allowed, though neither is alone.
/// Under a node that says `/Rotate null` every page is looked at through
/// `/Parent` as well. The nodes above are shared, so they are gone through once.
#[test]
fn many_pages_far_down_a_doubtful_tree_take_bounded_time() {
    let (pages, depth) = (20_000, 200);
    let mut file = File::new();
    file.set(1, "<< /Type /Catalog /Pages 2 0 R >>");
    for node in 2..2 + depth {
        let above = match node {
            2 => "/MediaBox [0 0 612 792]".to_owned(),
            _ => format!("/Parent {} 0 R", node - 1),
        };
        let below = match node == 1 + depth {
            true => (0..pages).map(|p| format!("{} 0 R ", 1000 + p)).collect(),
            false => format!("{} 0 R", node + 1),
        };
        let turn = if node == 1 + depth {
            "/Rotate null"
        } else {
            ""
        };
        file.set(
            node,
            format!("<< /Type /Pages /Count {pages} /Kids [{below}] {above} {turn} >>"),
        );
    }
    for page in 0..pages {
        file.set(
            1000 + page,
            format!("<< /Type /Page /Parent {} 0 R >>", 1 + depth),
        );
    }
    let bytes = file.build(Form::Table);
    let started = Instant::now();
    assert_eq!(open(&bytes).pages().len(), pages as usize);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_page_that_would_become_too_large_is_refused_as_such() {
    let sheet = Sheet {
        extra: "/Annots 30 0 R".into(),
        ..Sheet::default()
    };
    let mut made = file(&[sheet]);
    made.set(30, format!("[{}]", "null ".repeat(60)));
    let bytes = made.build(Form::Table);
    let limits = Limits {
        values: 70,
        ..Limits::default()
    };
    let document = Document::open(&bytes, limits).unwrap();
    let asked = [highlight(0, LINE, "a")];
    let why = document.highlight(&seen(&document), &asked).unwrap_err();
    assert_eq!(why.0, TOO_MUCH);
}

/// Kids, fields and what a scan finds wait in memory, so none may outnumber
/// the objects a file may list.
#[test]
fn what_waits_to_be_read_is_bounded_by_the_objects() {
    let limits = Limits {
        objects: 20,
        ..Limits::default()
    };
    let many: String = (100..130).map(|n| format!("{n} 0 R ")).collect();
    let mut kids = file(&[Sheet::default()]);
    kids.set(
        PAGES,
        format!("<< /Type /Pages /Kids [{many}] /Count 30 >>"),
    );
    let mut fields = file(&[Sheet::default()]);
    fields.add(1, &format!("/AcroForm << /Fields [{many}] >>"));
    for made in [kids, fields] {
        assert_eq!(under(&made.build(Form::Table), limits), Some(TOO_MUCH));
    }
    // A loose table, and definitions that only reading through would find.
    let mut loose = fixtures::shortened(&file(&[Sheet::default()]).build(Form::Table));
    for number in 100..130 {
        loose.extend(format!("{number} 0 obj\nnull\nendobj\n").bytes());
    }
    assert_eq!(under(&loose, limits), Some(TOO_MUCH));
}
