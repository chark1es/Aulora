//! Files that PDFium, which the apps render with, and the specification read
//! differently, where the update would change what is shown.

mod common;
mod fixtures;

use aulora_pdf::{Document, Highlight, Limits};
use common::*;
use fixtures::document::{Sheet, file};
use fixtures::{File, Form, amend, newest, shortened};

const PAGE: u32 = 4;
const LINE: [f64; 4] = [20.0, 728.0, 220.0, 746.0];
const STALE: &str = "the file's references could be read two ways";
const BROKEN: &str = "the file's cross-reference is damaged";
const TREE: &str = "the file's page tree is damaged or ambiguous";
const STRAY: &str = "the page holds something that readers take differently";
const NOTE: &str = "<< /Type /Annot /Subtype /Text /Rect [200 300 220 320] /NM (keep) >>";

/// Why the file or the highlight is refused, or nothing.
fn verdict_of(bytes: &[u8], asked: Highlight) -> Option<&'static str> {
    let document = match Document::open(bytes, Limits::default()) {
        Ok(document) => document,
        Err(why) => return Some(why.0),
    };
    document
        .highlight(&seen(&document), &[asked])
        .err()
        .map(|why| why.0)
}

fn verdict(bytes: &[u8]) -> Option<&'static str> {
    verdict_of(bytes, highlight(0, LINE, "mark"))
}

fn plain() -> File {
    file(&[Sheet::default()])
}

fn with_note(annots: &str) -> File {
    let mut made = plain();
    made.add(PAGE, &format!("/Annots {annots}"));
    made.set(6, "[7 0 R]");
    made.set(7, NOTE);
    made
}

/// PDFium takes an object by its number whatever generation the reference
/// gives, so what the editor read as absent is there.
#[test]
fn a_reference_of_another_generation_is_refused() {
    for (asked, listed) in [(1, 0), (0, 1)] {
        let mut made = with_note(&format!("6 {asked} R"));
        made.objects.get_mut(&6).unwrap().generation = listed;
        assert_eq!(verdict(&made.build(Form::Table)), Some(STALE));
    }
    let item = with_note("[7 1 R]");
    assert_eq!(verdict(&item.build(Form::Table)), Some(STALE));
    for entry in ["/Rotate 30 1 R", "/CropBox 31 1 R"] {
        let mut made = plain();
        made.add(PAGE, entry);
        made.set(30, "90");
        made.set(31, "[0 0 300 300]");
        for form in [Form::Table, Form::Stream] {
            assert_eq!(verdict(&made.build(form)), Some(STALE), "{entry}");
        }
    }
    // The same generation on both sides is nothing to doubt.
    let mut aged = with_note("6 2 R");
    aged.objects.get_mut(&6).unwrap().generation = 2;
    assert_eq!(verdict(&aged.build(Form::Table)), None);
}

/// PDFium ignores a free entry of generation 0, and shows what was freed.
#[test]
fn a_reference_to_a_freed_object_is_refused() {
    for line in ["0000000000 00000 f ", "0000000000 00001 f "] {
        for freed in [6, 7] {
            let base = with_note("6 0 R").build(Form::Table);
            let bytes = amend(&base, &[], &[(freed, line)]);
            assert_eq!(verdict(&bytes), Some(STALE), "{freed} {line}");
        }
    }
    let mut turned = plain();
    turned.add(PAGE, "/Rotate 30 0 R");
    turned.set(30, "90");
    let bytes = amend(
        &turned.build(Form::Table),
        &[],
        &[(30, "0000000000 00001 f ")],
    );
    assert_eq!(verdict(&bytes), Some(STALE));
}

/// PDFium keeps the highest generation any section listed, so a rewritten page
/// of a lower one would never be seen.
#[test]
fn an_older_higher_generation_is_refused() {
    let mut made = plain();
    made.set(2, "<< /Type /Pages /Kids [4 20 R] /Count 1 >>");
    made.objects.get_mut(&PAGE).unwrap().generation = 20;
    let base = made.build(Form::Table);
    let page = made.body(PAGE).to_owned();
    let tree = "<< /Type /Pages /Kids [4 0 R] /Count 1 >>";
    let used = amend(&base, &[(4, 0, &page), (2, 0, tree)], &[]);
    assert_eq!(verdict(&used), Some(STALE));
    // Freed with a generation, then listed again below it.
    let base = plain().build(Form::Table);
    let freed = amend(&base, &[], &[(PAGE, "0000000000 00003 f ")]);
    let back = amend(&freed, &[(4, 0, plain().body(PAGE))], &[]);
    assert_eq!(verdict(&back), Some(STALE));
}

