use super::reading::{history, position};
use super::*;
use core::prelude::v1::test;

impl Rig {
    fn scroll(&mut self, tab: Tab, item_ix: usize) {
        self.shell.update(&mut self.cx, |s, cx| {
            s.views.timelines[&tab].list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(9.),
            });
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn announce_after_batch(&mut self, expected: &str) {
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(Duration::from_secs(1));
        self.cx.run_until_parked();
        self.cx.update(|w, cx| w.draw(cx).clear(cx));
        let tree = crate::tests::tree(&mut self.cx);
        assert_eq!(
            crate::tests::reader::live_label(&tree, Some("live-arrivals")),
            expected
        );
    }
}

#[test]
fn duplicate_views_share_read_position_until_the_last_leaves() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.show_other(CHAT, w, cx));
    let other = Tab(11);
    rig.scroll(DESIGN, 3);
    rig.scroll(other, 6);
    rig.push(Update::Insert(row(25, "mira", "Other device")));
    rig.push(Update::Insert(row(26, "theo", "Here")));
    rig.shell.update(&mut rig.cx, |s, cx| {
        for tab in [DESIGN, other] {
            assert!(s.latest(tab, cx).is_some());
            assert_eq!(s.reading().unwrap().first, Some(s.messages[24].id));
        }
        assert_eq!(position(s), (3, px(9.), Some(2024), 2));
        s.views.timelines[&other].list.scroll_to_end();
        s.poll_live(cx);
        assert!(s.latest(other, cx).is_none() && s.latest(DESIGN, cx).is_none());
        assert_eq!(position(s), (3, px(9.), Some(2024), 0));
    });
    rig.announce_after_batch("2 new messages");
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.command(Command::Activate(other), w, cx);
        s.navigate(GENERAL, w, cx);
        assert_eq!(position(s).2, Some(2024));
        s.command(Command::Activate(DESIGN), w, cx);
        s.navigate(GENERAL, w, cx);
        assert_eq!(position(s).2, None);
    });
}

#[test]
fn inactive_servers_and_hidden_tabs_cannot_read_the_visible_stream() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.visit(DESIGN, false, true, false, w, cx);
        s.command(Command::Activate(DESIGN), w, cx);
    });
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "theo", "Before switch")));
    assert_eq!(rig.read(position).3, 1);
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.switch_server(1, w, cx);
        s.navigate(DESIGN, w, cx);
    });
    rig.push(Update::Insert(row(26, "theo", "After switch")));
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        assert!(s.reading().unwrap().unread.is_empty());
        s.switch_server(0, w, cx);
        assert_eq!(position(s), (3, px(9.), None, 2));
    });
}

#[test]
fn overlapping_snapshot_keeps_anchor_focus_divider_and_pending_speech() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 6);
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        w.focus(&s.views.timelines[&DESIGN].rows[7].focus, cx)
    });
    let first = row(25, "theo", "Before reset");
    rig.push(Update::Insert(first.clone()));
    let mut snapshot = history().split_off(3);
    snapshot.extend([first, row(26, "mira", "Other device")]);
    rig.push(Update::Reset(snapshot.clone()));
    rig.push(Update::Reset(snapshot));
    rig.cx.run_until_parked();
    assert_eq!(rig.read(position), (3, px(9.), Some(2024), 2));
    rig.shell.update_in(&mut rig.cx, |s, w, _| {
        assert_eq!(s.messages[3].id, 2006);
        assert!(s.views.timelines[&DESIGN].rows[4].focus.is_focused(w));
    });
    rig.announce_after_batch("2 new messages");
}

#[test]
fn gap_replaces_missing_unread_rows_and_starts_at_available_history() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 4);
    rig.push(Update::Insert(row(25, "theo", "No longer available")));
    rig.push(Update::Reset(
        (100..124).map(|n| row(n, "theo", "New history")).collect(),
    ));
    rig.cx.run_until_parked();
    rig.shell.update(&mut rig.cx, |s, cx| s.poll_live(cx));
    assert_eq!(rig.read(position), (0, px(0.), Some(2025), 24));
    rig.announce_after_batch("24 new messages");
    rig.push(Update::Denied);
    assert!(rig.read(|s| {
        s.live
            .as_ref()
            .unwrap()
            .reads
            .values()
            .all(|r| r.unread.is_empty() && r.first.is_none())
    }));
    assert!(rig.read(|s| s.live.as_ref().unwrap().arrivals.spoken.is_empty()));
}

