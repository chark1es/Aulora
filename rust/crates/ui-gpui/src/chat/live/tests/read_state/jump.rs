//! The jump control's direction, count, landing and focus, Esc, and the
//! live entries in the control manifest and focus replay.
use super::*;
use core::prelude::v1::test;

/// Scrolled up with 20 arrivals below, then End past them.
fn skipped_above(how: &str) -> Rig {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=44);
    assert_eq!(rig.read(position), (3, px(9.), Some(2024), 20));
    rig.shell.update(&mut rig.cx, |s, cx| {
        let list = &s.views.timelines[&DESIGN].list;
        match how {
            "End" => list.scroll_to_end(),
            _ => list.scroll_by(px(100_000.)),
        }
        cx.notify();
    });
    rig.paint();
    rig.paint();
    rig
}

#[test]
fn jump_goes_to_the_oldest_unread_row_and_reads_only_painted_rows() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=44);
    let label = rig.latest_label().unwrap();
    assert_eq!(label, "20 new messages. Jump to new messages");
    assert_eq!(rig.jump(), Some(24));
    rig.lands_with_context(24);
    assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2024.new");
    let mut unread = rig.unread();
    assert!(!unread.is_empty() && unread.len() < 20, "{unread:?}");
    assert_eq!(unread, (45 - unread.len() as i64..45).collect::<Vec<_>>());
    // Each press continues down from the oldest row still unread, which
    // lands below a line of context unless the list ends first.
    for _ in 0..10 {
        if unread.is_empty() {
            break;
        }
        let index = rig.read(|s| s.live.as_ref().unwrap().index_of(unread[0]).unwrap());
        assert_eq!(rig.jump(), Some(index));
        if rig.top().item_ix < 44 {
            rig.lands_with_context(index);
        }
        let next = rig.unread();
        assert!(next.len() < unread.len());
        unread = next;
    }
    assert!(unread.is_empty());
    assert!(rig.latest_label().is_none());
    assert_eq!(rig.read(position).2, Some(2024));
}

#[test]
fn end_past_unread_rows_offers_a_way_back_to_them() {
    for how in ["End", "wheel"] {
        let mut rig = skipped_above(how);
        // The rows skipped on the way stay unread under the New line.
        let unread = rig.unread();
        assert!(!unread.is_empty() && unread.len() < 20, "{how}: {unread:?}");
        assert_eq!(unread, (25..25 + unread.len() as i64).collect::<Vec<_>>());
        // Nothing unread is below, so the control points up and counts the
        // rows above. It goes to the oldest with one line of context.
        let label = rig.latest_label().unwrap();
        let expected = format!(
            "{} new messages. Jump to earlier new messages",
            unread.len()
        );
        assert_eq!(label, expected, "{how}");
        assert_eq!(rig.jump(), Some(24));
        rig.lands_with_context(24);
        assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2024.new");
        assert!(rig.unread().len() < unread.len(), "{how}");
        // The rest are below now, so the control points down again.
        for _ in 0..10 {
            if rig.unread().is_empty() {
                break;
            }
            let label = rig.latest_label().unwrap();
            assert!(label.ends_with(". Jump to new messages"), "{how}: {label}");
            rig.jump();
        }
        assert!(rig.unread().is_empty(), "{how}");
    }
}

#[test]
fn jump_control_is_not_offered_when_every_unread_row_is_on_screen() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    rig.focus_window(false);
    rig.arrivals(25..=27);
    rig.paint();
    // The New line marks the three rows on screen. Nothing is below.
    assert_eq!(rig.read(position).3, 3);
    assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2024.new");
    assert!(rig.latest_label().is_none());
    rig.shell
        .update(&mut rig.cx, |s, _| assert_eq!(s.jump(DESIGN), None));
    rig.focus_window(true);
    rig.paint();
    assert_eq!(rig.read(position).3, 0);
}

#[test]
fn pointer_jump_keeps_focus_in_the_composer_and_keyboard_jump_moves_it() {
    let mut rig = skipped_above("End");
    let activate = |rig: &mut Rig, keyboard: bool| {
        rig.shell.update_in(&mut rig.cx, |s, w, cx| {
            s.activate_latest(DESIGN, keyboard, w, cx)
        });
        rig.paint();
    };
    activate(&mut rig, false);
    rig.lands_with_context(24);
    assert_eq!(rig.focused().0, "composer");
    let mut rig = skipped_above("End");
    activate(&mut rig, true);
    assert_eq!(
        rig.focused(),
        (
            "row.2024".into(),
            "New messages. Theo Park. Arrived while away".into()
        )
    );
}

#[test]
fn escape_marks_the_conversation_read() {
    let mut rig = skipped_above("End");
    assert!(!rig.unread().is_empty());
    assert_eq!(rig.focused().0, "composer");
    rig.press("escape");
    assert_eq!(rig.read(position).2, None);
    assert!(rig.unread().is_empty());
    assert!(rig.new_line().is_none());
    assert!(rig.latest_label().is_none());
    // With nothing left to clear, Esc is left for other handlers.
    let consumed = rig
        .shell
        .update_in(&mut rig.cx, |s, w, cx| s.escape_marks_read(w, cx));
    assert!(!consumed);
    // A later run starts a new line, and Esc on a message clears it too.
    rig.scroll(DESIGN, 3);
    rig.arrivals(45..=46);
    assert_eq!(rig.read(position), (3, px(9.), Some(2044), 2));
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        w.focus(&s.views.timelines[&DESIGN].rows[3].focus, cx)
    });
    rig.press("escape");
    assert_eq!(rig.read(position), (3, px(9.), None, 0));
    // Esc elsewhere leaves the conversation unread.
    rig.go(GENERAL);
    rig.arrivals(47..=47);
    rig.press("escape");
    assert_eq!(rig.unread(), [47]);
}

const LIVE_REPLAY: [(&str, &str); 2] = [
    (
        "liveJumpDown",
        "# Scrolled up with 20 unread messages below.",
    ),
    (
        "liveJumpUp",
        "# After End, with the skipped unread messages only above.",
    ),
];

#[test]
fn live_jump_control_matches_the_manifest_and_focus_replay() {
    let mut replay = String::from(
        "# Live Design. Shift+Tab from the composer, then Enter on the jump control.\n",
    );
    for (group, comment) in LIVE_REPLAY {
        let mut rig = if group == "liveJumpUp" {
            skipped_above("End")
        } else {
            let mut rig = Rig::new();
            rig.push(Update::Reset(history()));
            rig.scroll(DESIGN, 3);
            rig.arrivals(25..=44);
            rig
        };
        rig.cx.update(|w, cx| w.draw(cx).clear(cx));
        let tree = crate::tests::tree(&mut rig.cx);
        crate::tests::manifest::check_live(&tree, group);
        assert_eq!(rig.focused().0, "composer");
        replay.push_str(comment);
        replay.push('\n');
        for key in ["shift-tab", "enter"] {
            rig.press(key);
            replay.push_str(&format!("{key} · {}\n", rig.focused().1));
        }
    }
    let fixture = include_str!("../../../../../fixtures/focus.txt");
    assert_eq!(replay, fixture.split_once("\n\n").unwrap().1);
}