#[test]
fn a_startxref_inside_a_word_or_a_comment_is_refused() {
    let first = plain().build(Form::Table);
    let old = newest(&first);
    let later = apply(
        &first,
        &[highlight(0, [20.0, 400.0, 220.0, 418.0], "first")],
    );
    let later = later.unwrap().bytes;
    for tail in [
        format!("oldstartxref\n{old}\n%%EOF\n"),
        format!("%startxref\n{old}\n%%EOF\n"),
        format!("% see startxref\n{old}\n%%EOF\n"),
        format!("/startxref\n{old}\n%%EOF\n"),
        format!("startxref %x\n{old}\n%%EOF\n"),
        format!("startxref{old}\n%%EOF\n"),
    ] {
        let mut bytes = later.clone();
        bytes.extend(tail.bytes());
        assert_eq!(verdict(&bytes), Some(BROKEN), "{tail:?}");
    }
}

#[test]
fn a_loose_table_is_refused_where_a_scan_would_read_another_file() {
    let loose = shortened(&plain().build(Form::Table));
    let planted = "4 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] >>\nendobj\n";
    let mut bytes = loose.clone();
    bytes.extend(planted.bytes());
    assert_eq!(verdict(&bytes), Some(BROKEN));
}

/// Sections whose records take a byte each, or none, listing the same numbers
/// over and over: every record is counted.
#[test]
fn every_cross_reference_record_is_charged() {
    let mut bytes = plain().build(Form::Table);
    let data = fixtures::deflate(&vec![0u8; 8 * 990_000]);
    let index = " 1000 990000".repeat(8);
    for section in 0..4 {
        let (previous, at) = (newest(&bytes), bytes.len());
        let head = format!(
            "{} 0 obj\n<< /Type /XRef /Size 1000000 /W [0 1 0] /Index [{index}] /Root 1 0 R \
             /Prev {previous} /Filter /FlateDecode /Length {} >>\nstream\n",
            90 + section,
            data.len()
        );
        bytes.extend(head.bytes());
        bytes.extend(&data);
        bytes.extend(format!("\nendstream\nendobj\nstartxref\n{at}\n%%EOF\n").bytes());
    }
    let started = std::time::Instant::now();
    assert_eq!(verdict(&bytes), Some("the file is too complex to edit"));
    assert!(started.elapsed().as_secs() < 20);
}

#[test]
fn a_stray_token_anywhere_in_a_highlighted_page_is_refused() {
    for entry in [
        "/Extra << \u{f}Font << /A 1 >> >>",
        "/Extra [1 << /A 1 ) >>]",
        "/Extra << /Deeper << /Rotate 90<< >> >> >>",
    ] {
        let mut made = plain();
        made.add(PAGE, entry);
        for form in [Form::Table, Form::Stream] {
            assert_eq!(verdict(&made.build(form)), Some(STRAY), "{entry}");
        }
    }
}

/// PDFium and qpdf take what a page inherits through `/Parent`.
#[test]
fn a_parent_that_would_show_the_page_otherwise_is_refused() {
    let under = |listing: &str, parent: &str, page: &str| {
        let mut made = plain();
        made.set(
            2,
            format!("<< /Type /Pages /Kids [4 0 R] /Count 1 {listing} >>"),
        );
        let body = made.body(PAGE).replace("/Parent 2 0 R", "/Parent 6 0 R");
        made.set(PAGE, body);
        made.add(PAGE, page);
        made.set(
            6,
            format!("<< /Type /Pages /Kids [4 0 R] /Count 1 {parent} >>"),
        );
        verdict(&made.build(Form::Table))
    };
    assert_eq!(under("/Rotate 90", "/Rotate 180", ""), Some(TREE));
    assert_eq!(under("", "/CropBox [0 0 300 300]", ""), Some(TREE));
    assert_eq!(under("/Rotate 90", "", ""), Some(TREE));
    assert_eq!(under("/Rotate 90", "/Rotate 450", ""), None);
    assert_eq!(under("/Rotate 90", "/Rotate 180", "/Rotate 0"), None);
    // PDFium stops at a null and takes no rotation; the specification goes on.
    let mut null = plain();
    null.set(2, "<< /Type /Pages /Kids [4 0 R] /Count 1 /Rotate 90 >>");
    null.add(PAGE, "/Rotate null");
    assert_eq!(verdict(&null.build(Form::Table)), Some(TREE));
}

