//! Ink, comments, flattening, listing and undo.

mod common;
mod fixtures;
#[path = "fixtures/marks.rs"]
mod marks;

use aulora_pdf::{Flatten, Gone, Highlight, Limits, Mark, Point, Session};
use common::*;
use fixtures::document::{Sheet, file, mixed, simple};
use fixtures::{FORMS, File, Form};
use marks::{comment, ink};

fn at(x: f64, y: f64) -> Point {
    Point { x, y }
}

fn annotate(bytes: &[u8], asked: &[Mark]) -> Result<Vec<u8>, &'static str> {
    let document = open(bytes);
    let done = document.annotate(&seen(&document), asked);
    done.map(|d| d.bytes).map_err(|why| why.0)
}

#[test]
fn ink_and_comments_are_appended_and_listed() {
    for form in FORMS {
        let before = file(&mixed()).build(form);
        let marks = [
            Mark::Ink(ink(0, "line")),
            Mark::Comment(comment(0, "note")),
            Mark::Comment(comment(1, "note")),
            Mark::Highlight(highlight(1, [100.0, 100.0, 200.0, 120.0], "mark")),
        ];
        let after = annotate(&before, &marks).unwrap();
        let added = appended(&before, &after);
        assert!(added.contains("/InkList [[100 100 120 130 140 100]\n[150 150]]"));
        // Turned back by the page's quarter turn.
        assert!(added.contains("/Matrix [0 1 -1 0 0 0]"));
        let document = open(&after);
        let first = document.annotations(0).unwrap();
        let kinds: Vec<&str> = first.iter().map(|a| a.kind.as_str()).collect();
        assert_eq!(kinds, ["Ink", "Text"], "{form:?}");
        assert_eq!(first[1].text.as_deref(), Some("Is this “right”?"));
        assert_eq!(first[1].author.as_deref(), Some("Mira"));
        assert_eq!(first[0].name.as_deref(), Some("line"));
        let line = first[0].rect.unwrap();
        assert_eq!((line.left, line.bottom, line.right), (98.5, 98.5, 151.5));
        assert_eq!(document.annotations(1).unwrap().len(), 2);
        assert!(document.annotations(99).is_err());
    }
}

fn gone(page: usize, name: &str, text: Option<&str>) -> Gone {
    Gone {
        page,
        name: name.into(),
        text: text.map(Into::into),
    }
}

/// Takes marks off, and adds others.
fn change(bytes: &[u8], added: &[Mark], gone: &[Gone]) -> Result<Vec<u8>, &'static str> {
    let document = open(bytes);
    let done = document.change(&seen(&document), added, gone);
    done.map(|d| d.bytes).map_err(|why| why.0)
}

fn kinds(bytes: &[u8], page: usize) -> Vec<String> {
    let all = open(bytes).annotations(page).unwrap();
    all.into_iter().map(|own| own.kind).collect()
}

const ASKS: Option<&str> = Some("Is this “right”?");

#[test]
fn a_mark_in_the_file_is_taken_off_and_the_rest_stays() {
    let link = "<< /Type /Annot /Subtype /Link /Rect [1 1 9 9] /NM (link) >>";
    for form in FORMS {
        let sheets = [
            Sheet {
                extra: format!("/Annots [{link} % the first one\n]"),
                ..Sheet::default()
            },
            Sheet::default(),
        ];
        let before = file(&sheets).build(form);
        let marks = [
            Mark::Ink(ink(0, "line")),
            Mark::Comment(comment(0, "note")),
            Mark::Comment(comment(1, "note")),
        ];
        let marked = annotate(&before, &marks).unwrap();
        let after = change(&marked, &[], &[gone(0, "note", ASKS)]).unwrap();
        assert!(after.starts_with(&marked), "{form:?}");
        assert_eq!(kinds(&after, 0), ["Link", "Ink"], "{form:?}");
        // One of the same name on another page is another one.
        assert_eq!(kinds(&after, 1), ["Text"], "{form:?}");
        // In one step with something new, and then nothing of theirs is left.
        let new = [Mark::Comment(comment(0, "new"))];
        let after = change(&after, &new, &[gone(0, "line", None)]).unwrap();
        assert_eq!(kinds(&after, 0), ["Link", "Text"], "{form:?}");
        let after = change(&after, &[], &[gone(0, "new", ASKS)]).unwrap();
        assert_eq!(kinds(&after, 0), ["Link"], "{form:?}");

        let refused = |gone: Gone| change(&after, &[], &[gone]).unwrap_err();
        assert_eq!(
            refused(gone(0, "line", None)),
            "the mark isn't there any more"
        );
        assert_eq!(
            refused(gone(1, "note", Some("Yes."))),
            "somebody changed the mark"
        );
        assert_eq!(
            refused(gone(0, "link", None)),
            "this can't be taken off the page"
        );
        assert!(change(&after, &[], &[gone(9, "note", ASKS)]).is_err());
    }
}

