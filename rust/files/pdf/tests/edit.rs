//! What an edit writes: the original as a prefix, only the declared objects,
//! and every key of a rewritten page kept.

mod common;
mod fixtures;

use common::*;
use fixtures::document::{PAGES, Sheet, file, mixed, simple};
use fixtures::{FORMS, Form};

const PAGE: u32 = 4;
const LINE: [f64; 4] = [20.0, 728.0, 220.0, 746.0];

#[test]
fn a_highlight_is_appended_in_the_files_own_form() {
    for form in FORMS {
        let before = simple(form);
        let done = apply(&before, &[highlight(0, LINE, "one")]).unwrap();
        let added = appended(&before, &done.bytes);
        assert!(added.contains("/Subtype /Highlight"), "{form:?}");
        assert!(added.contains("/BM /Multiply"));
        assert!(added.contains("/QuadPoints [20 746 220 746 20 728 220 728]"));
        assert!(added.contains("/Rect [20 728 220 746]"));
        assert_eq!(done.replaced.len(), 1);
        assert_eq!(done.replaced[0].number, PAGE);
        // The annotation, its appearance and, for a stream, the cross-reference.
        let streamed = form == Form::Stream;
        assert_eq!(done.added.len(), 2 + usize::from(streamed), "{form:?}");
        assert_eq!(added.contains("/Type /XRef"), streamed, "{form:?}");
        assert_eq!(added.contains("\ntrailer"), !streamed, "{form:?}");
        assert!(done.bytes.ends_with(b"%%EOF\n"));
        assert_eq!(open(&done.bytes).pages(), open(&before).pages());
    }
}

#[test]
fn no_highlights_give_the_file_back() {
    for form in FORMS {
        let before = simple(form);
        let done = apply(&before, &[]).unwrap();
        assert_eq!(done.bytes, before);
        assert!(done.added.is_empty() && done.replaced.is_empty());
    }
}

/// The page dictionary as it is written in the update.
fn rewritten(added: &str, number: u32) -> &str {
    let start = added.find(&format!("\n{number} 0 obj\n")).map(|at| at + 1);
    let start = start.or_else(|| added.starts_with(&format!("{number} 0 obj")).then_some(0));
    let from = &added[start.expect("the page is rewritten")..];
    &from[from.find('\n').unwrap() + 1..from.find("\nendobj").unwrap()]
}

#[test]
fn a_rewritten_page_keeps_every_key_byte_for_byte() {
    let odd = "/Unknown << /Deep [1.500 (a \\) paren) <4A6B> /N#61me null] >> \
               % a comment\n /Trans << /S /Wipe >>";
    for form in FORMS {
        let sheet = Sheet {
            extra: odd.into(),
            ..Sheet::default()
        };
        let made = file(&[sheet]);
        let before = made.build(form);
        let done = apply(&before, &[highlight(0, LINE, "one")]).unwrap();
        let added = appended(&before, &done.bytes);
        let page = rewritten(&added, PAGE);
        let original = made.body(PAGE);
        let kept = &original[..original.len() - 2];
        assert!(page.starts_with(kept), "{form:?}: {page}");
        assert!(page[kept.len()..].starts_with("\n/Annots ["), "{page}");
    }
}

const NOTE: &str = "<< /Type /Annot /Subtype /Text /Rect [1 1 2 2] /NM (old) >>";

/// Where the existing annotations are.
fn with_annots(form: Form, annots: &str, extra: &[(u32, &str)]) -> Vec<u8> {
    let sheet = Sheet {
        extra: format!("/Annots {annots}"),
        ..Sheet::default()
    };
    let mut made = file(&[sheet.clone(), sheet]);
    for (number, body) in extra {
        made.set(*number, *body);
    }
    made.build(form)
}

#[test]
fn existing_annotations_keep_their_order_and_content() {
    let direct = format!("[20 0 R {NOTE} 21 0 R % trailing ] comment\n]");
    for form in FORMS {
        let link = "<< /Type /Annot /Subtype /Link /Rect [0 0 1 1] >>";
        let before = with_annots(form, &direct, &[(20, link), (21, link)]);
        let done = apply(&before, &[highlight(0, LINE, "one")]).unwrap();
        let added = appended(&before, &done.bytes);
        let page = rewritten(&added, PAGE);
        let kept = &direct[..direct.len() - 1];
        assert!(page.contains(kept), "{form:?}: {page}");
        let ours = done.added[0].number;
        assert!(page.contains(&format!("{kept}\n{ours} 0 R]")), "{page}");
    }
}

