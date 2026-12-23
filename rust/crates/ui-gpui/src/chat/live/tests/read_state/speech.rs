//! What the status region says when a confirmation meets an arrival count
//! or a focus move.
use super::mark::{at_end, live_arrivals};
use super::*;
use core::prelude::v1::test;

/// Every text the region shows over the next frames, without repeats.
fn heard(rig: &mut Rig) -> Vec<String> {
    let mut heard: Vec<String> = vec![];
    for _ in 0..5 {
        let text = live_arrivals(rig).1;
        if !text.is_empty() && heard.last() != Some(&text) {
            heard.push(text);
        }
        rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    }
    heard
}

#[test]
fn a_count_no_frame_drew_is_spoken_after_the_confirmation() {
    let mut rig = at_end();
    rig.push(Update::Insert(row(25, "theo", "Just arrived")));
    let id = rig.message_id(20);
    // The batch timer, then the mark, both before a frame is drawn.
    rig.shell.update(&mut rig.cx, |s, cx| {
        let generation = s.live.as_ref().unwrap().arrivals.generation;
        s.end_batch(generation, cx);
        s.mark_unread(DESIGN, id, cx);
    });
    assert_eq!(heard(&mut rig), ["Marked as unread", "1 new message"]);
}

#[test]
fn escape_on_the_jump_control_still_drops_an_undrawn_count() {
    let mut rig = super::jump::skipped_above("End");
    rig.press("shift-tab");
    assert_eq!(rig.focused().0, "latest");
    let script = &mut rig.script;
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        script.push(Update::Insert(row(45, "theo", "Right before Esc")));
        s.poll_live(cx);
        let generation = s.live.as_ref().unwrap().arrivals.generation;
        s.end_batch(generation, cx);
        assert!(s.escape_marks_read(w, cx));
    });
    assert_eq!(heard(&mut rig), ["Marked as read"]);
}

#[test]
fn a_focus_move_in_the_confirmation_frame_defers_the_confirmation() {
    let mut rig = at_end();
    let index = rig.index(20);
    rig.open_menu_at(DESIGN, index);
    rig.press("enter");
    assert_eq!(live_arrivals(&mut rig).1, "");
    // The frame that would speak also loses the focused row to a snapshot.
    rig.push(Update::Reset(history()[20..].to_vec()));
    rig.cx.run_until_parked();
    assert_eq!(live_arrivals(&mut rig), ("composer".into(), String::new()));
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    assert_eq!(
        live_arrivals(&mut rig),
        ("composer".into(), "Marked as unread".into())
    );
}

/// The region's text now, after a frame.
fn region(rig: &mut Rig) -> String {
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    live_arrivals(rig).1
}

/// Two arrivals, the first batch ending before any frame is drawn and before
/// the second arrives.
fn two_batches_between_frames(rig: &mut Rig) {
    let script = &mut rig.script;
    rig.shell.update_in(&mut rig.cx, |s, _, cx| {
        script.push(Update::Insert(row(25, "theo", "First")));
        s.poll_live(cx);
        let generation = s.live.as_ref().unwrap().arrivals.generation;
        s.end_batch(generation, cx);
        script.push(Update::Insert(row(26, "theo", "Second")));
        s.poll_live(cx);
    });
}

#[test]
fn an_undrawn_count_does_not_end_the_next_batch_early() {
    let mut rig = at_end();
    two_batches_between_frames(&mut rig);
    assert_eq!(region(&mut rig), "1 new message");
    let advance = |rig: &mut Rig, ms| {
        rig.cx.executor().advance_clock(Duration::from_millis(ms));
        rig.cx.run_until_parked();
    };
    advance(&mut rig, 999);
    assert_eq!(region(&mut rig), "1 new message", "its own second");
    // The same words again, so the region clears for a frame first.
    let mut heard = vec![];
    rig.cx.executor().advance_clock(Duration::from_millis(1));
    rig.cx.run_until_parked();
    for _ in 0..4 {
        let text = live_arrivals(&mut rig).1;
        if heard.last() != Some(&text) {
            heard.push(text);
        }
        rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    }
    assert_eq!(heard, ["", "1 new message"]);
}

#[test]
fn a_snapshot_trims_a_count_that_is_still_waiting() {
    let mut rig = at_end();
    let script = &mut rig.script;
    rig.shell.update_in(&mut rig.cx, |s, _, cx| {
        for seq in 25..=26 {
            script.push(Update::Insert(row(seq, "theo", "Just arrived")));
        }
        s.poll_live(cx);
        let generation = s.live.as_ref().unwrap().arrivals.generation;
        s.end_batch(generation, cx);
        let mut kept = history();
        kept.push(row(25, "theo", "Just arrived"));
        script.push(Update::Reset(kept));
        s.poll_live(cx);
    });
    assert_eq!(region(&mut rig), "1 new message");
}
