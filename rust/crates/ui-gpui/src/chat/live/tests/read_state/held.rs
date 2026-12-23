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
    show_palette(&mut rig);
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
    show_palette(&mut rig);
    rig.paint();
    rig.press("escape");
    rig.paint();
    rig.paint();
    assert_eq!(rig.unread(), [20, 22, 24]);
}

/// An Alt press whose release is lost, a press at `next`, and a release
/// over the row.
fn lost_release_then_press(menu: bool) -> Vec<i64> {
    let mut rig = at_end();
    let text = rig.text_of(20);
    let alt = Modifiers::alt();
    rig.cx.simulate_mouse_down(text, MouseButton::Left, alt);
    let next = if menu {
        rig.shell.update_in(&mut rig.cx, |s, w, cx| {
            s.open_menu(Menu::Servers, None, w, cx)
        });
        rig.paint();
        // The panel's padding.
        rig.cx.debug_bounds("menu").unwrap().origin + point(px(2.), px(2.))
    } else {
        // The split divider, between the panes.
        let x = rig
            .cx
            .update(|w, cx| rig.shell.read(cx).pane_width(CHAT, w));
        point(px(t::RAIL_WIDTH + x), px(400.))
    };
    rig.cx
        .simulate_mouse_down(next, MouseButton::Left, Modifiers::default());
    rig.paint();
    rig.cx.simulate_mouse_up(text, MouseButton::Left, alt);
    rig.paint();
    rig.unread()
}

#[test]
fn a_press_on_an_occluding_element_ends_a_lost_alt_press() {
    assert_eq!(lost_release_then_press(false), [0_i64; 0], "divider");
    assert_eq!(lost_release_then_press(true), [0_i64; 0], "menu panel");
}

/// More than a view of arrivals, polled in the update that runs `first`.
fn burst_after(rig: &mut Rig, first: fn(&mut Shell, &mut Window, &mut Context<Shell>)) {
    let script = &mut rig.script;
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        first(s, w, cx);
        for seq in 25..=44 {
            script.push(Update::Insert(row(seq, "theo", "Behind the palette")));
        }
        s.poll_live(cx);
    });
}

fn open_palette(s: &mut Shell, w: &mut Window, cx: &mut Context<Shell>) {
    s.palette(false, w, cx)
}

/// Opens the palette without its shortcut, which differs by platform.
fn show_palette(rig: &mut Rig) {
    rig.shell.update_in(&mut rig.cx, open_palette);
    assert!(rig.read(|s| s.covered()));
}

/// Whether the first arrival is still on screen.
fn first_arrival_in_view(rig: &mut Rig) -> bool {
    let index = rig.index(25);
    rig.read(|s| {
        let list = &s.views.timelines[&DESIGN].list;
        let view = list.viewport_bounds();
        list.bounds_for_item(index)
            .is_some_and(|row| row.top() >= view.top() && row.top() < view.bottom())
    })
}

#[test]
fn a_burst_polled_as_the_palette_opens_is_held() {
    let mut rig = at_end();
    burst_after(&mut rig, open_palette);
    rig.paint();
    rig.paint();
    assert!(first_arrival_in_view(&mut rig), "behind the palette");
    assert_eq!(rig.unread().len(), 20);
    rig.press("escape");
    rig.paint();
    rig.paint();
    assert!(first_arrival_in_view(&mut rig), "after closing");
}

#[test]
fn a_burst_polled_as_the_palette_closes_arrives_in_a_readable_view() {
    let mut rig = at_end();
    show_palette(&mut rig);
    rig.paint();
    burst_after(&mut rig, |s, w, cx| s.dismiss(w, cx));
    assert_eq!(rig.spoken_after_batch(), "20 new messages");
}

#[test]
fn closing_the_palette_keeps_what_it_held_on_screen() {
    let mut rig = at_end();
    show_palette(&mut rig);
    // Few enough to fit under the hold, so the view still follows.
    for seq in 25..=27 {
        rig.push(Update::Insert(row(seq, "theo", "Behind the palette")));
    }
    rig.paint();
    let script = &mut rig.script;
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.dismiss(w, cx);
        for seq in 28..=44 {
            script.push(Update::Insert(row(seq, "theo", "As it closed")));
        }
        s.poll_live(cx);
    });
    rig.paint();
    rig.paint();
    assert!(first_arrival_in_view(&mut rig));
}

/// With a mark, painting never reads the held arrival, so only the next
/// frame can release the hold, even when no frame saw the palette.
#[test]
fn a_palette_closed_before_any_frame_still_releases_the_hold() {
    let mut rig = at_end();
    rig.mark(20);
    let script = &mut rig.script;
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.palette(false, w, cx);
        script.push(Update::Insert(row(25, "theo", "While it was open")));
        s.poll_live(cx);
        s.dismiss(w, cx);
    });
    rig.paint();
    rig.paint();
    for seq in 26..=44 {
        rig.push(Update::Insert(row(seq, "theo", "Followed")));
    }
    rig.paint();
    rig.paint();
    assert!(rig.read(|s| s.views.timelines[&DESIGN].at_end()));
}
