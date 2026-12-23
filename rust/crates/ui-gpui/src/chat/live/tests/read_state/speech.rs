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