#[test]
fn a_shared_array_gains_the_highlight_on_one_page_only() {
    for form in FORMS {
        let array = format!("[{NOTE}]");
        let before = with_annots(form, "30 0 R", &[(30, &array)]);
        let done = apply(&before, &[highlight(0, LINE, "one")]).unwrap();
        assert_eq!(done.replaced.len(), 1, "only the page is rewritten");
        assert_eq!(done.replaced[0].number, PAGE);
        let added = appended(&before, &done.bytes);
        assert!(!added.contains("\n30 0 obj"), "the array is left alone");
        let ours = done.added[0].number;
        let page = rewritten(&added, PAGE);
        assert!(
            page.contains(&format!("/Annots [{NOTE}\n{ours} 0 R]")),
            "{page}"
        );
        // The other page can still take the same name: it never got this one.
        apply(&done.bytes, &[highlight(1, LINE, "one")]).unwrap();
    }
}

/// A text string may carry a language code between two escape characters,
/// which is no part of the name.
#[test]
fn a_name_with_a_language_code_is_the_same_name() {
    for written in [
        // `en`, one letter to each code unit, then `old`.
        "<FEFF001B0065006E001B006F006C0064>",
        // As the specification packs them, with a country.
        "<FEFF001B656E5553001B006F006C0064>",
        "<FEFF006F001B656E001B006C0064>",
    ] {
        let note = NOTE.replace("(old)", written);
        assert_ne!(note, NOTE, "the fixture names its note (old)");
        let before = with_annots(Form::Table, &format!("[{note}]"), &[]);
        let why = apply(&before, &[highlight(0, LINE, "old")]).unwrap_err();
        assert_eq!(
            why.0, "an annotation of this name is already there",
            "{written}"
        );
    }
    // An escape that is never closed is part of the name.
    let note = NOTE.replace("(old)", "<FEFF001B006F006C0064>");
    let before = with_annots(Form::Table, &format!("[{note}]"), &[]);
    apply(&before, &[highlight(0, LINE, "old")]).unwrap();
}

#[test]
fn a_name_already_on_the_page_is_refused() {
    let before = with_annots(Form::Table, &format!("[{NOTE}]"), &[]);
    let why = apply(&before, &[highlight(0, LINE, "old")]).unwrap_err();
    assert_eq!(why.0, "an annotation of this name is already there");
    let once = apply(&before, &[highlight(0, LINE, "new")]).unwrap();
    assert!(apply(&once.bytes, &[highlight(0, LINE, "new")]).is_err());
    let twice = [highlight(0, LINE, "a"), highlight(0, LINE, "a")];
    assert!(apply(&before, &twice).is_err());
}

#[test]
fn several_edits_in_a_row_chain_through_prev() {
    for form in FORMS {
        let mut bytes = file(&mixed()).build(form);
        for round in 0..8 {
            let page = round % 3;
            let over = middle(&open(&bytes).pages()[page]);
            let done = apply(&bytes, &[highlight(page, over, &format!("r{round}"))]).unwrap();
            assert!(appended(&bytes, &done.bytes).contains("/Prev "), "{form:?}");
            bytes = done.bytes;
        }
        assert_eq!(open(&bytes).pages().len(), mixed().len());
    }
}

#[test]
fn a_generation_other_than_zero_is_kept() {
    let mut made = file(&[Sheet::default()]);
    made.objects.get_mut(&PAGE).unwrap().generation = 3;
    made.set(PAGES, "<< /Type /Pages /Kids [4 3 R] /Count 1 >>");
    for form in FORMS {
        let before = made.build(form);
        let done = apply(&before, &[highlight(0, LINE, "one")]).unwrap();
        assert_eq!(done.replaced[0].generation, 3);
        let added = appended(&before, &done.bytes);
        assert!(added.contains("4 3 obj"), "{form:?}");
        assert!(added.contains("/P 4 3 R"));
        assert_eq!(open(&done.bytes).pages()[0].id.generation, 3);
    }
}

