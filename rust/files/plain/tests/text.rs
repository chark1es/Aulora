//! Text keeps every byte that isn't edited, and undoing gives them back.

use aulora_plain::{Kind, LineEnding, TextEdit, TextFile, TextLimits};
use rand::{Rng, SeedableRng, rngs::StdRng};

fn open(bytes: &[u8]) -> TextFile {
    TextFile::open(bytes, TextLimits::default()).unwrap()
}

/// Replace the first `from` in the text.
fn edit(file: &TextFile, from: &str, to: &str) -> TextEdit {
    let start = file.text().find(from).expect(from);
    TextEdit {
        start,
        end: start + from.len(),
        seen: from.into(),
        text: to.into(),
    }
}

fn why(found: Result<(), aulora_plain::Refusal>) -> &'static str {
    found.unwrap_err().0
}

#[test]
fn an_opened_file_is_saved_as_it_was() {
    let files: [&[u8]; 7] = [
        b"",
        b"one",
        b"one\n",
        b"\xef\xbb\xbfone\r\ntwo",
        b"a\rb\r\nc\n\n",
        b"  blanks  \t\n",
        "\u{feff}\u{feff}é🎉".as_bytes(),
    ];
    for bytes in files {
        assert_eq!(open(bytes).to_bytes(), bytes);
    }
}

#[test]
fn a_new_line_takes_the_form_of_those_around_it() {
    for (before, after) in [
        ("a\r\nb\r\n", "a\r\nb1\r\n2\r\n3\r\n"),
        ("a\nb\n", "a\nb1\n2\n3\n"),
        ("a\rb\r", "a\rb1\r2\r3\r"),
        // The last line isn't ended: it follows the one before.
        ("a\r\nb", "a\r\nb1\r\n2\r\n3"),
        ("b", "b1\n2\n3"),
        // Mixed: the line's own.
        ("a\nb\r\nc\n", "a\nb1\r\n2\r\n3\r\nc\n"),
    ] {
        let mut file = open(before.as_bytes());
        let one = edit(&file, "b", "b1\r\n2\n3");
        file.apply(1, &[one]).unwrap();
        assert_eq!(file.text(), after, "{before:?}");
    }
}

#[test]
fn the_byte_order_mark_and_endings_are_told_and_kept() {
    let mut file = open(b"\xef\xbb\xbfa\r\nb\nc\r\n");
    let model = file.model();
    assert!(model.byte_order_mark && model.mixed_endings);
    assert_eq!(model.ending, Some(LineEnding::CrLf));
    assert_eq!(model.text, "a\r\nb\nc\r\n");
    let one = edit(&file, "a", "A");
    file.apply(1, &[one]).unwrap();
    assert_eq!(file.to_bytes(), b"\xef\xbb\xbfA\r\nb\nc\r\n");
    let lines: Vec<_> = file.lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!((lines[1].start, lines[1].end), (3, 4));
    assert_eq!(lines[3].ending, None);
}

#[test]
fn edits_are_undone_a_group_at_a_time() {
    let mut file = open(b"one two three");
    for (group, from, to) in [(1, "one", "1"), (1, "two", "2"), (2, "three", "3")] {
        let one = edit(&file, from, to);
        file.apply(group, &[one]).unwrap();
    }
    assert_eq!(file.text(), "1 2 3");
    assert!(file.undo());
    assert_eq!(file.text(), "1 2 three");
    assert!(file.undo());
    assert_eq!(file.text(), "one two three");
    assert!(!file.undo());
    assert!(file.redo() && file.redo() && !file.redo());
    assert_eq!(file.text(), "1 2 3");
    assert!(file.undo());
    let one = edit(&file, "three", "III");
    file.apply(3, &[one]).unwrap();
    // What had been undone is gone once something else is done.
    assert!(!file.redo());
    assert_eq!(file.text(), "1 2 III");
}

#[test]
fn an_edit_that_no_longer_fits_is_refused_and_changes_nothing() {
    let mut file = open("aé\r\nb".as_bytes());
    let at = |start, end, seen: &str, text: &str| TextEdit {
        start,
        end,
        seen: seen.into(),
        text: text.into(),
    };
    let moved = "the range isn't in the text";
    for (edits, reason) in [
        (
            vec![at(0, 1, "x", "y")],
            "the text changed since it was read",
        ),
        (vec![at(2, 3, "", "y")], moved),
        (vec![at(4, 5, "\n", "")], moved),
        (vec![at(4, 4, "", "y")], moved),
        (vec![at(5, 9, "b", "")], moved),
        (vec![at(1, 0, "", "")], moved),
        (vec![at(usize::MAX, usize::MAX, "", "")], moved),
        (
            vec![at(0, 1, "a", "\0")],
            "the new text holds a character text can't store",
        ),
        (
            vec![at(0, 3, "aé", "x"), at(1, 3, "é", "y")],
            "two edits overlap",
        ),
        (
            vec![at(0, 0, "", "x"), at(0, 0, "", "y")],
            "two edits overlap",
        ),
    ] {
        assert_eq!(why(file.apply(1, &edits)), reason, "{edits:?}");
    }
    assert_eq!(file.text(), "aé\r\nb");
    assert!(!file.model().can_undo);
}

