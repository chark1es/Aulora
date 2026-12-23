//! The jump control's direction, count, landing and focus, Esc, and the
//! live entries in the control manifest and focus replay.
use super::*;
use core::prelude::v1::test;

/// Scrolled up with 20 arrivals below, then past them to the end: with
/// the End key on a message, or the wheel. Focus ends in the composer.
pub(super) fn skipped_above(how: &str) -> Rig {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=44);
    assert_eq!(rig.read(position), (3, px(9.), Some(2024), 20));
    if how == "End" {
        // Shift+Tab from the composer passes the control and a message's
        // actions, then reaches the message itself.
        rig.cx.update(|w, cx| w.draw(cx).clear(cx));
        let message = |id: &str| id.starts_with("row.") && id.matches('.').count() == 1;
        for _ in 0..8 {
            rig.press("shift-tab");
            if message(&rig.focused().0) {
                break;
            }
        }
        assert!(message(&rig.focused().0), "{:?}", rig.focused());
        rig.press("end");
        assert_eq!(rig.focused().0, "row.2043");
    } else {
        rig.shell.update(&mut rig.cx, |s, cx| {
            s.views.timelines[&DESIGN].list.scroll_by(px(100_000.));
            cx.notify();
        });
    }
    rig.paint();
    rig.paint();
    // Tab past the last message's actions and the jump control.
    for _ in 0..8 {
        if rig.focused().0 == "composer" {
            break;
        }
        rig.press("tab");
    }
    assert_eq!(rig.focused().0, "composer");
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
    // A real click on the rendered control takes the pointer path.
    let mut rig = skipped_above("End");
    let bounds = rig.cx.debug_bounds("latest").expect("control bounds");
    rig.cx.simulate_click(bounds.center(), Modifiers::default());
    rig.paint();
    rig.lands_with_context(24);
    assert_eq!(rig.focused().0, "composer");
    // Enter on the focused control takes the keyboard path.
    let mut rig = skipped_above("End");
    rig.press("shift-tab");
    assert_eq!(rig.focused().0, "latest");
    rig.press("enter");
    rig.paint();
    rig.lands_with_context(24);
    assert_eq!(
        rig.focused(),
        (
            "row.2024".into(),
            "New messages. Theo Park. Arrived while away".into()
        )
    );
}

#[test]
fn control_counts_every_unread_row_and_points_to_the_oldest() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=44);
    // Scroll into the middle of the run, past rows that never painted.
    rig.shell.update(&mut rig.cx, |s, cx| {
        let index = s.live.as_ref().unwrap().index_of(32).unwrap();
        s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(0.),
        });
        cx.notify();
    });
    rig.paint();
    rig.paint();
    let unread = rig.unread();
    assert_eq!(unread[0], 25, "{unread:?}");
    assert_eq!(*unread.last().unwrap(), 44, "{unread:?}");
    assert!(!unread.contains(&32), "{unread:?}");
    // The count is every unread row, and the chevron points to the oldest.
    let label = rig.latest_label().unwrap();
    let total = format!("{} new messages", unread.len());
    assert_eq!(label, format!("{total}. Jump to earlier new messages"));
    assert_eq!(rig.jump(), Some(24));
    rig.lands_with_context(24);
    assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2024.new");
    // The oldest is below now, and the count still matches what Esc clears.
    let left = rig.unread();
    assert!(!left.is_empty() && left.len() < unread.len(), "{left:?}");
    let label = rig.latest_label().unwrap();
    assert_eq!(
        label,
        format!("{} new messages. Jump to new messages", left.len())
    );
    rig.press("escape");
    assert!(rig.unread().is_empty());
}

#[test]
fn assistive_technology_activation_lands_where_the_keyboard_does() {
    use crate::chat::live::jump::REGISTERED;
    let mut rig = skipped_above("End");
    // The rendered control registered its own Click listener, so GPUI does
    // not synthesize a pointer click. The test shell has a screen reader
    // connected, so GPUI keeps each frame's registrations until the next
    // one. The entry is live only through the closure GPUI holds.
    REGISTERED.with_borrow_mut(HashMap::clear);
    rig.shell.update(&mut rig.cx, |_, cx| cx.notify());
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    let registered = REGISTERED
        .with_borrow(|r| r.get("latest").and_then(std::rc::Weak::upgrade))
        .expect("listener registered with GPUI");
    assert_eq!(registered.action, accesskit::Action::Click);
    rig.cx.update(|w, cx| (registered.listener)(None, w, cx));
    drop(registered);
    rig.paint();
    rig.lands_with_context(24);
    assert_eq!(
        rig.focused(),
        (
            "row.2024".into(),
            "New messages. Theo Park. Arrived while away".into()
        )
    );
}

