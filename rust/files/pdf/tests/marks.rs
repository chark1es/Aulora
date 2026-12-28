//! Ink, comments, flattening, listing and undo.

mod common;
mod fixtures;
#[path = "fixtures/marks.rs"]
mod marks;

use aulora_pdf::{Flatten, Limits, Mark, Point, Session};
use common::*;
use fixtures::document::{Sheet, file, mixed, simple};
use fixtures::{FORMS, Form};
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
        let asked = [
            Mark::Ink(ink(0, "line")),
            Mark::Comment(comment(0, "note")),
            Mark::Highlight(highlight(0, [100.0, 100.0, 200.0, 120.0], "mark")),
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