#[test]
fn a_comment_goes_with_its_window_and_stays_if_it_was_answered() {
    let sheet = Sheet {
        extra: "/Annots 40 0 R".into(),
        ..Sheet::default()
    };
    let mut file = file(&[sheet]);
    let note = "/Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (Why?)";
    file.set(40, "[41 0 R 42 0 R 43 0 R 44 0 R 45 0 R 46 0 R 47 0 R]");
    file.set(41, format!("<< {note} /NM (own) /Popup 42 0 R >>"));
    let window = "/Type /Annot /Subtype /Popup /Rect [40 40 90 90]";
    file.set(42, format!("<< {window} /Parent 41 0 R >>"));
    file.set(43, format!("<< {note} /NM (asked) >>"));
    file.set(44, format!("<< {note} /NM (answer) /IRT 43 0 R >>"));
    file.set(45, format!("<< {note} /NM (locked) /F 128 >>"));
    file.set(46, format!("<< {note} /NM (twice) >>"));
    file.set(47, format!("<< {note} /NM (twice) >>"));
    let before = file.build(Form::Table);
    let after = change(&before, &[], &[gone(0, "own", Some("Why?"))]).unwrap();
    assert_eq!(kinds(&after, 0), ["Text"; 5]);
    let refused = |name: &str| {
        let gone = gone(0, name, Some("Why?"));
        change(&before, &[], &[gone]).unwrap_err()
    };
    assert_eq!(refused("asked"), "somebody has answered this comment");
    assert_eq!(refused("locked"), "this can't be taken off the page");
    assert_eq!(refused("twice"), "the mark isn't there any more");
    // The answer goes first, and then the question can.
    let after = change(&after, &[], &[gone(0, "answer", Some("Why?"))]).unwrap();
    let after = change(&after, &[], &[gone(0, "asked", Some("Why?"))]).unwrap();
    assert_eq!(kinds(&after, 0), ["Text"; 3]);
}

#[test]
fn a_mark_that_cannot_be_drawn_is_refused() {
    let before = simple(Form::Table);
    let bent = |change: fn(&mut aulora_pdf::Ink)| {
        let mut made = ink(0, "a");
        change(&mut made);
        annotate(&before, &[Mark::Ink(made)]).unwrap_err()
    };
    let empty = "the drawing has a stroke with no points";
    assert_eq!(bent(|i| i.strokes.clear()), empty);
    assert_eq!(bent(|i| i.strokes.push(Vec::new())), empty);
    assert_eq!(bent(|i| i.strokes[0][0].x = f64::NAN), empty);
    assert_eq!(
        bent(|i| i.strokes[0][0].x = 700.0),
        "the drawing is outside the page"
    );
    assert_eq!(bent(|i| i.width = 0.0), "the line's width isn't valid");
    assert_eq!(
        bent(|i| i.opacity = 0.0),
        "the colour or opacity isn't valid"
    );
    assert_eq!(
        bent(|i| i.name = "a b".into()),
        "the annotation's name isn't valid"
    );
    let bent = |change: fn(&mut aulora_pdf::Comment)| {
        let mut made = comment(0, "a");
        change(&mut made);
        annotate(&before, &[Mark::Comment(made)]).unwrap_err()
    };
    assert_eq!(bent(|c| c.text = " \n".into()), "the comment is empty");
    assert_eq!(
        bent(|c| c.at = at(-5.0, 0.0)),
        "the comment is outside the page"
    );
    assert_eq!(
        bent(|c| c.color[1] = 1.5),
        "the colour or opacity isn't valid"
    );
    let twice = [Mark::Ink(ink(0, "a")), Mark::Comment(comment(0, "a"))];
    let taken = "an annotation of this name is already there";
    assert_eq!(annotate(&before, &twice).unwrap_err(), taken);
    let limits = Limits {
        points: 5,
        ..Limits::default()
    };
    let document = aulora_pdf::Document::open(&before, limits).unwrap();
    // Four points, and one for each stroke.
    let found = document.annotate(&seen(&document), &[Mark::Ink(ink(0, "a"))]);
    assert_eq!(found.unwrap_err().0, "the file is too complex to edit");
}

