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
            f.rows = 1;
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

fn size_of(view: &VisualTestContext, input: &Entity<TextInput>) -> (usize, f32) {
    input.read_with(view, |field, _| {
        let lines = field.last_layout.as_ref().unwrap().lines.len();
        let height = field.viewport.unwrap().size.height / field.line_height;
        (lines, height)
    })
}

#[test]
fn a_composer_grows_with_its_text_and_then_scrolls() {
    let (mut view, input) = draft("one");
    let one = size_of(&view, &input);
    assert_eq!(one.0, 1);
    keys(&mut view, "shift-enter t w o");
    assert_eq!(state(&view, &input).0, "one\ntwo");
    let (lines, height) = size_of(&view, &input);
    assert_eq!((lines, height.round()), (2, 2.));
    // Long words break too, so nothing runs out of the view.
    let long = "path/".repeat(200);
    view.update(|w, cx| input.update(cx, |f, cx| f.replace_text_in_range(None, &long, w, cx)));
    view.run_until_parked();
    assert!(size_of(&view, &input).0 > 3);
    input.read_with(&view, |field, _| {
        let room = field.viewport.unwrap().size.width;
        let shaped = field.last_layout.as_ref().unwrap();
        assert!(shaped.lines.iter().all(|(_, line)| line.width() <= room));
    });
    for _ in 0..COMPOSER_ROWS {
        keys(&mut view, "shift-enter x");
    }
    let (lines, height) = size_of(&view, &input);
    assert!(lines > COMPOSER_ROWS);
    assert_eq!(height.round(), COMPOSER_ROWS as f32);
    // The caret is in view at both ends.
    let caret_shows = |view: &VisualTestContext| {
        input.read_with(view, |field, _| {
            let visual = field.last_layout.as_ref().unwrap().visual();
            let top = field.text_y + field.line_height * visual.at(field.caret()) as f32;
            let viewport = field.viewport.unwrap();
            let near = px(1.);
            top >= viewport.top() - near && top + field.line_height <= viewport.bottom() + near
        })
    };
    assert!(caret_shows(&view));
    keys(&mut view, "ctrl-a left");
    assert!(caret_shows(&view));
    input.read_with(&view, |field, _| assert_eq!(field.scroll, px(0.)));
    // All of it goes at once, and so does the room.
    keys(&mut view, "ctrl-a backspace");
    assert_eq!(size_of(&view, &input), one);
}

#[test]
fn up_and_down_keep_their_column_across_a_shorter_line() {
    let (mut view, input) = draft("abcdef\nx\nabcdef");
    for (key, range) in [
        ("up", 8..8),
        ("up", 6..6),
        // Above the first line is the start, as below the last one is the end.
        ("up", 0..0),
        ("down", 8..8),
        ("down", 15..15),
        ("down", 15..15),
        ("shift-up", 8..15),
        ("shift-up", 6..15),
    ] {
        keys(&mut view, key);
        assert_eq!(state(&view, &input).1, range, "{key}");
    }
}

#[test]
fn the_wheel_moves_the_lines_and_a_key_brings_the_caret_back() {
    let (mut view, input) = draft(&"line\n".repeat(20));
    let at = input.read_with(&view, |field, _| field.viewport.unwrap().center());
    let scroll = |view: &VisualTestContext| input.read_with(view, |field, _| field.scroll);
    let bottom = scroll(&view);
    assert!(bottom > px(0.));
    view.simulate_event(ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(60.))),
        ..Default::default()
    });
    view.run_until_parked();
    assert_eq!(scroll(&view), bottom - px(60.));
    keys(&mut view, "x");
    assert_eq!(scroll(&view), bottom);
}

#[test]
fn a_password_shows_and_gives_away_only_its_length() {
    let (mut view, input) = draft("");
    view.update(|_, cx| input.update(cx, |f, cx| f.hide(true, cx)));
    view.run_until_parked();
    let clipboard = |view: &mut VisualTestContext| {
        view.update(|_, cx| cx.read_from_clipboard().and_then(|it| it.text()))
    };
    let item = ClipboardItem::new_string("mine".into());
    view.update(|_, cx| cx.write_to_clipboard(item));
    keys(&mut view, "t w o space w ctrl-a ctrl-c");
    assert_eq!(clipboard(&mut view).as_deref(), Some("mine"));
    keys(&mut view, "ctrl-x");
    assert_eq!(state(&view, &input), ("two w".into(), 0..5));
    // No words to find, and nothing that Undo could show.
    keys(&mut view, "end ctrl-left");
    assert_eq!(state(&view, &input).1, 0..0);
    keys(&mut view, "ctrl-z");
    assert_eq!(state(&view, &input).0, "two w");
    let page = crate::tests::tree(&mut view).to_string();
    assert!(!page.contains("two w") && page.contains(&shape::DOT.repeat(5)));
    assert!(page.contains("PasswordInput"));
    view.update(|w, cx| {
        input.update(cx, |f, cx| {
            assert_eq!(f.text_for_range(0..5, &mut None, w, cx), None);
            f.hide(false, cx);
        })
    });
    view.run_until_parked();
    let page = crate::tests::tree(&mut view).to_string();
    assert!(page.contains("two w"));
}

/// Every line of the last frame, with its caret stops.
fn stops(
    view: &VisualTestContext,
    input: &Entity<TextInput>,
) -> Vec<Rc<aulora_text_layout::VisualLine>> {
    input.read_with(view, |field, _| {
        let lines = field.last_layout.as_ref().unwrap().visual();
        (0..lines.count()).map(|i| lines.shape(i)).collect()
    })
}

#[test]
fn a_key_shapes_only_its_own_paragraph_again() {
    let text = "a paragraph that is long enough to go on in another line of a narrow field\n";
    let (mut view, input) = draft(&text.repeat(40));
    let check = |view: &mut VisualTestContext, keys_pressed: &str, new: usize| {
        let before = stops(view, &input);
        keys(view, keys_pressed);
        let after = stops(view, &input);
        let known = |line: &Rc<aulora_text_layout::VisualLine>| {
            before.iter().any(|old| Rc::ptr_eq(old, line))
        };
        let made = after.iter().filter(|line| !known(line)).count();
        assert!(made <= new, "{keys_pressed}: {made} of {}", after.len());
        // The same lines as those of a field that never had another text.
        view.update(|w, cx| {
            input.update(cx, |field, cx| {
                let last = field.last_layout.take().unwrap();
                let style = field.style.clone().unwrap();
                let width = field.viewport.map(|viewport| viewport.size.width);
                let fresh = Shaped::new(field, &style, width, w, cx);
                let of = |shaped: &Shaped| {
                    let lines = shaped.lines.iter();
                    let lines = lines.map(|(at, line)| (at.clone(), line.width()));
                    lines.collect::<Vec<_>>()
                };
                assert_eq!(of(&last), of(&fresh), "{keys_pressed}");
                field.last_layout = Some(last);
            })
        });
    };
    let lines = stops(&view, &input).len();
    let each = (lines - 1) / 40;
    check(&mut view, "x", 1);
    for _ in 0..20 {
        keys(&mut view, "up");
    }
    check(&mut view, "x", each + 1);
    check(&mut view, "shift-enter", 2 * each + 2);
    check(&mut view, "backspace", 2 * each + 2);
    check(&mut view, "ctrl-backspace", each + 1);
    check(&mut view, "ctrl-z", each + 1);
}