#[test]
fn what_is_not_text_or_is_too_large_is_refused() {
    let limits = TextLimits {
        bytes: 8,
        ..TextLimits::default()
    };
    let refused = |bytes: &[u8]| TextFile::open(bytes, limits).err().unwrap().0;
    assert_eq!(refused(b"\xff\xfea\0"), "the file isn't UTF-8 text");
    assert_eq!(refused(b"caf\xe9"), "the file isn't UTF-8 text");
    assert_eq!(refused(b"a\0b"), "the file holds binary data, not text");
    assert_eq!(refused(b"123456789"), "the text is too large to edit");
    let mut file = TextFile::open(b"12345678", limits).unwrap();
    let grown = edit(&file, "1", "11");
    assert_eq!(
        why(file.apply(1, &[grown])),
        "the text is too large to edit"
    );
}

#[test]
fn old_undo_steps_go_when_they_take_too_much_room() {
    let limits = TextLimits {
        undo: 8,
        ..TextLimits::default()
    };
    let mut file = TextFile::open(b"abcdef", limits).unwrap();
    for (group, (from, to)) in [("a", "AAA"), ("b", "BBB"), ("c", "CCC")]
        .into_iter()
        .enumerate()
    {
        let one = edit(&file, from, to);
        file.apply(group as u64, &[one]).unwrap();
    }
    assert!(file.undo() && file.undo() && !file.undo());
    assert_eq!(file.text(), "AAAbcdef");
}

#[test]
fn a_search_finds_each_place() {
    let file = open("Straße STRASSE straße İi".as_bytes());
    let at = |wanted: &str, ignore: bool| -> Vec<&str> {
        let found = file.find(wanted, ignore).into_iter();
        found.map(|f| &file.text()[f.start..f.end]).collect()
    };
    assert_eq!(at("straße", false), ["straße"]);
    assert_eq!(at("straße", true), ["Straße", "straße"]);
    assert_eq!(at("", true).len(), 0);
    // A capital dotted I is two characters in lower case.
    assert_eq!(at("i\u{307}i", true), ["İi"]);
}

#[test]
fn a_name_says_how_to_show_a_file() {
    for (name, kind) in [
        ("notes.md", Kind::Markdown),
        ("a.b.CSV", Kind::Csv),
        ("main.rs", Kind::Code),
        ("LICENSE", Kind::Text),
        ("log.txt", Kind::Text),
    ] {
        assert_eq!(Kind::of(name), kind, "{name}");
    }
}

/// Random edits in random groups against a plain model, then all undone and
/// all made again.
#[test]
fn random_edits_come_back() {
    let mut random = StdRng::seed_from_u64(7);
    let pieces = ["a", "é", "\n", "\r\n", "\r", "🎉", " ", "word"];
    for _ in 0..300 {
        let text: String = (0..random.random_range(0..20))
            .map(|_| pieces[random.random_range(0..pieces.len())])
            .collect();
        let mut file = open(text.as_bytes());
        for step in 0..8u64 {
            let now = file.text().to_owned();
            let cuts: Vec<usize> = (0..=now.len())
                .filter(|&n| now.is_char_boundary(n))
                .collect();
            let mut ends = [0; 2].map(|_| cuts[random.random_range(0..cuts.len())]);
            ends.sort_unstable();
            let new = pieces[random.random_range(0..pieces.len())];
            let one = TextEdit {
                start: ends[0],
                end: ends[1],
                seen: now[ends[0]..ends[1]].into(),
                text: new.into(),
            };
            if file.apply(step / 2, &[one]).is_ok() {
                assert!(file.text().starts_with(&now[..ends[0]]));
                assert!(file.text().ends_with(&now[ends[1]..]));
            }
        }
        let last = file.text().to_owned();
        while file.undo() {}
        assert_eq!(file.to_bytes(), text.as_bytes());
        while file.redo() {}
        assert_eq!(file.text(), last);
    }
}

#[test]
fn an_edit_crosses_a_process_boundary() {
    let one = TextEdit {
        start: 0,
        end: 1,
        seen: "a".into(),
        text: "b".into(),
    };
    let sent = serde_json::to_string(&one).unwrap();
    assert_eq!(serde_json::from_str::<TextEdit>(&sent).unwrap(), one);
    let model = serde_json::to_value(open(b"a\r\n").model()).unwrap();
    assert_eq!(model["ending"], "cr_lf");
}
