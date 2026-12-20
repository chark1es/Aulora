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
    advance(&mut rig, 400);
    // Leaving cancels the batch. Returning starts none.
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.navigate(GENERAL, w, cx));
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.navigate(DESIGN, w, cx));
    advance(&mut rig, 500);
    rig.push(Update::Insert(row(26, "theo", "At 0.9 seconds")));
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
