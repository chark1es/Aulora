use super::*;
use core::prelude::v1::test;

#[test]
fn retry_appends_after_success_on_both_clients() {
    let mut sender = Rig::new();
    let (cx, shell) = crate::tests::shell();
    let mut receiver = Rig::as_author("theo", cx, shell);
    sender.send("A");
    let (first, _) = sender.sent().unwrap();
    sender.push(Update::Status(first.clone(), State::Failed));
    sender.send("B");
    let (b, _) = sender.sent().unwrap();
    sender.confirm(1, b.clone(), "B");
    receiver.confirm(1, b.clone(), "B");
    sender.shell.update_in(&mut sender.cx, |s, w, cx| {
        s.retry(&first, DESIGN, w, cx);
        s.poll_live(cx);
    });
    let (retry, body) = sender.sent().unwrap();
    assert_ne!(first, retry);
    assert_eq!(sender.state(1).0, Delivery::Waiting);
    for rig in [&mut sender, &mut receiver] {
        rig.confirm(2, retry.clone(), &body);
        assert_eq!(rig.state(0).1, "Mira Solen. B");
        assert_eq!(rig.state(1).1, "Mira Solen. A");
        assert_eq!(
            rig.read(|s| s
                .live
                .as_ref()
                .unwrap()
                .entries
                .iter()
                .map(|e| e.id.clone())
                .collect::<Vec<_>>()),
            [b.clone(), retry.clone()]
        );
    }
}

pub(super) fn history() -> Vec<aulora_sync::Row> {
    (1..=24)
        .map(|n| {
            row(
                n,
                if n % 2 == 0 { "theo" } else { "mira" },
                HISTORY[n as usize % HISTORY.len()],
            )
        })
        .collect()
}

pub(super) fn position(shell: &Shell) -> (usize, Pixels, Option<usize>, usize) {
    let view = &shell.views.timelines[&DESIGN];
    let offset = view.list.logical_scroll_top();
    (
        offset.item_ix,
        offset.offset_in_item,
        shell.reading().unwrap().first,
        shell.reading().unwrap().unread.len(),
    )
}

/// Holds row 6 at a 13 px offset, then delivers 30 rows and a duplicate of
/// the last in a single poll.
fn burst_above_history(rig: &mut Rig) {
    rig.push(Update::Reset(history()));
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
            item_ix: 6,
            offset_in_item: px(13.),
        });
        cx.notify();
    });
    rig.cx.run_until_parked();
    for n in 25..=54 {
        rig.script.push(Update::Insert(row(n, "theo", "Arrived")));
    }
    rig.push(Update::Insert(row(54, "theo", "Arrived")));
    rig.cx.run_until_parked();
}

/// Jumps until the count clears. Only painted rows are read, and each jump
/// continues down from the oldest row still unread.
fn jump_through(rig: &mut Rig, mut top: usize) {
    for _ in 0..10 {
        rig.paint();
        if rig.read(position).3 == 0 {
            break;
        }
        rig.shell.update(&mut rig.cx, |s, cx| {
            s.jump(DESIGN);
            cx.notify();
        });
        let next = rig.read(position).0;
        assert!(next > top);
        top = next;
    }
}

#[test]
fn burst_keeps_anchor_and_focus_until_keyboard_jumps_through_it() {
    let mut rig = Rig::new();
    burst_above_history(&mut rig);
    assert_eq!(rig.read(position), (6, px(13.), Some(2024), 30));
    assert_eq!(rig.focused().0, "composer");
    rig.press("shift-tab");
    assert_eq!(rig.focused().0, "latest");
    rig.press("enter");
    // The jump puts the New line below a line of the previous message.
    assert_eq!(rig.read(position), (23, px(102.), Some(2024), 30));
    // Focus moves to the first new message, whose name carries the line.
    let first = ("row.2024".into(), "New messages. Theo Park. Arrived".into());
    assert_eq!(rig.focused(), first);
    rig.lands_with_context(24);
    jump_through(&mut rig, 23);
    assert_eq!(rig.read(position), (54, px(0.), Some(2024), 0));
    rig.push(Update::Insert(row(55, "theo", "Following")));
    rig.paint();
    assert_eq!(rig.read(position), (55, px(0.), Some(2024), 0));
}

#[test]
fn new_line_outlives_reading_and_moves_with_the_next_run() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    let scroll_up = |rig: &mut Rig| {
        rig.shell.update(&mut rig.cx, |s, cx| {
            s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
                item_ix: 4,
                offset_in_item: px(0.),
            });
            cx.notify();
        });
        rig.cx.run_until_parked();
    };
    scroll_up(&mut rig);
    rig.push(Update::Insert(row(25, "theo", "First run")));
    rig.push(Update::Insert(row(26, "theo", "First run")));
    assert_eq!(rig.read(position), (4, px(0.), Some(2024), 2));
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.views.timelines[&DESIGN].list.scroll_to_end();
        cx.notify();
    });
    rig.cx.run_until_parked();
    rig.shell.update(&mut rig.cx, |s, cx| s.poll_live(cx));
    let (_, _, first, count) = rig.read(position);
    assert_eq!((first, count), (Some(2024), 0));
    scroll_up(&mut rig);
    rig.push(Update::Insert(row(27, "theo", "Second run")));
    assert_eq!(rig.read(position), (4, px(0.), Some(2026), 1));
}