#[test]
fn a_missing_final_newline_and_a_blank_tail_are_taken() {
    for form in FORMS {
        let whole = simple(form);
        for tail in [&b""[..], b"\r\n", b"\r", b"\n\n\0\0"] {
            let mut before = whole[..whole.len() - 1].to_vec();
            before.extend_from_slice(tail);
            let done = apply(&before, &[highlight(0, LINE, "one")]).unwrap();
            let added = appended(&before, &done.bytes);
            let ended = matches!(before.last(), Some(b'\n' | b'\r'));
            assert_eq!(added.starts_with('\n'), !ended, "{form:?} {tail:?}");
            let first = added.trim_start_matches('\n');
            assert!(first.starts_with("4 0 obj"), "{form:?} {tail:?}: {first}");
            open(&done.bytes);
        }
    }
}

/// Free numbers aren't taken up again, and a number something refers to
/// without it existing isn't given to a new object.
#[test]
fn new_objects_take_numbers_nothing_uses_or_refers_to() {
    let mut made = file(&[Sheet::default()]);
    made.set(20, "<< /Nothing 40 0 R >>");
    for form in FORMS {
        let before = made.build(form);
        let done = apply(&before, &[highlight(0, LINE, "one")]).unwrap();
        let added = appended(&before, &done.bytes);
        assert_eq!(done.added[0].number, 41, "{form:?}");
        assert!(!added.contains("\n0 1\n"), "the free list is left alone");
    }
}

#[test]
fn the_trailers_other_entries_are_carried_over() {
    let mut made = file(&[Sheet::default()]);
    made.set(9, "<< /Title (Plan) >>");
    made.trailer = "/Root 1 0 R /Info 9 0 R /ID [<01AB> <02CD>] /Custom (x)".into();
    for form in FORMS {
        let before = made.build(form);
        let done = apply(&before, &[highlight(0, LINE, "one")]).unwrap();
        let added = appended(&before, &done.bytes);
        for kept in [
            "/Info 9 0 R",
            "/ID [<01AB> <02CD>]",
            "/Custom (x)",
            "/Root 1 0 R",
        ] {
            assert!(added.contains(kept), "{form:?}: {kept}");
        }
        assert!(!added.contains("/XRefStm"));
    }
}

#[test]
fn text_outside_ascii_is_written_as_utf16() {
    let before = simple(Form::Table);
    let mut asked = highlight(0, LINE, "one");
    asked.author = "Zoë".into();
    asked.note = Some("a (paren) \\ and\nline".into());
    let done = apply(&before, &[asked.clone()]).unwrap();
    let added = appended(&before, &done.bytes);
    assert!(added.contains("/T <FEFF005A006F00EB>"), "{added}");
    assert!(
        added.contains("/Contents <FEFF"),
        "a newline isn't written raw"
    );
    asked.note = Some("a (paren) \\".into());
    let done = apply(&before, &[asked]).unwrap();
    assert!(appended(&before, &done.bytes).contains("/Contents (a \\(paren\\) \\\\)"));
}

/// Quadrilaterals are filled as one path all going the same way round, so
/// that two which overlap, one of them mirrored, don't cancel.
#[test]
fn every_quadrilateral_is_drawn_the_same_way_round() {
    let before = simple(Form::Table);
    let mut asked = highlight(0, LINE, "one");
    let mut mirrored = asked.quads[0];
    std::mem::swap(&mut mirrored.top_left, &mut mirrored.top_right);
    std::mem::swap(&mut mirrored.bottom_left, &mut mirrored.bottom_right);
    asked.quads.push(mirrored);
    let done = apply(&before, &[asked]).unwrap();
    let added = appended(&before, &done.bytes);
    assert!(
        added.contains("20 728 m 220 728 l 220 746 l 20 746 l h"),
        "{added}"
    );
    assert!(
        added.contains("220 746 m 20 746 l 20 728 l 220 728 l h"),
        "{added}"
    );
}

/// A stream that ends at a sync flush without being closed, as some writers
/// leave object and cross-reference streams.
#[test]
fn a_flate_stream_ending_at_a_flush_is_read() {
    let before = fixtures::flushed();
    let done = apply(&before, &[highlight(0, LINE, "one")]).unwrap();
    open(&done.bytes);
}

/// Stripping language codes is one pass: a name of nothing but escapes, which
/// took seconds, takes none.
#[test]
fn a_name_full_of_escapes_is_read_in_linear_time() {
    let name = format!("<FEFF{}>", "001B".repeat(160_000));
    let note = NOTE.replace("(old)", &name);
    let before = with_annots(Form::Table, &format!("[{note}]"), &[]);
    let started = std::time::Instant::now();
    apply(&before, &[highlight(0, LINE, "old")]).unwrap();
    let took = started.elapsed();
    assert!(took.as_millis() < 1500, "{took:?}");
}
