//! Read-state rules from the 18 and 19 December design audits: the New line
//! on return, the signed-in author's own posts, announcement scope, tall
//! final rows, posting as catching up, separator semantics, window focus,
//! the painted-share reading rule and the jump control's direction.
use super::reading::{history, position};
use super::*;
use core::prelude::v1::test;

impl Rig {
    /// Scrolls the unfocused window until `visible` of the body of the row
    /// at `seq` shows above the viewport's bottom edge, then restores focus
    /// and paints. Returns the height of the row above its body.
    pub(super) fn show_body(&mut self, seq: i64, visible: Pixels) -> Pixels {
        self.focus_window(false);
        let index = self.read(|s| s.live.as_ref().unwrap().index_of(seq).unwrap());
        let row_top = |s: &Shell| s.views.timelines[&DESIGN].list.bounds_for_item(index);
        // Only rows that start inside the viewport paint, so scroll down
        // until this one does. Nothing is read without window focus.
        BODIES.with_borrow_mut(|b| b.remove(&seq));
        self.paint();
        for _ in 0..40 {
            if BODIES.with_borrow(|b| b.contains_key(&seq)) {
                break;
            }
            self.nudge(|list| list.viewport_bounds().size.height * 0.5);
        }
        let (body, mask) = BODIES.with_borrow(|b| b[&seq]);
        self.nudge(|_| body.top() - (mask.bottom() - visible));
        let (body, mask) = BODIES.with_borrow(|b| b[&seq]);
        assert_eq!(mask.bottom() - body.top(), visible);
        let header = body.top() - self.read(row_top).unwrap().top();
        self.focus_window(true);
        self.paint();
        header
    }

    /// Scrolls the content up by a distance in pixels and paints. Unlike
    /// `scroll_by`, this also works from GPUI's end-of-list anchor.
    fn nudge(&mut self, distance: impl FnOnce(&ListState) -> Pixels) {
        self.shell.update(&mut self.cx, |s, cx| {
            let list = &s.views.timelines[&DESIGN].list;
            let offset = list.scroll_px_offset_for_scrollbar().y;
            list.set_offset_from_scrollbar(point(px(0.), offset - distance(list)));
            cx.notify();
        });
        self.paint();
    }

    pub(super) fn unread(&mut self) -> Vec<i64> {
        self.read(|s| s.reading().unwrap().unread.keys().copied().collect())
    }

    fn arrivals(&mut self, seqs: std::ops::RangeInclusive<i64>) {
        for seq in seqs {
            self.push(Update::Insert(row(seq, "theo", "Arrived while away")));
        }
    }

    fn latest_label(&mut self) -> Option<String> {
        self.cx.update(|w, cx| w.draw(cx).clear(cx));
        let tree = crate::tests::tree(&mut self.cx);
        tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .find(|n| n["aria"]["tooltip"] == "latest")
            .map(|n| n["aria"]["label"].as_str().unwrap().to_owned())
    }

    fn label(&mut self, id: &str) -> String {
        self.cx.update(|w, cx| w.draw(cx).clear(cx));
        let tree = crate::tests::tree(&mut self.cx);
        tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .find(|n| n["aria"]["tooltip"] == id)
            .map(|n| n["aria"]["label"].as_str().unwrap().to_owned())
            .unwrap_or_else(|| panic!("no node {id}"))
    }

    fn top(&mut self) -> ListOffset {
        self.read(|s| s.views.timelines[&DESIGN].list.logical_scroll_top())
    }

    fn go(&mut self, route: Tab) {
        self.shell
            .update_in(&mut self.cx, |s, w, cx| s.navigate(route, w, cx));
        self.paint();
    }

    pub(super) fn scroll_to_end(&mut self) {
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

    pub(super) fn new_line(&mut self) -> Option<serde_json::Value> {
        self.cx.update(|w, cx| w.draw(cx).clear(cx));
        let tree = crate::tests::tree(&mut self.cx);
        let mut lines = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter(|n| {
                n["aria"]["tooltip"]
                    .as_str()
                    .is_some_and(|id| id.ends_with(".new"))
            })
            .map(|n| n["aria"].clone());
        let line = lines.next();
        assert!(lines.next().is_none(), "one New line at most");
        line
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
fn own_posts_from_another_device_are_never_unread_and_catch_up_the_reader() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "mira", "Sent from my phone")));
    rig.paint();
    assert_eq!(rig.read(position), (3, px(9.), None, 0));
    rig.shell
        .update(&mut rig.cx, |s, cx| assert!(s.latest(DESIGN, cx).is_none()));
    assert!(rig.new_line().is_none());
    assert_eq!(rig.spoken_after_batch(), "");
    rig.push(Update::Insert(row(26, "theo", "Reply")));
    rig.push(Update::Insert(row(27, "theo", "Another")));
    assert_eq!(rig.read(position), (3, px(9.), Some(2025), 2));
    rig.push(Update::Insert(row(28, "mira", "Answered on my phone")));
    assert_eq!(rig.read(position), (3, px(9.), None, 0));
    assert_eq!(rig.spoken_after_batch(), "2 new messages");
    // A later run from others starts a new line after the post.
    rig.push(Update::Insert(row(29, "theo", "Later")));
    assert_eq!(rig.read(position), (3, px(9.), Some(2028), 1));
}

