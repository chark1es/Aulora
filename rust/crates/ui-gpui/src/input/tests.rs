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

#[test]
fn a_field_of_one_line_gives_back_the_breaks_that_it_was_given() {
    let (mut view, input) = draft("");
    view.update(|w, cx| {
        input.update(cx, |f, cx| {
            f.rows = 1;
            f.restore("one\ntwo\r\nthree".into(), cx);
            assert_eq!(f.content, "one\ntwo\r\nthree");
            assert_eq!(f.shown(), "one two  three");
            f.replace_text_in_range(None, "!", w, cx);
            assert_eq!(f.content, "one\ntwo\r\nthree!");
        })
    });
    // It is drawn, and the caret goes through it, in one line.
    view.run_until_parked();
    assert_eq!(size_of(&view, &input).0, 1);
    keys(&mut view, "home right right right right x");
    assert_eq!(state(&view, &input).0, "one\nxtwo\r\nthree!");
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

/// What is drawn, and where the caret can stand: each line's part of the text, its width and
/// the place of every character in it.
type Look = Vec<(Range<usize>, Pixels, Vec<Pixels>)>;

fn look(shaped: &Shaped) -> Look {
    let order = shaped.visual();
    let lines = shaped.lines.iter();
    lines
        .map(|(at, line)| {
            let part = &shaped.content[at.clone()];
            let places = part.grapheme_indices(true).flat_map(|(i, _)| {
                [false, true].map(|leading| {
                    order.x(Caret {
                        offset: at.start + i,
                        leading,
                    })
                })
            });
            let places = places.chain([order.x(at.end.into())]).collect();
            (at.clone(), line.width(), places)
        })
        .collect()
}

/// The field as it is, and as one that never had another text would draw it.
fn compare(view: &mut VisualTestContext, input: &Entity<TextInput>, after: &str) {
    view.run_until_parked();
    view.update(|w, cx| {
        input.update(cx, |field, cx| {
            let last = field.last_layout.take().unwrap();
            assert_eq!(last.content, field.content, "{after}");
            let style = field.style.clone().unwrap();
            let width = field.viewport.map(|viewport| viewport.size.width);
            let fresh = Shaped::new(field, &style, width, w, cx);
            assert_eq!(look(&last), look(&fresh), "{after}: {:?}", field.content);
            field.last_layout = Some(last);
        });
    });
}

#[test]
fn a_changed_text_looks_as_if_it_had_been_shaped_as_a_whole() {
    let mut seed = 11_u64;
    let mut random = |most: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % most
    };
    let long = "a very long line without a break ".repeat(60);
    let texts = [
        "x",
        " ",
        "\n",
        "\n\n",
        "a word",
        "👩‍👩‍👧",
        "🌲e\u{301}",
        "אבג דה",
        "abc אבג 12",
        "語の行",
        "one\ntwo\nthree",
        "\nאבג\n👩‍👩‍👧 x\n",
        long.as_str(),
    ];
    let (mut view, input) = draft("one\ntwo\n\nthree");
    compare(&mut view, &input, "the first text");
    for round in 0..250 {
        let text = input.read_with(&view, |field, _| field.content.clone());
        let mut stops: Vec<usize> = text.grapheme_indices(true).map(|(i, _)| i).collect();
        stops.push(text.len());
        let from = random(stops.len());
        // Often nothing or little, and sometimes several paragraphs.
        let many = [0, 0, 1, 3, 40, 400][random(6)];
        let to = (from + many).min(stops.len() - 1);
        // It would only grow otherwise.
        let new = if text.len() > 6_000 {
            ""
        } else {
            texts[random(texts.len())]
        };
        let range = if text.len() > 6_000 {
            0..stops[stops.len() / 2]
        } else {
            stops[from]..stops[to]
        };
        let after = format!("{round}: {new:?} for {range:?}");
        view.update(|w, cx| input.update(cx, |field, cx| field.put(range, new, w, cx)));
        compare(&mut view, &input, &after);
    }
}

fn made(view: &VisualTestContext, input: &Entity<TextInput>) -> usize {
    input.read_with(view, |field, _| field.last_layout.as_ref().unwrap().made)
}

/// Counted, not timed, so it says the same on every computer.
#[test]
fn a_key_shapes_only_its_own_paragraph() {
    let (mut view, input) = draft(&"a paragraph of a long note\n".repeat(500));
    assert_eq!(made(&view, &input), 501);
    for _ in 0..50 {
        keys(&mut view, "up");
    }
    for (key, most) in [
        ("x", 1),
        ("backspace", 1),
        ("shift-enter", 2),
        ("backspace", 2),
        // It takes the break before the caret too, so two become one, and then two again.
        ("ctrl-backspace", 1),
        ("ctrl-z", 2),
    ] {
        keys(&mut view, key);
        let made = made(&view, &input);
        assert!(made <= most, "{key}: {made}");
        compare(&mut view, &input, key);
    }
}

/// Somebody else writes in the same text.
#[test]
fn a_change_from_elsewhere_shapes_only_its_own_paragraph() {
    let line = "a paragraph of a long note\n";
    let (mut view, input) = draft(&line.repeat(500));
    let theirs = format!("{}theirs {}", line.repeat(200), line.repeat(300));
    let at = theirs.len() - 5;
    view.update(|_, cx| input.update(cx, |field, cx| field.take_over(theirs.into(), at..at, cx)));
    compare(&mut view, &input, "a change from elsewhere");
    assert!(made(&view, &input) <= 1);
}

#[test]
fn another_look_is_shaped_as_a_whole() {
    let (mut view, input) = draft(&"two words\n".repeat(20));
    let new = |view: &mut VisualTestContext, change: &dyn Fn(&mut TextStyle, &mut Pixels)| {
        view.update(|w, cx| {
            input.update(cx, |field, cx| {
                let mut style = field.style.clone().unwrap();
                let mut width = field.viewport.unwrap().size.width;
                change(&mut style, &mut width);
                field.content = format!("{}x", field.content).into();
                let made = Shaped::new(field, &style, Some(width), w, cx).made;
                field.content = field.last_layout.as_ref().unwrap().content.clone();
                made
            })
        })
    };
    assert_eq!(new(&mut view, &|_, _| {}), 1);
    assert_eq!(new(&mut view, &|_, width| *width *= 0.5), 21);
    let larger = |style: &mut TextStyle, _: &mut Pixels| style.font_size = px(31.).into();
    assert_eq!(new(&mut view, &larger), 21);
    let light = |style: &mut TextStyle, _: &mut Pixels| style.color = gpui::red();
    assert_eq!(new(&mut view, &light), 21);
    let bold = |style: &mut TextStyle, _: &mut Pixels| style.font_weight = gpui::FontWeight::BOLD;
    assert_eq!(new(&mut view, &bold), 21);
    // Dots, and the text again.
    view.update(|_, cx| input.update(cx, |field, cx| field.hide(true, cx)));
    view.run_until_parked();
    assert_eq!(made(&view, &input), 1);
    view.update(|_, cx| input.update(cx, |field, cx| field.hide(false, cx)));
    view.run_until_parked();
    assert_eq!(made(&view, &input), 21);
}
