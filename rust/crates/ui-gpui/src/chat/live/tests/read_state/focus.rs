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