#[test]
fn count_reads_as_words_and_caps_like_a_badge() {
    assert_eq!(arrivals::count_text(1), "1 new message");
    assert_eq!(arrivals::count_text(99), "99 new messages");
    assert_eq!(arrivals::count_text(100), "99+ new messages");
}

#[test]
fn announces_incoming_rows_once_per_batch() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    for n in 25..=29 {
        rig.push(Update::Insert(row(n, "theo", "Arrived")));
    }
    rig.send("My message");
    let (id, _) = rig.sent().unwrap();
    rig.confirm(30, id, "My message");
    let spoken = |s: &Shell| s.live.as_ref().unwrap().arrivals.spoken.clone();
    rig.cx.run_until_parked();
    assert!(rig.read(spoken).is_empty());
    rig.cx.executor().advance_clock(Duration::from_secs(1));
    rig.cx.run_until_parked();
    assert_eq!(rig.read(spoken), "5 new messages");
    assert_eq!(rig.read(position).3, 0);
}

pub(super) fn screenshots(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Shell>,
    script: &mut aulora_sync::Script,
) {
    script.push(Update::Reset(history()));
    window
        .update(cx, |s, _, cx| {
            s.poll_live(cx);
            s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
                item_ix: 10,
                offset_in_item: px(20.),
            });
        })
        .unwrap();
    for (n, body) in [
        "The northern loop is open again.",
        "I marked the lake crossing on the map.",
        "Meet at the trailhead at eight?",
    ]
    .iter()
    .enumerate()
    {
        script.push(Update::Insert(row(n as i64 + 25, "theo", body)));
    }
    capture(cx, window, "unread", &mut |_| {});
    // All three arrivals on screen under the New line, so no jump control.
    capture(cx, window, "divider", &mut |s| {
        s.views.timelines[&DESIGN].list.scroll_to_end();
    });
    window.update(cx, |s, _, _| s.reveal_tail(DESIGN)).unwrap();
}

/// Scrolled up while 20 messages arrive, then the jump control. The New
/// line lands below the whole last line of the previous message.
pub(super) fn landed_jump(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Shell>,
    script: &mut aulora_sync::Script,
) {
    script.push(Update::Reset(history()));
    window
        .update(cx, |s, _, cx| {
            s.poll_live(cx);
            s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
                item_ix: 3,
                offset_in_item: px(0.),
            });
        })
        .unwrap();
    for seq in 25..=44 {
        let body = HISTORY[seq as usize % HISTORY.len()];
        script.push(Update::Insert(row(seq, "theo", body)));
    }
    capture(cx, window, "jump", &mut |s| {
        s.jump(DESIGN);
    });
}

/// "More actions" open on the newest message from another person.
pub(super) fn message_menu(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Shell>,
    script: &mut aulora_sync::Script,
) {
    script.push(Update::Reset(history()));
    // Paint once, so the menu knows where its button is.
    capture(cx, window, "message-menu", &mut |_| {});
    window
        .update(cx, |s, w, cx| {
            let id = s.messages.last().unwrap().id;
            s.open_menu(Menu::Message(DESIGN, id), None, w, cx);
        })
        .unwrap();
    capture(cx, window, "message-menu", &mut |_| {});
}

#[test]
#[ignore = "Runs against the two authenticated clients in m0b/faults.py"]
fn server_retry_interleaving() {
    let (mut cx, shell) = crate::tests::shell();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut retried = false;
    loop {
        let done = shell.update_in(&mut cx, |s, w, cx| {
            s.poll_live(cx);
            let live = s.live.as_ref().unwrap();
            if !retried && live.head == Some(14) {
                assert_eq!(s.messages[13].body, "B");
                s.retry("failed-a", DESIGN, w, cx);
                retried = true;
                return false;
            }
            if live.head != Some(16) {
                return false;
            }
            assert!(retried);
            assert_eq!(s.messages.len(), 16);
            for (index, body) in (13..).zip(["B", "C", "A"]) {
                assert_eq!(s.messages[index].body, body);
                assert_eq!(live.entries[index].seq, index as i64 + 1);
                assert_eq!(live.delivery(index), Delivery::Sent);
            }
            assert!(s.views.timelines[&DESIGN].rows[15].focus.is_focused(w));
            true
        });
        if done {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "server stream timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
