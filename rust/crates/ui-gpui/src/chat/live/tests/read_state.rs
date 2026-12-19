//! Read-state defects from the 18 December design audit: the New line on
//! return, the signed-in author's own posts, announcement scope and tall
//! final rows.
use super::reading::{history, position};
use super::*;
use core::prelude::v1::test;

impl Rig {
    fn go(&mut self, route: Tab) {
        self.shell
            .update_in(&mut self.cx, |s, w, cx| s.navigate(route, w, cx));
        self.paint();
    }

    fn scroll_to_end(&mut self) {
        self.shell.update(&mut self.cx, |s, cx| {
            s.views.timelines[&DESIGN].list.scroll_to_end();
            cx.notify();
        });
        self.paint();
        self.paint();
    }

    fn spoken_after_batch(&mut self) -> String {
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(Duration::from_secs(1));
        self.cx.run_until_parked();
        self.read(|s| s.live.as_ref().unwrap().arrivals.spoken.clone())
    }
}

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
    assert_eq!(rig.read(position), (3, px(9.), Some(2024), 2));
    // Scrolling down reads the run. The line stays until the reader leaves.
    rig.scroll_to_end();
    assert_eq!(rig.read(position), (26, px(0.), Some(2024), 0));
    rig.go(GENERAL);
    rig.go(DESIGN);
    assert_eq!(rig.read(position).2, None);
}

#[test]
fn own_posts_from_another_device_are_never_unread_or_announced() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "mira", "Sent from my phone")));
    rig.paint();
    assert_eq!(rig.read(position), (3, px(9.), None, 0));
    rig.shell
        .update(&mut rig.cx, |s, cx| assert!(s.latest(DESIGN, cx).is_none()));
    assert_eq!(rig.spoken_after_batch(), "");
    rig.push(Update::Insert(row(26, "theo", "Reply")));
    rig.push(Update::Insert(row(27, "mira", "Answered on my phone")));
    assert_eq!(rig.read(position), (3, px(9.), Some(2025), 1));
    assert_eq!(rig.spoken_after_batch(), "1 new message");
}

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
fn final_row_taller_than_the_viewport_pins_at_its_bottom_edge() {
    let mut rig = Rig::new();
    let mut rows = history();
    let long = "Long paste with every trail note in one message. ".repeat(70);
    rows[23].body = long.trim_end().into();
    rig.cx.simulate_resize(size(px(1440.), px(480.)));
    rig.push(Update::Reset(rows));
    rig.scroll(DESIGN, 23);
    rig.paint();
    let offset = rig.read(|s| {
        let list = &s.views.timelines[&DESIGN].list;
        let (row, viewport) = (list.bounds_for_item(23).unwrap(), list.viewport_bounds());
        assert!(row.size.height > viewport.size.height);
        row.size.height - viewport.size.height
    });
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
            item_ix: 23,
            offset_in_item: offset,
        });
        cx.notify();
    });
    rig.paint();
    rig.read(|s| {
        let list = &s.views.timelines[&DESIGN].list;
        let (row, viewport) = (list.bounds_for_item(23).unwrap(), list.viewport_bounds());
        assert_eq!(list.is_scrolled_to_end(), None);
        assert!(row.top() < viewport.top());
        assert_eq!(row.bottom(), viewport.bottom());
    });
    rig.push(Update::Insert(row(25, "theo", "Follow the tall row")));
    rig.paint();
    assert_eq!(rig.read(position), (25, px(0.), None, 0));
}