#[test]
fn flattening_draws_what_shows_and_leaves_the_rest() {
    let link = "<< /Type /Annot /Subtype /Link /Rect [1 1 9 9] >>";
    let bare = "<< /Type /Annot /Subtype /Square /Rect [1 1 9 9] >>";
    for form in FORMS {
        let sheets = [
            Sheet {
                extra: format!("/Annots [{link} {bare}]"),
                ..Sheet::default()
            },
            Sheet::default(),
        ];
        let before = file(&sheets).build(form);
        let bare = Highlight {
            note: None,
            ..highlight(0, [100.0, 100.0, 200.0, 120.0], "mark")
        };
        let asked = [
            Mark::Ink(ink(0, "line")),
            Mark::Comment(comment(0, "note")),
            Mark::Highlight(bare),
        ];
        let marked = annotate(&before, &asked).unwrap();
        let document = open(&marked);
        let flat = document.flatten(Flatten::default()).unwrap();
        assert_eq!((flat.drawn, flat.kept), (2, 3), "{form:?}");
        assert!(flat.bytes.starts_with(&marked));
        let after = open(&flat.bytes);
        let kinds: Vec<String> = after
            .annotations(0)
            .unwrap()
            .into_iter()
            .map(|a| a.kind)
            .collect();
        assert_eq!(kinds, ["Link", "Square", "Text"]);
        assert_eq!(after.text(0).unwrap(), document.text(0).unwrap());
        let all = document.flatten(Flatten { comments: true }).unwrap();
        assert_eq!((all.drawn, all.kept), (3, 2));
        // The page without any isn't touched.
        let updated = appended(&marked, &flat.bytes);
        assert!(!updated.contains("\n6 0 obj"), "{updated}");
        // Nothing to draw gives the file back.
        let again = after.flatten(Flatten::default()).unwrap();
        assert!(again.drawn == 0 && again.bytes == flat.bytes);
    }
}

#[test]
fn a_mark_with_words_or_an_answer_is_not_drawn_away() {
    let look = "/Type /Annot /Rect [10 10 90 30] /AP << /N 50 0 R >>";
    let sheet = Sheet {
        extra: "/Annots [41 0 R 42 0 R 43 0 R 44 0 R 45 0 R 46 0 R]".into(),
        ..Sheet::default()
    };
    let mut made = file(&[sheet]);
    made.stream(50, "/Type /XObject /Subtype /Form /BBox [0 0 80 20]", b"");
    made.set(
        41,
        format!("<< {look} /Subtype /Highlight /Contents (Too much?) /Popup 42 0 R >>"),
    );
    let window = "/Type /Annot /Subtype /Popup /Rect [40 40 90 90]";
    made.set(42, format!("<< {window} /Parent 41 0 R >>"));
    // Somebody has answered the first of these. The next says nothing, and the last shows its
    // words.
    made.set(43, format!("<< {look} /Subtype /Square >>"));
    made.set(44, format!("<< {look} /Subtype /Square /Contents ( ) >>"));
    made.set(
        45,
        format!("<< {look} /Subtype /FreeText /Contents (Seen) >>"),
    );
    made.set(
        46,
        format!("<< {look} /Subtype /Text /Contents (No.) /IRT 43 0 R >>"),
    );
    for form in FORMS {
        let before = made.build(form);
        let flat = open(&before).flatten(Flatten::default()).unwrap();
        assert_eq!((flat.drawn, flat.kept), (2, 4), "{form:?}");
        let after = open(&flat.bytes);
        let left = after.annotations(0).unwrap();
        let kinds: Vec<&str> = left.iter().map(|own| own.kind.as_str()).collect();
        assert_eq!(kinds, ["Highlight", "Popup", "Square", "Text"]);
        assert_eq!(left[0].text.as_deref(), Some("Too much?"));
        let all = open(&before).flatten(Flatten { comments: true }).unwrap();
        assert_eq!((all.drawn, all.kept), (5, 0), "{form:?}");
    }
}

