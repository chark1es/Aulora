//! For each default limit, a file that makes a call hold as much as the limit
//! lets it.

use crate::common::highlight;
use crate::fixtures::document::{PAGES, Sheet, file, page_number};
use crate::fixtures::{File, Form, deflate, long_headers};
use aulora_pdf::{Highlight, Limits};

const LINE: [f64; 4] = [20.0, 728.0, 220.0, 746.0];
const PAGE: u32 = 4;

pub type Case = (&'static str, Vec<u8>, Vec<Highlight>);

fn one() -> Vec<Highlight> {
    vec![highlight(0, LINE, "a")]
}

fn plain() -> File {
    file(&[Sheet::default()])
}

/// A file as large as is taken: the output and its check copy it.
fn input() -> Case {
    let mut made = plain();
    let size = Limits::default().input as usize - (1 << 20);
    made.stream(30, "", &vec![b' '; size]);
    ("input", made.build(Form::Table), one())
}

fn streams() -> u32 {
    let limits = Limits::default();
    (limits.inflated / limits.stream) as u32
}

/// Object streams that inflate to all that is allowed, held while the result
/// is read again.
fn inflated(mut made: File) -> File {
    let limits = Limits::default();
    let size = limits.stream as usize - 1024;
    for i in 0..streams() {
        let mut data = format!("{} 0 null", 40 + i).into_bytes();
        data.resize(size, b' ');
        let entries = "/Type /ObjStm /N 1 /First 5 /Filter /FlateDecode";
        made.stream(30 + i, entries, &deflate(&data));
    }
    made
}

fn inflating() -> Case {
    let base = inflated(plain()).build(Form::Table);
    let held: Vec<_> = (0..streams()).map(|i| (40 + i, 30 + i, 0)).collect();
    let bytes = crate::fixtures::packing(&base, 60, &held);
    ("inflated streams", bytes, one())
}

/// The highlighted page as large as one object may be: it is parsed to plan
/// the edit and twice more to check it.
fn values() -> Case {
    let mut made = plain();
    let count = Limits::default().values - 100;
    let entries: String = (0..count).map(|i| format!("/k{i} () ")).collect();
    made.add(PAGE, &entries);
    ("values in one page", made.build(Form::Table), one())
}

/// As many objects as may be listed.
fn objects() -> Case {
    let mut made = plain();
    for number in 10..Limits::default().objects as u32 - 10 {
        made.set(number, "[]");
    }
    ("objects", made.build(Form::Table), one())
}

fn pages() -> Case {
    let count = Limits::default().pages;
    let mut made = File::new();
    made.set(1, format!("<< /Type /Catalog /Pages {PAGES} 0 R >>"));
    let kids: String = (0..count)
        .map(|i| format!("{} 0 R ", page_number(i)))
        .collect();
    let tree = format!("<< /Type /Pages /Kids [{kids}] /Count {count} /MediaBox [0 0 612 792] >>");
    made.set(PAGES, tree);
    for i in 0..count {
        made.set(page_number(i), "<< /Type /Page /Parent 2 0 R >>");
    }
    ("pages", made.build(Form::Table), one())
}

fn highlights() -> Case {
    let limits = Limits::default();
    let asked = (0..limits.highlights)
        .map(|i| {
            let mut made = highlight(0, LINE, &format!("n{i}"));
            made.quads = vec![made.quads[0]; limits.quads / limits.highlights];
            made
        })
        .collect();
    ("highlights", plain().build(Form::Table), asked)
}

/// Pages that each take a copy of one large array, to all that may be added.
fn appended() -> Case {
    let sheet = Sheet {
        extra: "/Annots 1000 0 R".into(),
        ..Sheet::default()
    };
    let mut made = file(&vec![sheet; 80]);
    made.set(1001, "<< /Type /Annot /Subtype /Text /Rect [0 0 1 1] >>");
    made.set(1000, format!("[{}]", "1001 0 R ".repeat(80_000)));
    let asked = (0..80).map(|p| highlight(p, LINE, "a")).collect();
    ("appended", made.build(Form::Table), asked)
}

fn headers() -> Case {
    let each = Limits::default().objects / 8 - 100;
    ("stream headers", long_headers(8, each), one())
}

/// The heaviest of the above in one file: the largest page, all that may be
/// inflated, and the rest of the input taken up.
fn together() -> Case {
    let mut made = inflated(plain());
    let count = Limits::default().values - 100;
    let entries: String = (0..count).map(|i| format!("/k{i} () ")).collect();
    made.add(PAGE, &entries);
    for number in 100..200_000 {
        made.set(number, "[]");
    }
    made.stream(50, "", &vec![b' '; 80 << 20]);
    let base = made.build(Form::Table);
    let held: Vec<_> = (0..streams()).map(|i| (40 + i, 30 + i, 0)).collect();
    let bytes = crate::fixtures::packing(&base, 200_001, &held);
    ("together", bytes, one())
}

/// Every large object a call can have parsed at one time, each as large as is
/// allowed: the catalog and its form, the page, its array and an annotation.
fn at_once() -> Case {
    let count = Limits::default().values - 100;
    let entries: String = (0..count).map(|i| format!("/k{i} () ")).collect();
    let half: String = (0..count / 2).map(|i| format!("/p{i} () ")).collect();
    let mut made = plain();
    made.add(1, "/AcroForm 1000 0 R");
    made.set(1000, format!("<< /Fields [] {entries} >>"));
    made.add(1, &half);
    made.add(PAGE, &format!("/Annots 1001 0 R {half}"));
    made.set(1001, format!("[1002 0 R {}]", "null ".repeat(count / 3)));
    made.set(1002, format!("<< {entries} >>"));
    ("objects at once", made.build(Form::Table), one())
}

/// Sections that list the same free numbers, with generations, up to the
/// records allowed.
fn records() -> Case {
    let mut bytes = plain().build(Form::Table);
    let each = Limits::default().objects - 100;
    let mut data = Vec::with_capacity(each * 3);
    for _ in 0..each {
        data.extend([0u8, 0, 1]);
    }
    let data = deflate(&data);
    for section in 0..3 {
        let (previous, at) = (crate::fixtures::newest(&bytes), bytes.len());
        let head = format!(
            "{} 0 obj\n<< /Type /XRef /Size 100 /W [1 1 1] /Index [50 {each}] /Root 1 0 R \
             /Prev {previous} /Filter /FlateDecode /Length {} >>\nstream\n",
            40 + section,
            data.len()
        );
        bytes.extend(head.bytes());
        bytes.extend(&data);
        bytes.extend(format!("\nendstream\nendobj\nstartxref\n{at}\n%%EOF\n").bytes());
    }
    ("records", bytes, one())
}

/// Pages with arrays of their own that all refer to one annotation with a long
/// name.
pub fn long_names() -> Case {
    let sheets: Vec<Sheet> = (0..300)
        .map(|_| Sheet {
            extra: "/Annots [1000 0 R]".into(),
            ..Sheet::default()
        })
        .collect();
    let mut made = file(&sheets);
    let name = "n".repeat(64 << 10);
    made.set(1000, format!("<< /Type /Annot /NM ({name}) >>"));
    let asked = (0..300).map(|p| highlight(p, LINE, "a")).collect();
    ("long names", made.build(Form::Table), asked)
}

pub fn files() -> impl Iterator<Item = Case> {
    let made: [fn() -> Case; 11] = [
        input, inflating, values, objects, pages, highlights, appended, headers, together, at_once,
        records,
    ];
    made.into_iter().map(|make| make())
}
