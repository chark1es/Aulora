//! Focus when the control or a row goes away, and the list keys on a
//! focused message.
use super::*;
use core::prelude::v1::test;
use jump::skipped_above;

#[test]
fn focus_moves_to_the_composer_when_access_is_denied_on_the_control() {
    let mut rig = skipped_above("End");
    rig.press("shift-tab");
    assert_eq!(rig.focused().0, "latest");
    rig.push(Update::Denied);
    rig.paint();
    assert!(rig.latest_label().is_none());
    assert_eq!(rig.focused().0, "composer");
    rig.press("tab");
    assert_eq!(rig.focused().1, "Add to message");
}

#[test]
fn focus_moves_to_the_composer_when_a_snapshot_drops_the_focused_row() {
    let mut rig = skipped_above("End");
    rig.press("shift-tab");
    rig.press("enter");
    assert_eq!(rig.focused().0, "row.2024");
    // The server no longer has the row the keyboard jump focused.
    let mut snapshot = history();
    snapshot.extend((30..=44).map(|n| row(n, "theo", "Arrived while away")));
    rig.push(Update::Reset(snapshot));
    rig.paint();
    assert_eq!(rig.focused().0, "composer");
    rig.press("tab");
    assert_eq!(rig.focused().1, "Add to message");
}

#[test]
fn home_end_and_page_keys_move_through_the_timeline() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    let first = ListOffset::default();
    // In the composer the keys move the caret, and focus stays there.
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.input.update(cx, |f, cx| f.restore("Draft".into(), cx))
    });
    let top = rig.top();
    for key in ["home", "end", "pageup", "pagedown"] {
        rig.press(key);
        assert_eq!(rig.focused().0, "composer", "{key}");
    }
    assert_eq!(rig.top(), top);
    // On a message they move through the loaded messages.
    rig.press("shift-tab");
    while !rig.focused().0.starts_with("row.") {
        rig.press("shift-tab");
    }
    rig.press("home");
    rig.paint();
    assert_eq!(rig.focused().0, "row.2000");
    assert_eq!(rig.top(), first);
    rig.press("pagedown");
    rig.paint();
    let (id, _) = rig.focused();
    let index: usize = id["row.".len()..].parse::<usize>().unwrap() - 2000;
    assert!(index > 0 && rig.top().item_ix > 0, "{id} {:?}", rig.top());
    // The focused message starts in view.
    assert!(rig.top_gap(index) >= px(0.));
    rig.press("pageup");
    rig.paint();
    assert_eq!((rig.focused().0.as_str(), rig.top()), ("row.2000", first));
    rig.press("end");
    rig.paint();
    assert_eq!(rig.focused().0, "row.2023");
    assert_eq!(rig.top().item_ix, 24);
}

/// Focuses the newest message, after the jump control's setup.
fn on_last_message(how: &str) -> Rig {
    let mut rig = skipped_above(how);
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        w.focus(&s.views.timelines[&DESIGN].rows.last().unwrap().focus, cx)
    });
    rig.paint();
    assert_eq!(rig.focused().0, "row.2043");
    rig
}

/// Tab from the focused message to one of its own actions.
fn focus_action(rig: &mut Rig, name: &str) -> String {
    let row = rig.focused().0;
    let id = format!("{row}.{name}");
    for _ in 0..6 {
        rig.press("tab");
        if rig.focused().0 == id {
            return id;
        }
    }
    panic!("{id} not reached, at {:?}", rig.focused());
}

#[test]
fn focus_moves_to_the_composer_when_access_is_denied_on_a_message_action() {
    let mut rig = on_last_message("End");
    assert_eq!(focus_action(&mut rig, "React"), "row.2043.React");
    rig.push(Update::Denied);
    rig.paint();
    assert_eq!(rig.focused().0, "composer");
    rig.press("tab");
    assert_eq!(rig.focused().1, "Add to message");
}

#[test]
fn focus_moves_to_the_composer_when_a_snapshot_drops_the_focused_action() {
    let mut rig = on_last_message("End");
    assert_eq!(focus_action(&mut rig, "React"), "row.2043.React");
    // The server no longer has the newest row.
    let mut snapshot = history();
    snapshot.extend((25..=43).map(|n| row(n, "theo", "Arrived while away")));
    rig.push(Update::Reset(snapshot));
    rig.paint();
    assert_eq!(rig.focused().0, "composer");
    rig.press("tab");
    assert_eq!(rig.focused().1, "Add to message");
}