/// The objects and sizes of the pages are the same each time.
#[test]
fn a_page_shows_the_same_until_something_but_a_mark_changes_it() {
    for form in FORMS {
        let made = || file(&[Sheet::default(), Sheet::default()]);
        let before = made().build(form);
        let same = |after: &[u8], page: usize| {
            let (after, before) = (open(after), open(&before));
            after.shows_same(&before, &[page]).unwrap()
        };
        let marks = [Mark::Ink(ink(0, "line")), Mark::Comment(comment(0, "note"))];
        let marked = annotate(&before, &marks).unwrap();
        assert!(same(&marked, 0) && same(&marked, 1), "{form:?}");
        assert!(!same(&marked, 2), "there is no such page");
        let mut other = made();
        other.stream(5, "", b"BT /F 14 Tf 20 732 Td (Another page 1) Tj ET");
        let other = other.build(form);
        assert!(!same(&other, 0) && same(&other, 1), "{form:?}");
        // The same content in another font.
        let mut other = made();
        other.set(3, "<< /Type /Font /Subtype /Type1 /BaseFont /Symbol >>");
        assert!(!same(&other.build(form), 0), "{form:?}");
    }
}

/// Two pages of a form. The first has an amount, whose value is that of the field above it, a box
/// to tick that leads back to its page, and a link. The second has a name.
fn filled() -> File {
    let sheet = |annotations: &str| Sheet {
        extra: format!("/Annots [{annotations}]"),
        ..Sheet::default()
    };
    let mut made = file(&[sheet("41 0 R 42 0 R 43 0 R"), sheet("44 0 R")]);
    made.add(
        1,
        "/AcroForm << /Fields [40 0 R 42 0 R 44 0 R] /DA (/Helv 12 Tf 0 g) \
         /DR << /Font << /Helv 3 0 R >> >> >>",
    );
    made.set(40, "<< /FT /Tx /T (amount) /V (10) /Kids [41 0 R] >>");
    let widget = "/Type /Annot /Subtype /Widget /F 4";
    made.set(
        41,
        format!("<< {widget} /Parent 40 0 R /P 4 0 R /Rect [50 50 130 70] /AP << /N 50 0 R >> >>"),
    );
    made.set(
        42,
        format!(
            "<< {widget} /FT /Btn /T (paid) /V /Off /AS /Off /P 4 0 R /Rect [50 90 60 100] \
             /A << /S /GoTo /D [4 0 R /Fit] >> /AP << /N << /On 50 0 R /Off 51 0 R >> >> >>"
        ),
    );
    made.set(
        43,
        "<< /Type /Annot /Subtype /Link /Rect [1 1 9 9] /Border [0 0 0] >>",
    );
    made.set(
        44,
        format!("<< {widget} /FT /Tx /T (name) /V (Mira) /P 6 0 R /Rect [50 50 130 70] >>"),
    );
    let look = "/Type /XObject /Subtype /Form /BBox [0 0 80 20]";
    made.stream(50, look, b"1 0 0 rg 0 0 40 20 re f");
    made.stream(51, look, b"");
    made
}

fn swap(made: &mut File, number: u32, from: &str, to: &str) {
    let body = made.body(number).to_owned();
    assert!(body.contains(from), "no {from} in {body}");
    made.set(number, body.replace(from, to));
}

