//! Returning to a conversation with unread messages.
use super::*;
use core::prelude::v1::test;

#[test]
fn returning_with_unread_messages_draws_the_new_line_above_the_oldest() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "theo", "Unread one")));
    rig.push(Update::Insert(row(26, "theo", "Unread two")));
    rig.paint();
    assert_eq!(rig.read(position), (3, px(9.), Some(2024), 2));
    rig.go(GENERAL);
    let (_, _, first, count) = rig.read(position);
    assert_eq!((first, count), (None, 2));
    rig.go(DESIGN);
    // The reader left above the run, so they keep their place.
    assert_eq!(rig.read(position), (3, px(9.), Some(2024), 2));
    // Returning never speaks a summary.
    assert_eq!(rig.spoken_after_batch(), "");
    // Scrolling down reads the run. The line stays until the reader leaves.
    rig.scroll_to_end();
    assert_eq!(rig.read(position), (26, px(0.), Some(2024), 0));
    assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2024.new");
    rig.go(GENERAL);
    rig.go(DESIGN);
    assert_eq!(rig.read(position).2, None);
    assert!(rig.new_line().is_none());
}

#[test]
fn returning_to_a_conversation_left_at_the_bottom_keeps_unseen_arrivals_unread() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    rig.go(GENERAL);
    rig.arrivals(25..=44);
    assert_eq!(rig.read(position).3, 20);
    rig.go(DESIGN);
    // The New line lands near the top below a line of the previous message,
    // with newer messages below it.
    rig.lands_with_context(24);
    assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2024.new");
    let unread = rig.unread();
    assert!(!unread.is_empty() && unread.len() < 20, "{unread:?}");
    assert_eq!(unread, (45 - unread.len() as i64..45).collect::<Vec<_>>());
    assert_eq!(rig.read(position).2, Some(2024));
    assert_eq!(rig.spoken_after_batch(), "");
    // The control points down, and moving down reads the rest.
    let label = rig.latest_label().unwrap();
    assert!(label.ends_with("Jump to new messages"), "{label}");
    for _ in 0..10 {
        if rig.unread().is_empty() {
            break;
        }
        let before = rig.top().item_ix;
        rig.jump();
        assert!(rig.top().item_ix > before);
    }
    assert!(rig.unread().is_empty());
}