#[test]
fn resize_and_history_prepend_keep_the_same_message_and_pixel_offset() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history().split_off(4)));
    rig.scroll(DESIGN, 4);
    rig.push(Update::Insert(row(25, "theo", "First")));
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.resize(560., w, cx));
    rig.cx.run_until_parked();
    assert_eq!(rig.read(position), (4, px(9.), Some(2020), 1));
    let mut expanded = history();
    expanded.push(row(25, "theo", "First"));
    rig.push(Update::Reset(expanded));
    rig.cx.run_until_parked();
    assert_eq!(rig.read(position), (8, px(9.), Some(2020), 1));
    assert_eq!(rig.read(|s| s.messages[8].id), 2004);
    rig.announce_after_batch("1 new message");
}

#[test]
fn send_and_retry_reveal_the_queued_row_and_keep_focus_visible() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.push(Update::Online(true));
    rig.scroll(DESIGN, 2);
    rig.send("Failed A");
    let (first, _) = rig.sent().unwrap();
    assert_eq!(rig.read(position).0, 25);
    assert_eq!(rig.state(24).0, Delivery::Sending);
    rig.push(Update::Status(first.clone(), State::Failed));
    for n in 0..15 {
        rig.send(&format!("Queued {n}"));
        rig.sent().unwrap();
    }
    rig.scroll(DESIGN, 23);
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.retry(&first, DESIGN, w, cx);
        s.poll_live(cx);
    });
    rig.cx.run_until_parked();
    rig.shell.update_in(&mut rig.cx, |s, w, _| {
        assert_eq!(position(s).0, 40);
        let view = &s.views.timelines[&DESIGN];
        assert!(view.rows[39].focus.is_focused(w));
        assert_eq!(s.messages[39].body, "Failed A");
    });
    assert_eq!(rig.state(39).0, Delivery::Sending);
}

#[test]
fn keyboard_on_last_row_follows_arrivals_with_unmeasured_history() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.cx.run_until_parked();
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        w.focus(&s.views.timelines[&DESIGN].rows[22].focus, cx);
    });
    rig.cx.simulate_keystrokes("down");
    rig.cx.run_until_parked();
    rig.shell.update_in(&mut rig.cx, |s, w, _| {
        let view = &s.views.timelines[&DESIGN];
        assert!(view.rows[23].focus.is_focused(w));
        assert_eq!(view.list.is_scrolled_to_end(), None);
    });
    rig.push(Update::Insert(row(25, "theo", "Follow")));
    assert_eq!(rig.read(position), (25, px(0.), None, 0));
}

#[test]
fn visible_last_row_follows_even_after_focus_returns_to_composer() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 20);
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        assert!(s.input.focus_handle(cx).is_focused(w));
        let list = &s.views.timelines[&DESIGN].list;
        assert_eq!(list.is_scrolled_to_end(), None);
        assert_eq!(list.item_is_below_viewport(23), Some(false));
    });
    rig.push(Update::Insert(row(25, "theo", "Visible")));
    assert_eq!(rig.read(position), (25, px(0.), None, 0));
}

#[test]
fn confirmation_moves_across_local_rows_without_changing_read_anchor() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.send("A");
    let (a, _) = rig.sent().unwrap();
    rig.send("B");
    let (b, _) = rig.sent().unwrap();
    rig.push(Update::Acknowledged(b.clone()));
    rig.scroll(DESIGN, 6);
    rig.push(Update::Insert(row(25, "theo", "C")));
    rig.confirm(26, b, "B");
    assert_eq!(position_for_tail(&mut rig), ["C", "B", "A"]);
    assert_eq!(rig.read(position), (6, px(9.), Some(2026), 1));
    rig.confirm(27, a, "A");
    assert_eq!(rig.read(position), (6, px(9.), Some(2026), 1));
    rig.announce_after_batch("1 new message");
}

fn position_for_tail(rig: &mut Rig) -> Vec<String> {
    rig.read(|s| {
        s.messages[24..]
            .iter()
            .map(|m| m.body.to_string())
            .collect()
    })
}