/// What is filled in is an annotation too, and a mark can be about it.
#[test]
fn a_page_shows_something_else_when_a_field_on_it_does() {
    type Change = fn(&mut File);
    let first: [(&str, Change); 9] = [
        ("a value", |f| swap(f, 40, "(10)", "(99)")),
        ("a look", |f| {
            let entries = "/Type /XObject /Subtype /Form /BBox [0 0 80 20]";
            f.stream(50, entries, b"0 0 1 rg 0 0 40 20 re f");
        }),
        ("a tick", |f| swap(f, 42, "/AS /Off", "/AS /On")),
        ("a place", |f| swap(f, 41, "[50 50", "[40 50")),
        ("a hidden field", |f| swap(f, 41, "/F 4", "/F 2")),
        ("one field less", |f| swap(f, 4, "42 0 R", "")),
        ("one in place of another", |f| {
            swap(f, 4, "42 0 R", "44 0 R")
        }),
        ("the letters of all", |f| {
            swap(f, 1, "/Helv 12 Tf", "/Helv 6 Tf")
        }),
        ("no form around them", |f| swap(f, 1, "/AcroForm", "/Other")),
    ];
    for form in FORMS {
        let before = filled().build(form);
        let same = |after: &[u8], page: usize| {
            let (after, before) = (open(after), open(&before));
            after.shows_same(&before, &[page]).unwrap()
        };
        for (what, change) in first {
            let mut made = filled();
            change(&mut made);
            assert!(!same(&made.build(form), 0), "{form:?}: {what}");
        }
        // What is filled in on another page is no reason to stop.
        let mut made = filled();
        swap(&mut made, 44, "(Mira)", "(Jo)");
        let made = made.build(form);
        assert!(same(&made, 0) && !same(&made, 1), "{form:?}");
        // What a field does isn't seen, and a link is no field.
        let mut made = filled();
        swap(&mut made, 42, "/Fit", "/FitB");
        swap(&mut made, 43, "[1 1 9 9]", "[2 2 8 8]");
        assert!(same(&made.build(form), 0), "{form:?}");
    }
}

/// Two people can write on the same form, as long as nobody fills it in meanwhile.
#[test]
fn marks_of_others_on_a_form_change_nothing_of_what_it_shows() {
    for form in FORMS {
        let before = filled().build(form);
        let marks = [
            Mark::Ink(ink(0, "line")),
            Mark::Comment(comment(0, "note")),
            Mark::Highlight(highlight(0, [50.0, 50.0, 130.0, 70.0], "mark")),
        ];
        let marked = annotate(&before, &marks).unwrap();
        let (now, was) = (open(&marked), open(&before));
        assert!(now.shows_same(&was, &[0, 1]).unwrap(), "{form:?}");
        assert!(was.shows_same(&now, &[0, 1]).unwrap(), "{form:?}");
        let without = change(&marked, &[], &[gone(0, "note", ASKS)]).unwrap();
        assert!(open(&without).shows_same(&now, &[0]).unwrap(), "{form:?}");
    }
}

#[test]
fn a_page_that_flattening_would_disturb_is_refused() {
    let drawn = |content: &[u8]| {
        let mut made = file(&[Sheet::default()]);
        made.stream(5, "", content);
        let before = made.build(Form::Table);
        let marked = annotate(&before, &[Mark::Ink(ink(0, "line"))]).unwrap();
        let flat = open(&marked).flatten(Flatten::default());
        flat.map(|f| appended(&marked, &f.bytes))
            .map_err(|why| why.0)
    };
    // It restores more than it saved, or can't be read.
    let uneven = Err("a page's content can't safely be added to");
    assert_eq!(drawn(b"1 0 0 1 5 5 cm Q"), uneven);
    assert_eq!(drawn(b"q (x"), uneven);
    // One left saved is closed.
    assert!(
        drawn(b"q q 1 0 0 1 5 5 cm")
            .unwrap()
            .contains("Q\nQ\nQ\nq ")
    );
}

