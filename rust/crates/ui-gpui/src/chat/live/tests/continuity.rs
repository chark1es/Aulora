use super::reading::{history, position};
use super::*;
use core::prelude::v1::test;

impl Rig {
    pub(super) fn scroll(&mut self, tab: Tab, item_ix: usize) {
        self.shell.update(&mut self.cx, |s, cx| {
            s.views.timelines[&tab].list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(9.),
            });
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    pub(super) fn announce_after_batch(&mut self, expected: &str) {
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
    rig.push(Update::Insert(row(25, "theo", "Other device")));
    rig.push(Update::Insert(row(26, "theo", "Here")));
    rig.shell.update(&mut rig.cx, |s, cx| {
        for tab in [DESIGN, other] {
            assert!(s.latest(tab, cx).is_some());
            assert_eq!(s.reading().unwrap().first, Some(s.messages[24].id));
        }
        assert_eq!(position(s), (3, px(9.), Some(2024), 2));
        s.views.timelines[&other].list.scroll_to_end();
        cx.notify();
    });
    rig.paint();
    rig.paint();
    rig.shell.update(&mut rig.cx, |s, cx| {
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
    rig.paint();
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        assert!(s.reading().unwrap().unread.is_empty());
        s.switch_server(0, w, cx);
        assert_eq!(position(s), (3, px(9.), Some(2024), 2));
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
    snapshot.extend([first, row(26, "theo", "Other device")]);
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
    rig.paint();
    // The rows painted at the top of the new history are read. The rest wait.
    let (item, offset, first, count) = rig.read(position);
    assert_eq!((item, offset, first), (0, px(0.), Some(2025)));
    assert!((1..24).contains(&count));
    let unread: Vec<_> = rig.read(|s| s.reading().unwrap().unread.keys().copied().collect());
    assert_eq!(unread, (124 - count as i64..124).collect::<Vec<_>>());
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
    rig.paint();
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
    rig.paint();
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
    rig.push(Update::Acknowledged(b.clone(), 26));
    assert_eq!(position_for_tail(&mut rig), ["B", "A"]);
    rig.scroll(DESIGN, 6);
    // C was committed before B at 26 but after both drafts were saved with
    // 24 as the head, so it stays unread until it paints.
    rig.push(Update::Insert(row(25, "theo", "C")));
    rig.confirm(26, b, "B");
    assert_eq!(position_for_tail(&mut rig), ["C", "B", "A"]);
    assert_eq!(rig.read(position), (6, px(9.), Some(2026), 1));
    rig.confirm(27, a, "A");
    rig.push(Update::Insert(row(28, "theo", "D")));
    assert_eq!(rig.read(position), (6, px(9.), Some(2026), 2));
    rig.announce_after_batch("2 new messages");
}

fn position_for_tail(rig: &mut Rig) -> Vec<String> {
    rig.read(|s| {
        s.messages[24..]
            .iter()
            .map(|m| m.body.to_string())
            .collect()
    })
}

#[test]
fn hidden_arrivals_keep_the_first_unseen_row_across_reconnect_until_leave() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.navigate(GENERAL, w, cx));
    let away = row(25, "theo", "While away");
    rig.push(Update::Insert(away.clone()));
    rig.paint();
    let mut snapshot = history();
    snapshot.extend([away, row(26, "theo", "While reconnecting")]);
    rig.push(Update::Reset(snapshot));
    rig.paint();
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.navigate(DESIGN, w, cx));
    rig.paint();
    assert_eq!(rig.read(position), (3, px(9.), Some(2024), 2));
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.navigate(GENERAL, w, cx));
    rig.paint();
    assert_eq!(rig.read(position).2, None);
}

#[test]
fn collapsed_pinned_duplicate_cannot_read_or_hold_the_divider() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.show_other(CHAT, w, cx);
        s.command(Command::Activate(DESIGN), w, cx);
    });
    rig.cx.simulate_resize(size(px(560.), px(900.)));
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "theo", "Hidden duplicate")));
    rig.paint();
    assert_eq!(rig.read(position), (3, px(9.), Some(2024), 1));
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.navigate(GENERAL, w, cx));
    rig.paint();
    assert_eq!(rig.read(position).2, None);
    assert_eq!(rig.read(position).3, 1);
}

#[test]
fn ack_before_disconnect_is_pruned_with_the_rest_of_history() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.send("Already committed");
    let (id, _) = rig.sent().unwrap();
    rig.push(Update::Acknowledged(id, 25));
    assert_eq!(rig.read(|s| s.live.as_ref().unwrap().entries[24].seq), 25);
    rig.push(Update::Online(false));
    rig.push(Update::Reset(
        (26..126).map(|seq| row(seq, "theo", "Later")).collect(),
    ));
    assert_eq!(rig.read(|s| s.messages.len()), 100);
    assert_eq!(rig.read(|s| s.messages[99].body.to_string()), "Later");
}

