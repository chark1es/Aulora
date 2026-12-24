//! Files that are refused, with the reason a user is shown.

mod common;
mod fixtures;

use aulora_pdf::{Document, Limits};
use common::*;
use fixtures::document::{CATALOG, PAGES, Sheet, file, simple};
use fixtures::{FORMS, File, Form, deflate};

const ENCRYPTED: &str = "the file is encrypted";
const SIGNED: &str = "the file is digitally signed";
const BROKEN: &str = "the file's cross-reference is damaged";
const DAMAGED: &str = "the file is damaged";
const TREE: &str = "the file's page tree is damaged or ambiguous";
const SIZE: &str = "a page's size or rotation can't be read";
const XFA: &str = "the file is an XFA form whose pages are drawn by the form itself";

const PAGE: u32 = 4;

fn plain() -> File {
    file(&[Sheet::default(), Sheet::default()])
}

fn each_form(made: &File, why: &str) {
    for form in FORMS {
        assert_eq!(refused(&made.build(form)), why, "{form:?}");
    }
}

#[test]
fn an_encryption_entry_is_refused_however_it_is_written() {
    for entry in [
        "/Encrypt 30 0 R",
        "/Encrypt null",
        "/Encr#79pt << /Filter /Standard >>",
        "/Encrypt 99 0 R",
    ] {
        let mut made = plain();
        made.set(30, "<< /Filter /Standard /V 1 >>");
        made.trailer = format!("/Root 1 0 R {entry}");
        each_form(&made, ENCRYPTED);
    }
}

/// A trailer further back in the chain counts too, as does a hybrid file's
/// stream.
#[test]
fn encryption_named_only_by_an_older_section_is_refused() {
    let mut made = plain();
    made.trailer = "/Root 1 0 R /Encrypt 3 0 R".into();
    for form in FORMS {
        let mut bytes = made.build(form);
        let old = last_offset(&bytes);
        let at = bytes.len();
        bytes.extend(
            format!("xref\n0 0\ntrailer\n<< /Size 60 /Root 1 0 R /Prev {old} >>\nstartxref\n{at}\n%%EOF\n")
                .bytes(),
        );
        assert_eq!(refused(&bytes), ENCRYPTED, "{form:?}");
    }
    let hybrid = plain().build(Form::Hybrid);
    let at = find(&hybrid, "/Type /XRef");
    let mut bytes = hybrid[..at].to_vec();
    bytes.extend_from_slice(b"/Encrypt 3 0 R ");
    let shift = bytes.len() - at;
    bytes.extend_from_slice(&hybrid[at..]);
    // Only what follows the stream's dictionary has moved.
    let old = last_offset(&bytes);
    let moved = String::from_utf8_lossy(&bytes[bytes.len() - 40..]).into_owned();
    assert!(moved.contains(&old.to_string()));
    let fixed = replace(
        &bytes,
        &format!("startxref\n{old}"),
        &format!("startxref\n{}", old + shift),
    );
    assert_eq!(refused(&fixed), ENCRYPTED);
}

fn last_offset(bytes: &[u8]) -> usize {
    let text = String::from_utf8_lossy(bytes);
    let at = text.rfind("startxref\n").unwrap() + 10;
    text[at..].lines().next().unwrap().parse().unwrap()
}

/// Where `text` last stands.
fn find(bytes: &[u8], text: &str) -> usize {
    bytes
        .windows(text.len())
        .rposition(|w| w == text.as_bytes())
        .expect("text in the file")
}

fn replace(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    let at = find(bytes, from);
    [&bytes[..at], to.as_bytes(), &bytes[at + from.len()..]].concat()
}

#[test]
fn a_signature_is_found_wherever_it_stands() {
    let range = "/ByteRange [0 1 2 3] /Contents <00>";
    for body in [
        format!("<< /Type /Sig {range} >>"),
        format!("<< /Filter /Adobe.PPKLite {range} >>"),
        "<< /Type /Sig >>".into(),
        "<< /Type /DocTimeStamp >>".into(),
        format!("[ 1 [ << /Deep << {range} >> >> ] ]"),
        // A repeated key hides neither reading.
        "<< /Type /Other /Type /Sig >>".into(),
        "<< /Byte#52ange [0 1 2 3] >>".into(),
        "<< /FT /Sig /V 40 0 R >>".into(),
    ] {
        let mut made = plain();
        made.set(30, body.clone());
        for form in FORMS {
            assert_eq!(refused(&made.build(form)), SIGNED, "{form:?} {body}");
        }
    }
}

