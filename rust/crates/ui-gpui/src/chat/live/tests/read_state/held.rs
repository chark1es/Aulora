//! What ends, keeps or joins a manual mark, and what counts as a press or as
//! a painted read.
use super::mark::at_end;
use super::*;
use core::prelude::v1::test;

/// An Alt press on row 20 that is interrupted, then released on the row.
fn interrupted(how: &str) -> Vec<i64> {
    let mut rig = at_end();
    let text = rig.text_of(20);
    let alt = Modifiers::alt();
    rig.cx.simulate_mouse_down(text, MouseButton::Left, alt);
    match how {
        "another press" => {
            // Its release never arrived, and the next press is elsewhere.
            let away = point(px(1000.), px(600.));
            rig.cx
                .simulate_mouse_down(away, MouseButton::Left, Modifiers::default());
        }
        "deactivation" => {
            rig.focus_window(false);
            rig.focus_window(true);
        }
        _ => {
            rig.go(GENERAL);
            rig.go(DESIGN);
        }
    }
    rig.paint();
    let text = rig.text_of(20);
    rig.cx.simulate_mouse_up(text, MouseButton::Left, alt);
    rig.paint();
    rig.unread()
}

#[test]
fn an_interrupted_alt_press_marks_nothing() {
    for how in ["another press", "deactivation", "leaving"] {
        assert_eq!(interrupted(how), [0_i64; 0], "{how}");
    }
}

#[test]
fn purging_forgets_an_alt_press() {
    let mut rig = at_end();
    let text = rig.text_of(20);
    rig.cx
        .simulate_mouse_down(text, MouseButton::Left, Modifiers::alt());
    rig.push(Update::Denied);
    assert!(rig.read(|s| s.live.as_ref().unwrap().alt_press.is_none()));
}

#[test]
fn a_save_that_finishes_late_leaves_a_newer_mark() {
    for retry in [false, true] {
        let mut rig = at_end();
        if retry {
            rig.send("Failed once");
            let (id, _) = rig.sent().unwrap();
            rig.push(Update::Status(id, State::Failed));
        }
        rig.paint();
        let id = rig.message_id(20);
        // Send or Try again, then a mark while the save is still running.
        rig.shell.update_in(&mut rig.cx, |s, w, cx| {
            if retry {
                let failed = s.live.as_ref().unwrap().entries[24].id.clone();
                s.retry(&failed, DESIGN, w, cx);
            } else {
                s.input.update(cx, |f, cx| f.restore("Slow".into(), cx));
                s.send_design(DESIGN, cx);
            }
            assert!(s.live.as_ref().unwrap().saving.is_some());
            s.mark_unread(DESIGN, id, cx);
            s.poll_live(cx);
        });
        rig.paint();
        assert_eq!(rig.unread(), [20, 22, 24], "retry: {retry}");
        // The next send was submitted after the mark, so it ends it.
        rig.send("Next");
        assert!(rig.unread().is_empty(), "retry: {retry}");
    }
}

#[test]
fn a_row_a_snapshot_restores_inside_the_run_joins_it() {
    let mut rig = at_end();
    rig.mark(20);
    let without: Vec<_> = history().into_iter().filter(|r| r.seq != 22).collect();
    rig.push(Update::Reset(without));
    rig.paint();
    assert_eq!(rig.unread(), [20, 24]);
    rig.push(Update::Reset(history()));
    rig.paint();
    assert_eq!(rig.unread(), [20, 22, 24]);
    // The chosen row itself, dropped and restored, takes the line back.
    rig.push(Update::Reset(history()[20..].to_vec()));
    rig.paint();
    rig.push(Update::Reset(history()));
    rig.paint();
    assert_eq!(rig.unread(), [20, 22, 24]);
    let id = rig.message_id(20);
    assert_eq!(rig.first_new(), Some(id));
    // A restored row before the run stays read.
    rig.push(Update::Reset(history()[19..].to_vec()));
    rig.push(Update::Reset(history()));
    assert_eq!(rig.unread(), [20, 22, 24]);
}

#[test]
fn arrivals_behind_the_palette_are_not_read() {
    let mut rig = at_end();
    rig.press("ctrl-k");
    rig.push(Update::Insert(row(25, "theo", "Behind the palette")));
    rig.paint();
    rig.paint();
    assert_eq!(rig.unread(), [25]);
    assert_eq!(rig.spoken_after_batch(), "");
    rig.press("escape");
    rig.paint();
    rig.paint();
    assert!(rig.unread().is_empty());
}

#[test]
fn the_palette_does_not_end_a_mark() {
    let mut rig = at_end();
    rig.mark(20);
    rig.press("ctrl-k");
    rig.paint();
    rig.press("escape");
    rig.paint();
    rig.paint();
    assert_eq!(rig.unread(), [20, 22, 24]);
}