#[test]
fn history_check_outside_snapshot_places_restored_operation_before_newer_rows() {
    let mut rig = Rig::new();
    rig.send("Restored");
    let (id, _) = rig.sent().unwrap();
    rig.push(Update::Status(id.clone(), State::Checking));
    let snapshot: Vec<_> = (50..150).map(|seq| row(seq, "theo", "Later")).collect();
    rig.push(Update::Reset(snapshot.clone()));
    rig.push(Update::Acknowledged(id, 12));
    assert_eq!(
        rig.state(0),
        (Delivery::Sent, "Mira Solen. Restored".into())
    );
    assert_eq!(rig.read(|s| s.live.as_ref().unwrap().entries[0].seq), 12);
    rig.push(Update::Reset(snapshot));
    assert_eq!(rig.read(|s| s.messages.len()), 100);
}

#[test]
fn arrival_above_a_pending_backlog_is_revealed_and_read_when_painted() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    for n in 0..30 {
        rig.send(&format!("Waiting {n}"));
        let (id, _) = rig.sent().unwrap();
        if n % 2 == 0 {
            rig.push(Update::Status(id, State::Failed));
        }
    }
    rig.paint();
    assert_eq!(rig.read(position), (54, px(0.), None, 0));
    // Following stops with the arrival near the top, below a line of the
    // previous message and above the backlog, so it is read only once its
    // body paints. The jump control never points up.
    rig.push(Update::Insert(row(25, "theo", "Above the backlog")));
    let landed = |rig: &mut Rig| {
        let (top, _, first, count) = rig.read(position);
        assert_eq!((top, first, count), (23, None, 0));
    };
    landed(&mut rig);
    let watched = rig.read(|s| s.reading().unwrap().watch(25).is_some());
    assert!(watched);
    rig.paint();
    landed(&mut rig);
    rig.lands_with_context(24);
    rig.shell
        .update(&mut rig.cx, |s, cx| assert!(s.latest(DESIGN, cx).is_none()));
}

#[test]
fn one_pixel_of_last_row_or_its_body_does_not_pin_or_mark_read() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 14);
    rig.shell.update(&mut rig.cx, |s, cx| {
        let list = &s.views.timelines[&DESIGN].list;
        let last = list.bounds_for_item(23).unwrap();
        let offset = px(9.) + last.top() - list.viewport_bounds().bottom() + px(1.);
        list.scroll_to(ListOffset {
            item_ix: 14,
            offset_in_item: offset,
        });
        cx.notify();
    });
    rig.paint();
    rig.read(|s| {
        let list = &s.views.timelines[&DESIGN].list;
        assert_eq!(
            list.viewport_bounds().bottom() - list.bounds_for_item(23).unwrap().top(),
            px(1.)
        );
    });
    let before = rig.read(position);
    rig.push(Update::Insert(row(25, "theo", "Stay put")));
    rig.paint();
    assert_eq!(rig.read(position), (before.0, before.1, Some(2024), 1));
    // The New line, author line and one pixel of the body: still unread.
    let header = rig.show_body(25, px(1.));
    assert!(header > px(0.));
    assert_eq!(rig.read(position).3, 1);
    // The whole body is read.
    rig.scroll_to_end();
    let (_, _, first, count) = rig.read(position);
    assert_eq!((first, count), (Some(2024), 0));
}

#[test]
fn a_burst_of_messages_is_drawn_in_one_frame() {
    let mut rig = Rig::new();
    rig.push(Update::Online(true));
    rig.push(Update::Reset(history()));
    rig.paint();
    // The most that the queue can hold for one turn, less a little.
    let burst = BATCH as i64 + 50;
    for seq in 0..burst {
        rig.script
            .push(Update::Insert(row(100 + seq, "theo", "Trail note")));
    }
    let before = rig.read(|s| (s.frames, s.messages.len()));
    let mut turns = vec![];
    for _ in 0..4 {
        rig.shell.update(&mut rig.cx, |s, cx| s.poll_live(cx));
        rig.cx.run_until_parked();
        let now = rig.read(|s| (s.frames, s.messages.len()));
        turns.push((now.0 - before.0, now.1 - before.1));
    }
    // A turn takes a bounded batch, however many messages wait, and draws at
    // most once for it. Nothing is lost or reordered.
    let batch = BATCH;
    assert_eq!(
        turns.iter().map(|turn| turn.1).collect::<Vec<_>>(),
        [batch, batch + 50, batch + 50, batch + 50]
    );
    for (turn, (frames, _)) in turns.iter().enumerate() {
        assert!(*frames <= turn + 1, "{turns:?}");
    }
    rig.read(|s| {
        let seqs: Vec<_> = s
            .live
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .map(|e| e.seq)
            .collect();
        assert!(seqs.is_sorted());
    });
}