#[test]
fn a_signature_field_is_judged_with_what_it_inherits() {
    let mut made = plain();
    made.add(CATALOG, "/AcroForm 30 0 R");
    made.set(30, "<< /Fields [31 0 R] /SigFlags 3 >>");
    made.set(31, "<< /FT /Sig /Kids [32 0 R] >>");
    made.set(32, "<< /T (below) /Parent 31 0 R /V 33 0 R >>");
    made.set(33, "<< /Reason (hidden) >>");
    each_form(&made, SIGNED);
    // A form that awaits a signature has none yet.
    made.set(32, "<< /T (below) /Parent 31 0 R >>");
    for form in FORMS {
        open(&made.build(form));
    }
}

#[test]
fn a_permissions_entry_is_a_signature() {
    for perms in [
        "/Perms << /DocMDP 30 0 R >>",
        "/Perms << /UR3 30 0 R >>",
        "/Perms 30 0 R",
    ] {
        let mut made = plain();
        made.add(CATALOG, perms);
        each_form(&made, SIGNED);
    }
}

/// A reference to an object written as `null` holds nothing. One to nothing at
/// all, or to an empty object, stays a signature: readers could differ.
#[test]
fn a_signature_value_that_refers_to_null_is_no_signature() {
    let field = |value: &str| {
        let mut made = plain();
        made.add(CATALOG, "/AcroForm 30 0 R");
        made.set(30, "<< /Fields [31 0 R] /SigFlags 3 >>");
        made.set(31, format!("<< /FT /Sig /T (s) /V {value} >>"));
        made.set(33, "null");
        made.set(34, "");
        made.set(35, "<< /Reason (hidden) >>");
        made
    };
    for form in FORMS {
        open(&field("33 0 R").build(form));
    }
    for value in ["99 0 R", "34 0 R", "35 0 R", "33 0 R /V 35 0 R"] {
        each_form(&field(value), SIGNED);
    }
    let perms = |value: &str| {
        let mut made = plain();
        made.add(CATALOG, &format!("/Perms {value}"));
        made.set(33, "null");
        made.set(34, "");
        made.set(35, "<< >>");
        made
    };
    for form in FORMS {
        open(&perms("33 0 R").build(form));
    }
    each_form(&perms("99 0 R"), SIGNED);
    each_form(&perms("34 0 R"), SIGNED);
}

#[test]
fn an_xfa_form_that_draws_the_pages_is_refused() {
    let form = |entries: &str, catalog: &str| {
        let mut made = plain();
        made.add(CATALOG, &format!("/AcroForm << {entries} >> {catalog}"));
        made.set(30, "<< /FT /Tx /T (a) >>");
        made
    };
    each_form(&form("/XFA 30 0 R /Fields []", ""), XFA);
    each_form(&form("/XFA 30 0 R", ""), XFA);
    each_form(
        &form("/XFA 30 0 R /Fields [30 0 R]", "/NeedsRendering true"),
        XFA,
    );
    // Pages of their own, with the form beside them.
    let beside = form("/XFA 30 0 R /Fields [30 0 R]", "/NeedsRendering false");
    for shape in FORMS {
        open(&beside.build(shape));
    }
}

#[test]
fn a_cross_reference_that_needs_guessing_is_refused() {
    let whole = simple(Form::Table);
    let offset = last_offset(&whole);
    let startxref = format!("startxref\n{offset}");
    let cases = [
        replace(&whole, &startxref, &format!("startxref\n{}", offset + 3)),
        replace(&whole, &startxref, "startxref\n999999"),
        replace(&whole, &startxref, "startxref\n-1"),
        replace(&whole, "%%EOF\n", "%%EOF\nstartxref\n0"),
        // The right offset, with nothing to say the file ends there.
        replace(&whole, "%%EOF\n", &format!("%%EOF\n{startxref}\n")),
        // Entries out by a byte that isn't blank, as after a damaged transfer.
        replace(&whole, "\n1 0 obj", "\nx1 0 obj"),
        replace(&whole, "xref\n0 ", "xref\n1 "),
        replace(&whole, " 00000 n \n", " 00000 x \n"),
        replace(&whole, "/Size ", "/Sized "),
        replace(&whole, "/Root 1 0 R", "/Root 1 0 R /Root 2 0 R"),
        replace(&whole, "/Root 1 0 R", "/Root << >>"),
        replace(&whole, "/Root 1 0 R", "/Root 1 0 R /Prev 0"),
        replace(
            &whole,
            "/Root 1 0 R",
            &format!("/Root 1 0 R /Prev {offset}"),
        ),
    ];
    for (i, bytes) in cases.iter().enumerate() {
        let found = Document::open(bytes, Limits::default()).err();
        assert_eq!(found.map(|why| why.0), Some(BROKEN), "case {i}");
    }
}