#[test]
fn focus_moves_to_the_composer_when_the_jump_control_disappears() {
    let mut rig = skipped_above("End");
    rig.press("shift-tab");
    assert_eq!(rig.focused().0, "latest");
    // A post from the reader's phone reads every row, so the control goes.
    rig.push(Update::Insert(row(45, "mira", "Posted from my phone")));
    rig.paint();
    assert!(rig.latest_label().is_none());
    assert_eq!(rig.focused().0, "composer");
    rig.press("tab");
    assert_eq!(rig.focused().1, "Add to message");
}

#[test]
fn context_line_survives_a_width_change() {
    for width in [760., 1440.] {
        // Narrowed or widened while another conversation was open.
        let mut rig = Rig::new();
        rig.cx.simulate_resize(size(px(1100.), px(900.)));
        rig.push(Update::Reset(history()));
        rig.paint();
        rig.go(GENERAL);
        rig.arrivals(25..=44);
        rig.cx.simulate_resize(size(px(width), px(900.)));
        rig.paint();
        rig.go(DESIGN);
        rig.paint();
        rig.lands_with_context(24);
        // Narrowed or widened while scrolled up, then a jump.
        let mut rig = Rig::new();
        rig.cx.simulate_resize(size(px(1100.), px(900.)));
        rig.push(Update::Reset(history()));
        rig.scroll(DESIGN, 3);
        rig.arrivals(25..=44);
        rig.paint();
        rig.cx.simulate_resize(size(px(width), px(900.)));
        rig.paint();
        // Neither row is measured at this width yet, so the jump starts the
        // target at the top. The layout measures both and context follows.
        let jumped = rig.shell.update(&mut rig.cx, |s, cx| {
            cx.notify();
            s.jump(DESIGN)
        });
        assert_eq!(jumped, Some(24));
        assert_eq!(
            rig.top(),
            ListOffset {
                item_ix: 24,
                offset_in_item: px(0.)
            },
            "{width}"
        );
        rig.paint();
        rig.lands_with_context(24);
    }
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
    // Esc on the jump control clears the next run, and focus moves to the
    // composer, which follows the control in Tab order.
    rig.arrivals(47..=48);
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        w.focus(&s.editor(DESIGN).focus_handle(cx), cx)
    });
    rig.press("shift-tab");
    assert_eq!(rig.focused().0, "latest");
    rig.press("escape");
    assert!(rig.unread().is_empty());
    assert!(rig.latest_label().is_none());
    assert_eq!(rig.focused().0, "composer");
    assert_eq!(rig.spoken_after_batch(), "Marked as read");
    // Esc elsewhere leaves the conversation unread.
    rig.go(GENERAL);
    rig.arrivals(49..=49);
    rig.press("escape");
    assert_eq!(rig.unread(), [49]);
}

#[test]
fn escape_says_marked_as_read_once_and_the_control_hints_at_it() {
    let mut rig = skipped_above("End");
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    let tree = crate::tests::tree(&mut rig.cx);
    let control = tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .find(|n| n["aria"]["tooltip"] == "latest")
        .unwrap();
    assert_eq!(
        control["aria"]["description"],
        crate::chat::live::jump::ESCAPE_HINT
    );
    // A batch of arrivals waiting to be counted is read by Esc, so only
    // the confirmation is spoken.
    rig.arrivals(45..=46);
    rig.press("escape");
    assert_eq!(rig.spoken_after_batch(), "Marked as read");
    // The region changes again only when Esc clears a later run, even one
    // that arrived while another conversation was open.
    rig.go(GENERAL);
    rig.arrivals(47..=47);
    assert_eq!(rig.spoken_after_batch(), "");
    rig.go(DESIGN);
    rig.press("escape");
    assert_eq!(rig.spoken_after_batch(), "Marked as read");
    assert!(rig.unread().is_empty());
}

const LIVE_REPLAY: [(&str, &str); 2] = [
    (
        "liveJumpDown",
        "# Scrolled up with 20 unread messages below.",
    ),
    (
        "liveJumpUp",
        "# After End on a message, with the skipped unread messages only above.",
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
    replay.push_str(&super::mark::replay());
    let fixture = include_str!("../../../../../fixtures/focus.txt");
    assert_eq!(replay, fixture.split_once("\n\n").unwrap().1);
}
