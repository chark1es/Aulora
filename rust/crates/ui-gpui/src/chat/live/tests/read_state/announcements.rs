//! Which arrivals are announced, and when a pending batch is dropped.
use super::*;
use core::prelude::v1::test;

#[test]
fn arrivals_are_announced_only_for_the_conversation_on_screen() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.go(GENERAL);
    rig.push(Update::Insert(row(25, "theo", "While in General")));
    assert_eq!(rig.spoken_after_batch(), "");
    rig.go(DESIGN);
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.switch_server(1, w, cx));
    rig.paint();
    rig.push(Update::Insert(row(26, "theo", "On another server")));
    assert_eq!(rig.spoken_after_batch(), "");
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.switch_server(0, w, cx));
    rig.paint();
    // Leaving before the batch ends drops its announcement.
    rig.push(Update::Insert(row(27, "theo", "Just before leaving")));
    rig.go(GENERAL);
    assert_eq!(rig.spoken_after_batch(), "");
    rig.go(DESIGN);
    rig.push(Update::Insert(row(28, "theo", "In view")));
    assert_eq!(rig.spoken_after_batch(), "1 new message");
}

#[test]
fn cancelled_batch_timer_never_speaks_for_a_later_batch() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    let spoken = |rig: &mut Rig| rig.read(|s| s.live.as_ref().unwrap().arrivals.spoken.clone());
    let advance = |rig: &mut Rig, ms: u64| {
        rig.cx.executor().advance_clock(Duration::from_millis(ms));
        rig.cx.run_until_parked();
    };
    rig.cx.run_until_parked();
    rig.push(Update::Insert(row(25, "theo", "Cancelled")));
    let stale = rig.read(|s| s.live.as_ref().unwrap().arrivals.generation);
    advance(&mut rig, 400);
    // Leaving cancels the batch. Returning starts none.
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.navigate(GENERAL, w, cx));
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.navigate(DESIGN, w, cx));
    advance(&mut rig, 500);
    rig.push(Update::Insert(row(26, "theo", "At 0.9 seconds")));
    // Dropping the task cancels it. Even if the old timer still ran, its
    // generation is stale, so it neither speaks nor ends the new batch.
    rig.shell
        .update(&mut rig.cx, |s, cx| s.end_batch(stale, cx));
    assert_eq!(spoken(&mut rig), "");
    // The cancelled timer's second passes without speaking.
    advance(&mut rig, 999);
    assert_eq!(spoken(&mut rig), "");
    advance(&mut rig, 1);
    assert_eq!(spoken(&mut rig), "1 new message");
    // The next batch starts with its first arrival, a full second later.
    rig.push(Update::Insert(row(27, "theo", "At 1.9 seconds")));
    advance(&mut rig, 999);
    assert_eq!(spoken(&mut rig), "");
    advance(&mut rig, 1);
    assert_eq!(spoken(&mut rig), "1 new message");
}

fn live_arrivals(rig: &mut Rig) -> (String, String) {
    let tree = crate::tests::tree(&mut rig.cx);
    let focus = tree["nodes"][tree["gpui_focus"].as_str().unwrap()]["aria"]["tooltip"].clone();
    let label = crate::tests::reader::live_label(&tree, Some("live-arrivals"));
    (
        focus.as_str().unwrap_or_default().to_owned(),
        label.to_owned(),
    )
}

#[test]
fn escape_on_the_control_speaks_after_focus_lands() {
    let mut rig = super::jump::skipped_above("End");
    rig.press("shift-tab");
    assert_eq!(rig.focused().0, "latest");
    // The key press draws the frame that moves focus. The status region is
    // still empty, so the screen reader announces the composer first.
    rig.press("escape");
    assert_eq!(live_arrivals(&mut rig), ("composer".into(), String::new()));
    assert!(rig.unread().is_empty());
    // The next frame, a separate accessibility update, carries the message.
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    assert_eq!(
        live_arrivals(&mut rig),
        ("composer".into(), "Marked as read".into())
    );
}

#[test]
fn marked_as_read_is_drawn_before_an_arrival_can_replace_it() {
    let mut rig = super::jump::skipped_above("End");
    // Esc in the composer, then a message from someone else, both before
    // any frame is drawn.
    let script = &mut rig.script;
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        assert!(s.escape_marks_read(w, cx));
        script.push(Update::Insert(row(45, "theo", "Right after Esc")));
        s.poll_live(cx);
    });
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    assert_eq!(live_arrivals(&mut rig).1, "Marked as read");
    // Once drawn, the arrival's batch speaks after it.
    assert_eq!(rig.spoken_after_batch(), "1 new message");
}

#[test]
fn batch_that_ends_before_marked_as_read_is_drawn_waits_for_it() {
    let mut rig = super::jump::skipped_above("End");
    // Esc and an arrival, then the batch timer fires, all before a frame.
    let script = &mut rig.script;
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        assert!(s.escape_marks_read(w, cx));
        script.push(Update::Insert(row(45, "theo", "Right after Esc")));
        s.poll_live(cx);
        let generation = s.live.as_ref().unwrap().arrivals.generation;
        s.end_batch(generation, cx);
    });
    // The update draws the first frame after Esc.
    assert_eq!(live_arrivals(&mut rig).1, "Marked as read");
    // The count follows in the next frame, and nothing speaks it again.
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    assert_eq!(live_arrivals(&mut rig).1, "1 new message");
    assert_eq!(rig.spoken_after_batch(), "1 new message");
}

#[test]
fn nothing_is_announced_while_the_window_is_unfocused() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    rig.focus_window(false);
    rig.push(Update::Insert(row(25, "theo", "In another app")));
    assert_eq!(rig.spoken_after_batch(), "");
    rig.focus_window(true);
    rig.paint();
    // A pending batch is dropped when focus leaves.
    rig.push(Update::Insert(row(
        26,
        "theo",
        "Just before switching apps",
    )));
    rig.focus_window(false);
    assert_eq!(rig.spoken_after_batch(), "");
    rig.focus_window(true);
    rig.push(Update::Insert(row(27, "theo", "Back in Aulora")));
    assert_eq!(rig.spoken_after_batch(), "1 new message");
}