/// The focused node's ID and the general status region's text, as of the
/// last frame.
fn status(rig: &mut Rig) -> (String, String) {
    let tree = crate::tests::tree(&mut rig.cx);
    let focus = &tree["nodes"][tree["gpui_focus"].as_str().unwrap()]["aria"]["tooltip"];
    let label = crate::tests::reader::live_label(&tree, None);
    (focus.as_str().unwrap_or_default().into(), label.into())
}

/// Denies access, then returns the focus and status region of the frame
/// that moves focus and of the frame after it.
fn denial_frames(rig: &mut Rig) -> [(String, String); 2] {
    rig.push(Update::Denied);
    rig.cx.run_until_parked();
    let first = status(rig);
    rig.cx.update(|w, cx| w.simulate_next_frame(cx));
    rig.cx.run_until_parked();
    [first, status(rig)]
}

const NO_ACCESS: &str = "You don’t have access to this channel";

#[test]
fn denial_on_the_control_speaks_after_focus_lands() {
    let mut rig = skipped_above("End");
    rig.press("shift-tab");
    assert_eq!(rig.focused().0, "latest");
    // The status region stays empty in the update that moves focus, so the
    // screen reader announces the composer and then the denial.
    assert_eq!(
        denial_frames(&mut rig),
        [
            ("composer".into(), String::new()),
            ("composer".into(), NO_ACCESS.into())
        ]
    );
}

#[test]
fn denial_on_a_message_speaks_after_focus_lands() {
    let mut rig = on_last_message("End");
    assert_eq!(
        denial_frames(&mut rig),
        [
            ("composer".into(), String::new()),
            ("composer".into(), NO_ACCESS.into())
        ]
    );
    // Without a focus move, the denial is spoken in its own frame.
    let mut rig = skipped_above("End");
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        w.focus(&s.editor(DESIGN).focus_handle(cx), cx)
    });
    rig.paint();
    assert_eq!(
        denial_frames(&mut rig)[0],
        ("composer".into(), NO_ACCESS.into())
    );
}

fn active_tab(rig: &mut Rig) -> Tab {
    rig.read(|s| s.workspace.current().active())
}

#[test]
fn ctrl_page_keys_on_a_message_switch_tabs() {
    let mut rig = on_last_message("End");
    let (tab, top) = (active_tab(&mut rig), rig.top());
    rig.press("ctrl-pageup");
    rig.paint();
    assert_eq!(rig.top(), top);
    if !cfg!(target_os = "macos") {
        assert_ne!(active_tab(&mut rig), tab);
    }
}

#[test]
fn shifted_list_keys_on_a_message_leave_focus_where_it_was() {
    let mut rig = on_last_message("End");
    rig.press("home");
    rig.paint();
    assert_eq!(rig.focused().0, "row.2000");
    let top = rig.top();
    for key in ["shift-end", "shift-pagedown", "shift-down", "alt-end"] {
        rig.press(key);
        rig.paint();
        assert_eq!(
            (rig.focused().0.as_str(), rig.top()),
            ("row.2000", top),
            "{key}"
        );
    }
}

/// GPUI 0.3.0 draws a dirty window before it dispatches a key, so each
/// row's handler normally sees the current rows. The handler still finds
/// its row by focus handle, so a key from a row a snapshot removed, or one
/// that moved, never indexes past the rows or onto another message.
#[test]
fn row_keys_find_their_row_by_its_focus_handle() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    let row = |rig: &mut Rig, index: usize| {
        rig.read(|s| s.views.timelines[&DESIGN].rows[index].focus.clone())
    };
    let (removed, moved) = (row(&mut rig, 23), row(&mut rig, 19));
    rig.shell
        .update_in(&mut rig.cx, |_, w, cx| w.focus(&moved, cx));
    rig.paint();
    assert_eq!(rig.focused().0, "row.2019");
    // The snapshot drops the newest four rows and the oldest five.
    rig.push(Update::Reset(history()[5..20].to_vec()));
    let os = rig.cx.read(|cx| cx.platform_info().os);
    let up = Keystroke::parse_with_os("up", os).unwrap();
    let key = |rig: &mut Rig, row: &FocusHandle| {
        rig.shell.update_in(&mut rig.cx, |s, w, cx| {
            s.row_key(DESIGN, row, 23, &up, w, cx)
        })
    };
    assert!(!key(&mut rig, &removed));
    assert!(key(&mut rig, &moved));
    rig.paint();
    assert_eq!(rig.focused().0, "row.2018");
}