#[test]
fn a_stream_that_lists_too_little_or_wrongly_is_refused() {
    let whole = simple(Form::Stream);
    for (from, to) in [
        ("/Type /XRef", "/Type /Other"),
        ("/W [1 4 2]", "/W [1 0 2]"),
        ("/W [1 4 2]", "/W [1 4 9]"),
        ("/Index [", "/Index [99 1000 "),
    ] {
        assert_eq!(refused(&replace(&whole, from, to)), BROKEN, "{to}");
    }
    let wrong = replace(&whole, "/Type /ObjStm /N ", "/Type /ObjStm /N 9");
    assert!([BROKEN, DAMAGED].contains(&refused(&wrong)));
}

/// A hybrid's table and stream that say different things of one object are two
/// readings of the file, whether the table places it or calls it free.
#[test]
fn a_hybrid_section_that_contradicts_itself_is_refused() {
    let whole = simple(Form::Hybrid);
    // The section that names the stream, given an entry of its own.
    let empty = find(&whole, "xref\n0 0\n");
    let font = find(&whole[..empty], "5 0 obj");
    for entry in [format!("{font:010} 00000 n "), "0000000000 00000 f ".into()] {
        let listed = format!("xref\n1 1\n{entry}\n");
        let bytes = replace(&whole, "xref\n0 0\n", &listed);
        assert_eq!(refused(&bytes), BROKEN, "{entry}");
    }
}

#[test]
fn the_header_must_start_the_file() {
    let mut late = b"junk\n".to_vec();
    late.extend(simple(Form::Table));
    assert_eq!(refused(&late), "not a PDF");
}

#[test]
fn a_page_tree_that_could_be_read_two_ways_is_refused() {
    let tree = |kids: &str, count: u32| {
        let mut made = plain();
        made.set(
            PAGES,
            format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>"),
        );
        made
    };
    // A page twice, a loop, a count that isn't true, a kid that isn't there.
    each_form(&tree("4 0 R 4 0 R", 2), TREE);
    each_form(&tree("4 0 R 2 0 R", 2), TREE);
    each_form(&tree("4 0 R 6 0 R", 3), TREE);
    each_form(&tree("4 0 R 90 0 R", 2), TREE);
    each_form(&tree("4 0 R << /Type /Page >>", 2), TREE);
    // A node that calls itself a page and has kids.
    let mut typed = plain();
    let root = "<< /Type /Page /Kids [4 0 R 6 0 R] /Count 2 >>";
    typed.set(PAGES, root);
    each_form(&typed, TREE);
    let mut twice = plain();
    twice.add(PAGE, "/Annots [] /Annots []");
    each_form(&twice, TREE);
}

#[test]
fn a_page_without_a_readable_size_is_refused() {
    let sized = |page: &str| {
        let mut made = plain();
        made.set(PAGE, format!("<< /Type /Page /Parent 2 0 R {page} >>"));
        made
    };
    for page in [
        "",
        "/MediaBox [0 0 612]",
        "/MediaBox [0 0 0 792]",
        "/MediaBox [0 0 612 1e99]",
        "/MediaBox [0 0 612 99999999999]",
        "/MediaBox [0 0 612 792] /Rotate 45",
        "/MediaBox [0 0 612 792] /CropBox [700 0 800 10]",
        "/MediaBox [0 0 612 792] /UserUnit 0",
        "/MediaBox [0 0 612 792] /UserUnit -2",
    ] {
        each_form(&sized(page), SIZE);
    }
}

#[test]
fn an_object_that_cannot_be_read_is_refused() {
    for body in [
        "<< /A >>",
        "[1 2",
        "(open",
        "<< /A nonsense >>",
        "nonsense",
        "<zz>",
        "<< /A 1 endobj",
        // Passing over the end of an object would run into the next.
        "<< /A 1 endobj 99 0 obj >>",
    ] {
        let mut made = plain();
        made.set(30, body);
        for form in FORMS {
            let why = refused(&made.build(form));
            assert!([DAMAGED, BROKEN].contains(&why), "{form:?} {body}: {why}");
        }
    }
}

#[test]
fn a_compression_that_isnt_undone_here_is_refused() {
    let mut made = plain();
    let data = deflate(b"40 0 null");
    made.stream(30, "/Type /ObjStm /N 1 /First 5 /Filter /LZWDecode", &data);
    let bytes = made.build(Form::Table);
    let at = last_offset(&bytes);
    // Name object 40 as held in it, by a stream section over the table.
    let mut listed = bytes.clone();
    let start = listed.len();
    let rows = [2u8, 30, 0];
    listed.extend(
        format!("60 0 obj\n<< /Type /XRef /Size 61 /W [1 1 1] /Index [40 1] /Root 1 0 R /Prev {at} /Length 3 >>\nstream\n")
            .bytes(),
    );
    listed.extend(rows);
    listed.extend(format!("\nendstream\nendobj\nstartxref\n{start}\n%%EOF\n").bytes());
    assert_eq!(
        refused(&listed),
        "the file uses a compression that isn't supported"
    );
}