#[test]
fn a_control_character_in_text_is_refused() {
    let why = Some("the author or note holds a control character");
    let bytes = plain().build(Form::Table);
    let with = |author: &str, note: &str| {
        let mut asked = highlight(0, LINE, "mark");
        (asked.author, asked.note) = (author.into(), Some(note.into()));
        verdict_of(&bytes, asked)
    };
    for bad in ["a\u{1b}bc", "one\0two", "\u{7}", "\u{7f}", "\u{9b}31m"] {
        assert_eq!(with("Mira", bad), why, "{bad:?}");
        assert_eq!(with(bad, "note"), why, "{bad:?}");
    }
    assert_eq!(with("Mira", "tab\tand\r\nlines"), None);
}

#[test]
fn a_name_given_by_reference_is_seen() {
    let mut made = with_note("[7 0 R]");
    made.set(
        7,
        "<< /Type /Annot /Subtype /Text /Rect [1 1 2 2] /NM 8 0 R >>",
    );
    made.set(8, "(mark)");
    for form in [Form::Table, Form::Stream] {
        let why = verdict(&made.build(form));
        assert_eq!(why, Some("an annotation of this name is already there"));
    }
}

/// Multiplied onto white paper a highlight must darken it enough to be seen
/// and leave it light enough to read black text on.
#[test]
fn a_colour_and_opacity_that_cannot_highlight_are_refused() {
    let bytes = plain().build(Form::Table);
    let with = |color, opacity| {
        let mut asked = highlight(0, LINE, "mark");
        (asked.color, asked.opacity) = (color, opacity);
        verdict_of(&bytes, asked)
    };
    let unseen = Some("the highlight would be too faint to see");
    let hides = Some("the highlight would hide the text");
    assert_eq!(with([1.0, 0.85, 0.2], 0.000_001), unseen);
    assert_eq!(with([1.0, 1.0, 1.0], 1.0), unseen);
    assert_eq!(with([0.0, 0.0, 0.0], 1.0), hides);
    assert_eq!(with([0.0, 0.0, 1.0], 1.0), hides);
    assert_eq!(with([1.0, 1.0, 0.0], 1.0), None);
    assert_eq!(with([1.0, 0.0, 0.0], 1.0), None);
    assert_eq!(with([0.0, 0.0, 0.0], 0.2), None);
}

#[test]
fn a_null_signature_value_or_permission_is_absent() {
    let mut field = plain();
    field.add(1, "/AcroForm << /Fields [6 0 R] >>");
    field.set(6, "<< /FT /Sig /T (waiting) /V null >>");
    let mut perms = plain();
    perms.add(1, "/Perms null");
    for made in [field, perms] {
        for form in [Form::Table, Form::Stream] {
            assert_eq!(verdict(&made.build(form)), None);
        }
    }
}

#[test]
fn the_trailer_copied_into_an_update_counts_as_appended() {
    let mut made = plain();
    made.trailer += &format!(" /Extra ({})", "x".repeat(4096));
    let bytes = made.build(Form::Table);
    let limits = Limits {
        appended: 3_000,
        ..Limits::default()
    };
    let document = Document::open(&bytes, limits).unwrap();
    let asked = [highlight(0, LINE, "mark")];
    let why = document.highlight(&seen(&document), &asked).err();
    assert_eq!(
        why.map(|why| why.0),
        Some("the file is too complex to edit")
    );
}