#[test]
fn snapshot_with_an_own_post_reads_only_the_rows_before_it() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    let mut snapshot = history();
    snapshot.extend([
        row(25, "theo", "Before my post"),
        row(26, "mira", "My other device"),
        row(27, "theo", "After my post"),
    ]);
    rig.push(Update::Reset(snapshot));
    rig.paint();
    assert_eq!(rig.read(position), (3, px(9.), Some(2026), 1));
    assert_eq!(rig.spoken_after_batch(), "2 new messages");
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

#[test]
fn sending_reads_earlier_messages_and_clears_the_new_line() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.push(Update::Online(true));
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "theo", "Question")));
    rig.push(Update::Insert(row(26, "theo", "Follow-up")));
    assert_eq!(rig.read(position), (3, px(9.), Some(2024), 2));
    rig.send("Answer");
    rig.sent().unwrap();
    let (_, _, first, count) = rig.read(position);
    assert_eq!((first, count), (None, 0));
    rig.shell
        .update(&mut rig.cx, |s, cx| assert!(s.latest(DESIGN, cx).is_none()));
    assert!(rig.new_line().is_none());
    // Announcements describe arrivals, so the pending batch still speaks.
    assert_eq!(rig.spoken_after_batch(), "2 new messages");
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(27, "theo", "After the answer")));
    assert_eq!(rig.read(position), (3, px(9.), Some(2027), 1));
}

#[test]
fn new_line_is_a_named_separator_without_actions() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    assert!(rig.new_line().is_none());
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "theo", "Unread")));
    rig.scroll_to_end();
    let line = rig.new_line().unwrap();
    assert_eq!(line["tooltip"], "row.2024.new");
    assert_eq!(line["role"], "Splitter");
    assert_eq!(line["label"], "New messages");
    assert!(line["on_action"].is_null() && line["numeric_value"].is_null());
}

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
fn returning_to_a_conversation_left_at_the_bottom_keeps_unseen_arrivals_unread() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    rig.go(GENERAL);
    rig.arrivals(25..=44);
    assert_eq!(rig.read(position).3, 20);
    rig.go(DESIGN);
    // The New line lands at the top, with newer messages below it.
    assert_eq!(
        rig.top(),
        ListOffset {
            item_ix: 24,
            offset_in_item: px(0.)
        }
    );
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
        rig.shell.update(&mut rig.cx, |s, cx| {
            s.jump(DESIGN);
            cx.notify();
        });
        rig.paint();
        assert!(rig.top().item_ix > before);
    }
    assert!(rig.unread().is_empty());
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
    // Following stopped before the first unseen arrival left the top.
    assert_eq!(
        rig.top(),
        ListOffset {
            item_ix: 24,
            offset_in_item: px(0.)
        }
    );
    assert_eq!(rig.read(position).3, 20);
    rig.focus_window(true);
    rig.paint();
    assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2024.new");
    let unread = rig.unread();
    assert!(!unread.is_empty() && unread.len() < 20, "{unread:?}");
    assert_eq!(*unread.last().unwrap(), 44);
    // Jump to new messages moves down, never up.
    let before = rig.top().item_ix;
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.jump(DESIGN);
        cx.notify();
    });
    rig.paint();
    assert!(rig.top().item_ix > before);
    assert!(rig.unread().len() < unread.len());
}

