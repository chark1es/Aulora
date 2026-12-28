use super::*;
use core::prelude::v1::test;
use gpui::VisualTestContext;

fn draft(text: &str) -> (VisualTestContext, Entity<TextInput>) {
    let (mut view, shell) = crate::tests::shell();
    let input = view.update(|w, cx| {
        let input = shell.read(cx).input.clone();
        input.update(cx, |field, cx| {
            field.replace_text_in_range(None, text, w, cx)
        });
        input
    });
    view.run_until_parked();
    (view, input)
}

/// Presses keys written as on Linux and Windows.
fn keys(view: &mut VisualTestContext, keys: &str) {
    let mac = |key: &str| {
        let word = key.contains("left") || key.contains("right") || key.contains("delete");
        match key {
            "ctrl-y" => "shift-cmd-z".to_owned(),
            "ctrl-backspace" => "alt-backspace".to_owned(),
            key if word => key.replace("ctrl", "alt"),
            key => key.replace("ctrl", "cmd"),
        }
    };
    for key in keys.split(' ') {
        let key = if cfg!(target_os = "macos") {
            mac(key)
        } else {
            key.to_owned()
        };
        view.simulate_keystrokes(&key);
    }
    view.run_until_parked();
}
fn state(view: &VisualTestContext, input: &Entity<TextInput>) -> (String, Range<usize>) {
    input.read_with(view, |field, _| {
        (field.content.to_string(), field.selected_range.clone())
    })
}

#[test]
fn a_draft_that_was_typed_over_comes_back() {
    let (mut view, input) = draft("The whole draft");
    keys(&mut view, "ctrl-a x y");
    assert_eq!(state(&view, &input).0, "xy");
    keys(&mut view, "ctrl-z");
    assert_eq!(state(&view, &input), ("The whole draft".into(), 15..15));
    keys(&mut view, "ctrl-y");
    assert_eq!(state(&view, &input), ("xy".into(), 2..2));
    if !cfg!(target_os = "macos") {
        keys(&mut view, "ctrl-z ctrl-shift-z");
        assert_eq!(state(&view, &input).0, "xy");
    }
    // Text that came from elsewhere is not this field's to undo.
    view.update(|_, cx| input.update(cx, |f, cx| f.restore("Sent".into(), cx)));
    keys(&mut view, "ctrl-z");
    assert_eq!(state(&view, &input).0, "Sent");
}

#[test]
fn words_move_select_and_delete() {
    let (mut view, input) = draft("one two three");
    let steps = if cfg!(windows) {
        [("ctrl-right", 4..4), ("shift-ctrl-right", 4..8)]
    } else {
        [("ctrl-right", 3..3), ("shift-ctrl-right", 3..7)]
    };
    keys(&mut view, "home");
    for (key, range) in steps.into_iter().chain([
        ("ctrl-left", 4..4),
        ("ctrl-left", 0..0),
        ("ctrl-left", 0..0),
        ("end", 13..13),
        ("shift-ctrl-left", 8..13),
        ("shift-home", 0..13),
        ("home", 0..0),
        ("shift-end", 0..13),
        ("end", 13..13),
    ]) {
        keys(&mut view, key);
        assert_eq!(state(&view, &input).1, range, "{key}");
    }
    keys(&mut view, "ctrl-backspace");
    assert_eq!(state(&view, &input).0, "one two ");
    keys(&mut view, "home ctrl-delete");
    let rest = if cfg!(windows) { "two " } else { " two " };
    assert_eq!(state(&view, &input).0, rest);
    keys(&mut view, "ctrl-z ctrl-z");
    assert_eq!(state(&view, &input).0, "one two three");
}

#[test]
fn words_follow_the_screen_in_right_to_left_text() {
    let (mut view, input) = draft("אב גד");
    // Two bytes a letter. The text begins at the right.
    keys(&mut view, "home ctrl-left");
    let word = if cfg!(windows) { 5 } else { 4 };
    assert_eq!(state(&view, &input).1, word..word);
    keys(&mut view, "ctrl-left");
    assert_eq!(state(&view, &input).1, 9..9);
    keys(&mut view, "ctrl-right");
    assert_eq!(state(&view, &input).1, 5..5);
}

/// Beside "אב" the caret's own offset is at one end of the word and what the
/// key crosses first at the other.
#[test]
fn words_are_selected_from_where_the_caret_is_seen() {
    let (mut view, input) = draft("a אב");
    for (key, range) in [
        ("ctrl-left", 0..0),
        ("ctrl-right", 2..2),
        ("shift-ctrl-left", 0..2),
        ("shift-ctrl-right", 2..6),
        // What single steps select, too.
        ("shift-left shift-left", 0..2),
        ("shift-right shift-right", 2..6),
    ] {
        keys(&mut view, "end");
        keys(&mut view, key);
        assert_eq!(state(&view, &input).1, range, "{key}");
    }
}

#[test]
fn a_paste_over_everything_is_taken_back_alone() {
    let (mut view, input) = draft("");
    let clipboard = |view: &mut VisualTestContext, text: &str| {
        let item = ClipboardItem::new_string(text.to_owned());
        view.update(|_, cx| cx.write_to_clipboard(item));
    };
    clipboard(&mut view, "abcd");
    keys(&mut view, "a b c ctrl-a ctrl-v");
    assert_eq!(state(&view, &input).0, "abcd");
    keys(&mut view, "ctrl-z");
    assert_eq!(state(&view, &input).0, "abc");
    keys(&mut view, "ctrl-z");
    assert_eq!(state(&view, &input).0, "");
    // One pasted letter, one cut, and typing after the caret has moved.
    clipboard(&mut view, "c");
    keys(&mut view, "a b ctrl-v d left right e shift-left ctrl-x");
    for text in ["abcd", "abcde", "abcd", "abc", "ab", ""] {
        assert_eq!(state(&view, &input).0, text);
        keys(&mut view, "ctrl-z");
    }
}

#[test]
fn a_line_break_costs_only_itself() {
    let (mut view, input) = draft("map ");
    view.update(|w, cx| {
        input.update(cx, |f, cx| {
            // Return as text does nothing in one line.
            f.replace_text_in_range(None, "\n", w, cx);
            assert_eq!(f.content, "map ");
            f.replace_text_in_range(None, "one\ntwo", w, cx);
            assert_eq!(f.content, "map one two");
            f.replace_and_mark_text_in_range(None, " 地\n図", Some(4..4), w, cx);
            assert_eq!(f.content, "map one two 地 図");
            assert_eq!(f.marked_text_range(w, cx), Some(11..15));
        })
    });
}
