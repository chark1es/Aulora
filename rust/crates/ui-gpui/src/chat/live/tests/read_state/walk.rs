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

/// The bounds of a row, if the last layout measured it, and of the list.
fn laid_out(rig: &mut Rig, index: usize) -> (Option<Bounds<Pixels>>, Bounds<Pixels>) {
    rig.read(|s| {
        let list = &s.views.timelines[&DESIGN].list;
        (list.bounds_for_item(index), list.viewport_bounds())
    })
}

#[test]
fn a_row_cut_off_at_the_bottom_edge_is_the_next_stop() {
    let mut rig = long_run();
    rig.scroll(DESIGN, 30);
    rig.paint();
    let cut = (30..64).find(|&index| {
        let (row, view) = laid_out(&mut rig, index);
        row.is_some_and(|row| row.top() < view.bottom() && row.bottom() > view.bottom())
    });
    let cut = cut.expect("a row across the bottom edge");
    activate(&mut rig, "keyboard");
    rig.lands_with_context(cut);
    let id = rig.read(|s| s.messages[cut].id);
    assert_eq!(rig.focused().0, format!("row.{id}"));
}

/// Row 8 of the history is from someone else, and taller than two views.
fn tall_middle_run() -> Rig {
    let mut rig = Rig::new();
    let mut rows = history();
    let long = "Long paste with every trail note in one message. ".repeat(120);
    rows[7].body = long.trim_end().into();
    rig.push(Update::Reset(rows));
    let id = rig.message_id(4);
    rig.shell
        .update(&mut rig.cx, |s, cx| s.mark_unread(DESIGN, id, cx));
    rig.scroll(DESIGN, 3);
    rig.paint();
    rig
}

/// The part of the row at `index` in view, measured from the row's top.
fn part_in_view(rig: &mut Rig, index: usize) -> Option<(Pixels, Pixels)> {
    let (row, view) = laid_out(rig, index);
    let row = row?;
    let top = (view.top() - row.top()).max(px(0.));
    let bottom = (view.bottom() - row.top()).min(row.size.height);
    (bottom > top).then_some((top, bottom))
}

/// Adds what this view shows of the tall row, and notes the two heights.
fn record(rig: &mut Rig, shown: &mut Vec<(Pixels, Pixels)>, heights: &mut (Pixels, Pixels)) {
    shown.extend(part_in_view(rig, 7));
    if let (Some(row), list) = laid_out(rig, 7) {
        *heights = (row.size.height, list.size.height);
    }
}

/// A keyboard or assistive press focuses a row that is in view.
fn assert_focus_in_view(rig: &mut Rig, how: &str) {
    let id = rig.focused().0;
    let index = rig.read(|s| {
        let rows = &s.views.timelines[&DESIGN].rows;
        rows.iter().position(|row| row.base.as_ref() == id)
    });
    let index = index.unwrap_or_else(|| panic!("{how}: focus on {id}"));
    // At the end anchor GPUI reports no row bounds. The focused row's
    // bottom is in view if the rows after it take less than one viewport.
    let visible_at_end = rig.read(|s| {
        let view = &s.views.timelines[&DESIGN];
        view.at_end()
            && (index + 1..view.rows.len())
                .map(|i| view.measured_height(i))
                .sum::<Pixels>()
                < view.list.viewport_bounds().size.height
    });
    assert!(
        visible_at_end || part_in_view(rig, index).is_some(),
        "{how}: {id} out of view"
    );
}

#[test]
fn every_part_of_a_tall_middle_row_is_shown_before_moving_on() {
    for how in ["pointer", "keyboard", "assistive"] {
        let mut rig = tall_middle_run();
        let (mut shown, mut heights) = (vec![], (px(0.), px(0.)));
        record(&mut rig, &mut shown, &mut heights);
        let mut presses = 0;
        while offered(&mut rig) == Some(Direction::Down) {
            let before = scrolled(&mut rig);
            activate(&mut rig, how);
            assert!(scrolled(&mut rig) > before, "{how}: press {presses} moved");
            if how != "pointer" {
                assert_focus_in_view(&mut rig, how);
            }
            record(&mut rig, &mut shown, &mut heights);
            presses += 1;
            assert!(presses < 30, "{how}: stuck");
        }
        let (height, view) = heights;
        assert!(height > view * 2., "{how}: {height:?} in {view:?}");
        assert!(shown.len() > 2, "{how}: {shown:?}");
        assert_eq!(shown[0].0, px(0.), "{how}: {shown:?}");
        for pair in shown.windows(2) {
            assert!(pair[1].0 <= pair[0].1, "{how}: a gap in {shown:?}");
        }
        assert_eq!(shown.last().unwrap().1, height, "{how}: {shown:?}");
        assert!(rig.read(|s| s.views.timelines[&DESIGN].at_end()), "{how}");
        assert_eq!(offered(&mut rig), Some(Direction::Up), "{how}");
    }
}