#[test]
fn scrolling_to_the_bottom_reads_only_painted_rows() {
    type Scroll = fn(&ListState);
    let scrolls: [(&str, Scroll); 2] = [
        ("End", |list| list.scroll_to_end()),
        ("wheel", |list| list.scroll_by(px(100_000.))),
    ];
    for (how, scroll) in scrolls {
        let mut rig = Rig::new();
        rig.push(Update::Reset(history()));
        rig.scroll(DESIGN, 3);
        rig.arrivals(25..=44);
        assert_eq!(rig.read(position), (3, px(9.), Some(2024), 20));
        rig.shell.update(&mut rig.cx, |s, cx| {
            scroll(&s.views.timelines[&DESIGN].list);
            cx.notify();
        });
        rig.paint();
        rig.paint();
        // The rows skipped on the way stay unread under the New line.
        let unread = rig.unread();
        assert!(!unread.is_empty() && unread.len() < 20, "{how}: {unread:?}");
        assert_eq!(unread, (25..25 + unread.len() as i64).collect::<Vec<_>>());
        assert_eq!(rig.read(position).2, Some(2024));
        // Nothing unread is below, so the downward control is not offered.
        assert!(rig.latest_label().is_none(), "{how}");
        let before = rig.top();
        rig.shell.update(&mut rig.cx, |s, _| s.jump(DESIGN));
        rig.paint();
        assert_eq!(rig.top(), before);
    }
}

#[test]
fn jump_goes_to_the_oldest_unread_row_and_reads_only_painted_rows() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=44);
    let label = rig.latest_label().unwrap();
    assert_eq!(label, "20 new messages. Jump to new messages");
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.jump(DESIGN);
        cx.notify();
    });
    rig.paint();
    assert_eq!(
        rig.top(),
        ListOffset {
            item_ix: 24,
            offset_in_item: px(0.)
        }
    );
    assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2024.new");
    let mut unread = rig.unread();
    assert!(!unread.is_empty() && unread.len() < 20, "{unread:?}");
    assert_eq!(unread, (45 - unread.len() as i64..45).collect::<Vec<_>>());
    // Each press continues down from the oldest row still unread.
    for _ in 0..10 {
        if unread.is_empty() {
            break;
        }
        let index = rig.read(|s| s.live.as_ref().unwrap().index_of(unread[0]).unwrap());
        rig.shell.update(&mut rig.cx, |s, cx| {
            s.jump(DESIGN);
            cx.notify();
        });
        // The row lands at the top, or the list ends with it in view.
        let top = rig.top();
        assert!(
            top == ListOffset {
                item_ix: index,
                offset_in_item: px(0.)
            } || top.item_ix == 44
        );
        rig.paint();
        let next = rig.unread();
        assert!(next.len() < unread.len());
        unread = next;
    }
    assert!(unread.is_empty());
    assert!(rig.latest_label().is_none());
    assert_eq!(rig.read(position).2, Some(2024));
}

#[test]
fn tall_row_with_only_its_first_line_visible_is_not_read() {
    let mut rig = Rig::new();
    rig.cx.simulate_resize(size(px(1440.), px(480.)));
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 14);
    let long = "Long paste with every trail note in one message. ".repeat(70);
    rig.push(Update::Insert(row(25, "theo", long.trim_end())));
    assert_eq!(rig.read(position).3, 1);
    rig.show_body(25, px(t::COPY_LINE));
    assert_eq!(rig.read(position).3, 1);
    // Half the viewport of the body is enough.
    let half = rig.read(|s| {
        s.views.timelines[&DESIGN]
            .list
            .viewport_bounds()
            .size
            .height
    }) * 0.5;
    rig.show_body(25, half - px(1.));
    assert_eq!(rig.read(position).3, 1);
    rig.show_body(25, half);
    assert_eq!(rig.read(position).3, 0);
}

#[test]
fn late_events_before_an_acknowledged_send_are_read() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.push(Update::Online(true));
    rig.send("Posted at thirty");
    let (id, _) = rig.sent().unwrap();
    rig.scroll(DESIGN, 3);
    rig.push(Update::Acknowledged(id.clone(), 30));
    // Events 25 to 29 were committed before the send but arrive after it.
    rig.arrivals(25..=29);
    assert_eq!(rig.read(position), (3, px(9.), None, 0));
    assert!(rig.new_line().is_none());
    rig.confirm(30, id, "Posted at thirty");
    assert_eq!(rig.read(position), (3, px(9.), None, 0));
    assert_eq!(rig.read(|s| s.messages.len()), 30);
    rig.push(Update::Insert(row(31, "theo", "After the post")));
    assert_eq!(rig.read(position), (3, px(9.), Some(2030), 1));
}

#[test]
fn echo_matching_a_pending_draft_reads_everything_before_it() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.send("Queued while offline");
    let (id, _) = rig.sent().unwrap();
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=29);
    assert_eq!(rig.read(position), (3, px(9.), Some(2025), 5));
    // No Ack: the echo reconciles the pending row at 30.
    rig.confirm(30, id, "Queued while offline");
    assert_eq!(rig.state(29).0, Delivery::Sent);
    assert_eq!(rig.read(position), (3, px(9.), None, 0));
    // A snapshot repeating the post changes nothing.
    let mut snapshot = history();
    snapshot.extend((25..=29).map(|n| row(n, "theo", "Arrived while away")));
    snapshot.push(row(30, "mira", "Queued while offline"));
    rig.push(Update::Reset(snapshot));
    assert_eq!(rig.read(position), (3, px(9.), None, 0));
}