#[test]
fn resources_are_added_to_wherever_they_are() {
    let own = "/Resources << /Font << /F 3 0 R >> >>";
    for (page, resources, more) in [
        ("/Resources 50 0 R", "", "<< /Font << /F 3 0 R >> >>"),
        ("", "/Resources << /Font << /F 3 0 R >> >>", ""),
        (
            "",
            "/Resources 50 0 R",
            "<< /Font << /F 3 0 R >> /XObject 51 0 R >>",
        ),
    ] {
        for form in FORMS {
            let mut made = file(&[Sheet::default()]);
            let body = made.body(4).replace(own, page);
            made.set(4, body);
            made.add(2, resources);
            if !more.is_empty() {
                made.set(50, more);
            }
            made.set(51, "<< /Aulora0 52 0 R >>");
            made.stream(52, "/Type /XObject /Subtype /Form /BBox [0 0 1 1]", b"");
            let before = made.build(form);
            let marked = annotate(&before, &[Mark::Ink(ink(0, "line"))]).unwrap();
            let flat = open(&marked).flatten(Flatten::default()).unwrap();
            let text = open(&flat.bytes).text(0).unwrap();
            assert_eq!(
                text.text, "Ridgeline page 1 of the plan",
                "{page} {resources}"
            );
            assert!(text.complete);
            let updated = appended(&marked, &flat.bytes);
            // A name that is taken isn't used again.
            let name = if more.contains("51 0 R") {
                "/Aulora1 Do"
            } else {
                "/Aulora0 Do"
            };
            assert!(updated.contains(name), "{updated}");
        }
    }
}

#[test]
fn marks_are_undone_a_group_at_a_time_and_saved_once() {
    let before = simple(Form::Stream);
    let mut session = Session::new(open(&before));
    session.add(1, Mark::Ink(ink(0, "a"))).unwrap();
    session.add(1, Mark::Ink(ink(0, "b"))).unwrap();
    session.add(2, Mark::Comment(comment(0, "c"))).unwrap();
    assert!(session.add(3, Mark::Ink(ink(0, "a"))).is_err());
    assert!(session.add(3, Mark::Ink(ink(9, "z"))).is_err());
    session.remove(3, 0, "a").unwrap();
    assert!(session.remove(3, 0, "a").is_err());
    let names = |s: &Session| {
        s.marks()
            .iter()
            .map(|m| m.name().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&session), ["b", "c"]);
    assert!(session.undo());
    assert_eq!(names(&session), ["a", "b", "c"]);
    let saved = session.save().unwrap();
    assert_eq!(open(&saved.bytes).annotations(0).unwrap().len(), 3);
    let flat = session
        .export(Flatten::default(), Limits::default())
        .unwrap();
    assert_eq!((flat.drawn, flat.kept), (2, 1));
    assert!(session.undo() && session.undo() && !session.undo());
    assert_eq!(session.save().unwrap().bytes, before);
    assert!(session.redo() && session.redo() && session.redo() && !session.redo());
    assert_eq!(names(&session), ["b", "c"]);
    session.undo();
    session.add(9, Mark::Ink(ink(0, "d"))).unwrap();
    assert!(!session.can_redo() && session.can_undo());
}

#[test]
fn marks_cross_a_process_boundary() {
    let marks = vec![
        Mark::Ink(ink(0, "a")),
        Mark::Comment(comment(0, "b")),
        Mark::Highlight(highlight(0, [1.0, 1.0, 9.0, 9.0], "c")),
    ];
    let sent = serde_json::to_string(&marks).unwrap();
    assert!(sent.contains("\"kind\":\"ink\""));
    assert_eq!(serde_json::from_str::<Vec<Mark>>(&sent).unwrap(), marks);
    let bytes = simple(Form::Table);
    let document = open(&bytes);
    let model = (seen(&document), document.text(0).unwrap());
    let sent = serde_json::to_value(&model).unwrap();
    assert_eq!(sent[0]["pages"][0]["media"]["right"], 612.0);
    assert_eq!(sent[1]["text"], "Ridgeline page 1 of the plan");
}

#[test]
fn a_new_file_has_one_page_and_takes_a_mark() {
    let made = aulora_pdf::blank();
    assert_eq!(made, aulora_pdf::blank());
    assert_eq!(open(&made).pages().len(), 1);
    let after = annotate(&made, &[Mark::Ink(ink(0, "line"))]).unwrap();
    assert!(after.starts_with(&made));
    assert_eq!(open(&after).annotations(0).unwrap().len(), 1);
}
