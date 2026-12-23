//! The jump control while a manual mark holds. Painting reads nothing then,
//! so the control walks down the run and then offers its start.
use super::mark::at_end;
use super::*;
use crate::chat::live::jump::Direction;
use core::prelude::v1::test;

/// A mark on row 4 with 40 more arrivals: several screens of unread rows.
fn long_run() -> Rig {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    for seq in 25..=64 {
        rig.push(Update::Insert(row(seq, "theo", "Arrived while here")));
    }
    let id = rig.message_id(4);
    rig.shell
        .update(&mut rig.cx, |s, cx| s.mark_unread(DESIGN, id, cx));
    rig.paint();
    rig.scroll(DESIGN, 3);
    rig.paint();
    rig
}

fn offered(rig: &mut Rig) -> Option<Direction> {
    rig.read(|s| s.jump_target(DESIGN).map(|jump| jump.direction))
}

fn activate(rig: &mut Rig, how: &str) {
    match how {
        "pointer" => {
            let at = rig.cx.debug_bounds("latest").unwrap().center();
            rig.cx.simulate_click(at, Modifiers::default());
        }
        "keyboard" => {
            rig.shell.update_in(&mut rig.cx, |s, w, cx| {
                w.focus(&s.views.timelines[&DESIGN].latest, cx)
            });
            rig.paint();
            rig.press("enter");
        }
        _ => rig.shell.update_in(&mut rig.cx, |s, w, cx| {
            s.assistive_activation(DESIGN, w, cx)
        }),
    }
    rig.paint();
    rig.paint();
}

/// Where the view is, as pixels from the top of the content.
fn scrolled(rig: &mut Rig) -> Pixels {
    rig.read(|s| {
        let list = &s.views.timelines[&DESIGN].list;
        -list.scroll_px_offset_for_scrollbar().y
    })
}

#[test]
fn the_control_walks_down_a_marked_run_and_then_offers_its_start() {
    for how in ["pointer", "keyboard", "assistive"] {
        let mut rig = long_run();
        let unread = rig.unread().len();
        let mut presses = 0;
        while offered(&mut rig) == Some(Direction::Down) {
            let before = scrolled(&mut rig);
            activate(&mut rig, how);
            assert!(scrolled(&mut rig) > before, "{how}: press {presses} moved");
            presses += 1;
            assert!(presses < 30, "{how}: stuck");
        }
        assert!(presses > 2, "{how}: {presses} screens");
        assert_eq!(rig.unread().len(), unread, "{how}: nothing was read");
        assert_eq!(offered(&mut rig), Some(Direction::Up), "{how}");
        activate(&mut rig, how);
        let index = rig.index(4);
        rig.lands_with_context(index);
        assert_eq!(offered(&mut rig), Some(Direction::Down), "{how}");
    }
}

#[test]
fn a_tall_last_unread_row_is_reached_at_the_end() {
    let mut rig = at_end();
    rig.mark(24);
    let long = "Long paste with every trail note in one message. ".repeat(70);
    // Far enough up that the arrival is not followed.
    rig.scroll(DESIGN, 14);
    rig.push(Update::Insert(row(25, "theo", long.trim_end())));
    rig.paint();
    assert_eq!(offered(&mut rig), Some(Direction::Down));
    // Down onto the tall row, then to its end, then back to the run's start.
    let mut presses = 0;
    while offered(&mut rig) == Some(Direction::Down) {
        let before = scrolled(&mut rig);
        activate(&mut rig, "pointer");
        assert!(scrolled(&mut rig) > before, "press {presses} moved");
        presses += 1;
        assert!(presses < 6, "stuck");
    }
    assert!(presses >= 2, "{presses}");
    assert!(rig.read(|s| s.views.timelines[&DESIGN].at_end()));
    assert_eq!(offered(&mut rig), Some(Direction::Up));
}