/// Stray tokens are passed over in an object nothing is made of, as readers
/// do, but not in the catalog, a page or the tree.
#[test]
fn a_stray_token_is_refused_only_where_it_could_matter() {
    let stray = "<< /FontName /Arial,Unicode MS /StemV 0 ) 1 2 >>";
    let mut made = plain();
    made.set(30, stray);
    for form in FORMS {
        open(&made.build(form));
    }
    for (number, why) in [(CATALOG, DAMAGED), (PAGES, TREE), (PAGE, TREE)] {
        let mut made = plain();
        made.add(number, "Stray");
        each_form(&made, why);
    }
    // Out of step, a signature's words can turn up as values.
    for body in [
        "<< /A x /ByteRange >>",
        "<< /A /ByteRange [0 1] >>",
        "<< /FT x /Sig /V 1 >>",
    ] {
        let mut made = plain();
        made.set(30, body);
        for form in FORMS {
            assert!(
                [SIGNED, DAMAGED].contains(&refused(&made.build(form))),
                "{body}"
            );
        }
    }
}

#[test]
fn a_repeated_catalog_key_counts_only_if_it_is_read() {
    let mut made = plain();
    made.add(CATALOG, "/PageMode /UseNone /PageMode /UseOutlines");
    for form in FORMS {
        open(&made.build(form));
    }
    made.add(CATALOG, &format!("/Pages {PAGES} 0 R"));
    each_form(&made, DAMAGED);
}

#[test]
fn an_entry_at_offset_zero_holds_nothing_whatever_its_generation() {
    let mut made = plain();
    made.set(30, "null");
    let whole = made.build(Form::Table);
    let at = find(&whole, "30 0 obj");
    let entry = format!("{at:010} 00000 n \n");
    open(&replace(&whole, &entry, "0000000000 65536 n \n"));
}

/// qpdf skips an object numbered past a third of the file's length, so a
/// longer file would show it one the shorter didn't.
#[test]
fn objects_numbered_past_what_the_file_can_hold_are_refused() {
    let mut made = plain();
    made.set(5_000, "null");
    // A table would list every number below it and lengthen the file to suit.
    assert_eq!(refused(&made.build(Form::Stream)), BROKEN);
}

/// New objects numbered there would be lost in the same way.
#[test]
fn new_objects_that_readers_would_skip_are_not_written() {
    let why = "the file numbers its objects too far apart";
    let mut referring = plain();
    referring.set(30, "<< /Nothing 90000 0 R >>");
    let mut sized = plain();
    sized.trailer = "/Root 1 0 R".into();
    let whole = sized.build(Form::Table);
    let at = find(&whole, "/Size ");
    let digits = whole[at + 6..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    let huge = [&whole[..at + 6], b"90000", &whole[at + 6 + digits..]].concat();
    for bytes in [referring.build(Form::Table), huge] {
        let asked = [highlight(0, [20.0, 728.0, 220.0, 746.0], "a")];
        assert_eq!(apply(&bytes, &asked).unwrap_err().0, why);
    }
}

/// The place an object stream is said to hold an object must name it.
#[test]
fn an_object_stream_that_names_another_object_is_refused() {
    let mut made = plain();
    let entries = "/Type /ObjStm /N 1 /First 5 /Filter /FlateDecode";
    made.stream(30, entries, &deflate(b"41 0 null"));
    let whole = made.build(Form::Table);
    let at = last_offset(&whole);
    let mut bytes = whole.clone();
    let start = bytes.len();
    bytes.extend(
        format!("60 0 obj\n<< /Type /XRef /Size 61 /W [1 1 1] /Index [40 1] /Root 1 0 R /Prev {at} /Length 3 >>\nstream\n")
            .bytes(),
    );
    bytes.extend([2u8, 30, 0]);
    bytes.extend(format!("\nendstream\nendobj\nstartxref\n{start}\n%%EOF\n").bytes());
    assert_eq!(refused(&bytes), BROKEN);
}

/// Two numbers placed at one index can't both be what the stream holds there.
#[test]
fn two_numbers_placed_at_one_index_are_refused() {
    let mut made = plain();
    let entries = "/Type /ObjStm /N 1 /First 5 /Filter /FlateDecode";
    made.stream(30, entries, &deflate(b"40 0 null"));
    let base = made.build(Form::Table);
    let both = fixtures::packing(&base, 60, &[(40, 30, 0), (41, 30, 0)]);
    assert_eq!(refused(&both), BROKEN);
}
