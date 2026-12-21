//! Reading needs OS window focus, and following holds the first unseen
//! arrival in view while the window is unfocused.
use super::*;
use core::prelude::v1::test;

#[test]
fn unfocused_window_keeps_arrivals_unread_until_focus_returns() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    rig.focus_window(false);
    rig.push(Update::Insert(row(25, "theo", "While in another app")));
    for _ in 0..3 {
        rig.paint();
    }
    // The view still follows, but nothing is read without window focus.
    assert_eq!(rig.read(position), (25, px(0.), Some(2024), 1));
    rig.focus_window(true);
    rig.paint();
    assert_eq!(rig.read(position), (25, px(0.), Some(2024), 0));
    // Rows that were never on screen stay unread when focus returns.
    rig.scroll(DESIGN, 3);
    rig.focus_window(false);
    rig.push(Update::Insert(row(26, "theo", "Below the viewport")));
    rig.focus_window(true);
    rig.paint();
    assert_eq!(rig.read(position), (3, px(9.), Some(2025), 1));
}

#[test]
fn refocus_after_a_burst_lands_on_the_new_line() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    rig.focus_window(false);
    for seq in 25..=44 {
        rig.push(Update::Insert(row(seq, "theo", "Burst while away")));
        rig.paint();
    }
    // Following stopped before the first unseen arrival left the top, with a
    // line of the previous message above it.
    rig.lands_with_context(24);
    assert_eq!(rig.read(position).3, 20);
    rig.focus_window(true);
    rig.paint();
    assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2024.new");
    let unread = rig.unread();
    assert!(!unread.is_empty() && unread.len() < 20, "{unread:?}");
    assert_eq!(*unread.last().unwrap(), 44);
    // Jump to new messages moves down, never up.
    let before = rig.top().item_ix;
    assert!(
        rig.latest_label()
            .unwrap()
            .ends_with(". Jump to new messages")
    );
    rig.jump();
    assert!(rig.top().item_ix > before);
    assert!(rig.unread().len() < unread.len());
}

#[test]
fn unfocused_hold_lands_on_an_arrival_above_pending_drafts() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    for n in 0..30 {
        rig.send(&format!("Waiting {n}"));
        rig.sent().unwrap();
    }
    rig.paint();
    assert_eq!(rig.read(position), (54, px(0.), None, 0));
    rig.focus_window(false);
    rig.push(Update::Insert(row(25, "theo", "Above the drafts")));
    rig.paint();
    // Nobody scrolled. The new row is above the view only because it was
    // inserted there, so following holds it near the top.
    rig.lands_with_context(24);
    assert_eq!(rig.unread(), [25]);
    rig.focus_window(true);
    rig.paint();
    assert!(rig.unread().is_empty());
    assert!(rig.latest_label().is_none());
}

#[test]
fn unfocused_scroll_past_the_hold_is_not_undone_by_the_next_arrival() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    rig.focus_window(false);
    for seq in 25..=44 {
        rig.push(Update::Insert(row(seq, "theo", "Burst while away")));
        rig.paint();
    }
    rig.lands_with_context(24);
    // Inactive windows still scroll under the pointer. The reader scrolls
    // to the end, past the held row, and the next arrival follows the end.
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.views.timelines[&DESIGN].list.scroll_by(px(100_000.));
        cx.notify();
    });
    rig.paint();
    let end = rig.top();
    assert!(end.item_ix > 24, "{end:?}");
    rig.push(Update::Insert(row(45, "theo", "After the scroll")));
    rig.paint();
    // GPUI's end anchor reports the row count as the top.
    assert_eq!(end.item_ix, 44);
    assert_eq!(
        rig.top(),
        ListOffset {
            item_ix: 45,
            offset_in_item: px(0.)
        }
    );
}