/// An object stream that an older section freed with a generation is one
/// PDFium doesn't open. That matters only for what is read out of it.
#[test]
fn a_stream_pdfium_takes_as_freed_matters_only_for_what_is_read_from_it() {
    let sheet = Sheet::default();
    let entries = "/Type /ObjStm /N 1 /First 5 /Filter /FlateDecode";
    let update = |annots: &str| {
        let mut made = file(std::slice::from_ref(&sheet));
        made.add(PAGE, annots);
        made.stream(8, entries, &fixtures::deflate(b"9 0  [ ]"));
        let freed = amend(&made.build(Form::Table), &[], &[(8, "0000000000 00002 f ")]);
        // The stream is listed again, by a stream section that places object 9.
        let (previous, at) = (newest(&freed), freed.len());
        let mut bytes = freed.clone();
        bytes.extend(
            format!(
                "59 0 obj\n<< /Type /XRef /Size 60 /W [1 4 1] /Index [8 2] /Root 1 0 R /Prev \
                 {previous} /Length 12 >>\nstream\n"
            )
            .bytes(),
        );
        let held = freed.windows(7).position(|w| w == b"8 0 obj").unwrap() as u32;
        bytes.push(1);
        bytes.extend(held.to_be_bytes());
        bytes.extend([0, 2, 0, 0, 0, 8, 0]);
        bytes.extend(format!("\nendstream\nendobj\nstartxref\n{at}\n%%EOF\n").bytes());
        verdict(&bytes)
    };
    assert_eq!(update("/Annots 9 0 R"), Some(STALE));
    assert_eq!(update(""), None);
}

/// What follows an object before its `endobj` is nothing to the editor, and
/// an open string there swallows what follows for another reader.
#[test]
fn a_catalog_or_page_not_closed_by_endobj_is_refused() {
    for (number, why) in [(1, "the file is damaged"), (2, TREE), (PAGE, TREE)] {
        for junk in ["(", "(ndobj", "<< /More 1 >>"] {
            let mut made = plain();
            let body = format!("{}\n{junk}", made.body(number));
            made.set(number, body);
            assert_eq!(
                verdict(&made.build(Form::Table)),
                Some(why),
                "{number} {junk}"
            );
        }
    }
}

/// PDFium reads a box's entries as numbers whatever they are.
#[test]
fn an_unreadable_value_on_another_parent_is_refused() {
    for said in [
        "/CropBox [/x 0 250 250]",
        "/MediaBox [0 0 250 (a)]",
        "/Rotate /Quarter",
    ] {
        let mut made = plain();
        let body = made.body(PAGE).replace("/Parent 2 0 R", "/Parent 6 0 R");
        made.set(PAGE, body);
        made.set(
            6,
            format!("<< /Type /Pages /Kids [4 0 R] /Count 1 {said} >>"),
        );
        assert_eq!(verdict(&made.build(Form::Table)), Some(TREE), "{said}");
    }
}

/// A token that is no number and no word derails PDFium, and the array it is in
/// is copied into the page.
#[test]
fn a_token_that_is_no_number_is_a_stray() {
    for annots in [
        "[10nullR]",
        "[1endobj]",
        "[<< /Type /Annot /Rect [0 0 1-2 1] >>]",
    ] {
        assert_eq!(
            verdict(&with_note(annots).build(Form::Table)),
            Some(STRAY),
            "{annots}"
        );
        let mut apart = plain();
        apart.add(PAGE, "/Annots 30 0 R");
        apart.set(30, annots);
        assert_eq!(verdict(&apart.build(Form::Table)), Some(STRAY), "{annots}");
    }
    let mut open_array = plain();
    open_array.add(PAGE, "/Annots 30 0 R");
    open_array.set(30, "[] (");
    assert_eq!(verdict(&open_array.build(Form::Table)), Some(STRAY));
}

/// Reading through a file, PDFium is carried past objects by anything left
/// open between them.
#[test]
fn a_loose_table_over_anything_but_clean_objects_is_refused() {
    let mut made = plain();
    made.set(30, "null");
    let loose = shortened(&made.build(Form::Table));
    assert_eq!(verdict(&loose), None);
    // An object with no `endobj`, the next one following straight on.
    let end = loose.windows(7).position(|w| w == b"5 0 obj").unwrap() - 7;
    let mut open_ended = loose.clone();
    open_ended[end..end + 6].copy_from_slice(b"      ");
    assert_eq!(verdict(&open_ended), Some(BROKEN));
    for junk in ["<j", "(", "endo<j", "nonsense"] {
        let at = loose.windows(7).position(|w| w == b"5 0 obj").unwrap();
        // Over the end of the object before, so that no offset moves.
        let mut bytes = loose.clone();
        let from = at - junk.len() - 1;
        bytes[from..at - 1].copy_from_slice(junk.as_bytes());
        assert_eq!(verdict(&bytes), Some(BROKEN), "{junk}");
    }
}