#[test]
fn cancelled_batch_timer_never_speaks_for_a_later_batch() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    let spoken = |rig: &mut Rig| rig.read(|s| s.live.as_ref().unwrap().arrivals.spoken.clone());
    let advance = |rig: &mut Rig, ms: u64| {
        rig.cx.executor().advance_clock(Duration::from_millis(ms));
        rig.cx.run_until_parked();
    };
    rig.cx.run_until_parked();
    rig.push(Update::Insert(row(25, "theo", "Cancelled")));
    advance(&mut rig, 400);
    // Leaving cancels the batch. Returning starts none.
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.navigate(GENERAL, w, cx));
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.navigate(DESIGN, w, cx));
    advance(&mut rig, 500);
    rig.push(Update::Insert(row(26, "theo", "At 0.9 seconds")));
    // The cancelled timer's second passes without speaking.
    advance(&mut rig, 999);
    assert_eq!(spoken(&mut rig), "");
    advance(&mut rig, 1);
    assert_eq!(spoken(&mut rig), "1 new message");
    // The next batch starts with its first arrival, a full second later.
    rig.push(Update::Insert(row(27, "theo", "At 1.9 seconds")));
    advance(&mut rig, 999);
    assert_eq!(spoken(&mut rig), "");
    advance(&mut rig, 1);
    assert_eq!(spoken(&mut rig), "1 new message");
}

#[test]
fn nothing_is_announced_while_the_window_is_unfocused() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    rig.focus_window(false);
    rig.push(Update::Insert(row(25, "theo", "In another app")));
    assert_eq!(rig.spoken_after_batch(), "");
    rig.focus_window(true);
    rig.paint();
    // A pending batch is dropped when focus leaves.
    rig.push(Update::Insert(row(
        26,
        "theo",
        "Just before switching apps",
    )));
    rig.focus_window(false);
    assert_eq!(rig.spoken_after_batch(), "");
    rig.focus_window(true);
    rig.push(Update::Insert(row(27, "theo", "Back in Aulora")));
    assert_eq!(rig.spoken_after_batch(), "1 new message");
}

#[test]
fn first_unseen_row_name_starts_with_new_messages() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "theo", "First unseen")));
    rig.push(Update::Insert(row(26, "theo", "Second unseen")));
    rig.scroll_to_end();
    assert_eq!(
        rig.label("row.2024"),
        "New messages. Theo Park. First unseen"
    );
    assert_eq!(rig.label("row.2025"), "Theo Park. Second unseen");
    // Focus speaks the row's name, so it carries the New line too.
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        w.focus(&s.views.timelines[&DESIGN].rows[24].focus, cx)
    });
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    let tree = crate::tests::tree(&mut rig.cx);
    let focused = &tree["nodes"][tree["gpui_focus"].as_str().unwrap()];
    assert_eq!(
        focused["aria"]["label"],
        "New messages. Theo Park. First unseen"
    );
    // Leaving removes the line and the prefix.
    rig.go(GENERAL);
    rig.go(DESIGN);
    assert_eq!(rig.label("row.2024"), "Theo Park. First unseen");
}

#[test]
fn sidebar_marks_the_live_conversation_unread_while_away() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    let item = |rig: &mut Rig| rig.label("design-review");
    assert_eq!(item(&mut rig), "design-review, call in progress");
    rig.go(GENERAL);
    rig.push(Update::Insert(row(25, "theo", "While away")));
    assert_eq!(item(&mut rig), "design-review, call in progress, unread");
    assert!(rig.read(|s| s.live_unread()));
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.call = false;
        cx.notify();
    });
    assert_eq!(item(&mut rig), "design-review, unread");
    // Reading the message clears it.
    rig.go(DESIGN);
    rig.scroll_to_end();
    assert_eq!(item(&mut rig), "design-review");
}

#[test]
fn new_line_role_description_is_macos_only() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "theo", "Unread")));
    rig.scroll_to_end();
    let line = rig.new_line().unwrap();
    assert_eq!(line["role"], "Splitter");
    assert_eq!(line["label"], "New messages");
    // VoiceOver needs the description. AT-SPI would turn any description
    // into an Extended role, and UIA already reports Separator.
    let expected = cfg!(target_os = "macos").then_some("separator");
    assert_eq!(line["role_description"].as_str(), expected);
}
