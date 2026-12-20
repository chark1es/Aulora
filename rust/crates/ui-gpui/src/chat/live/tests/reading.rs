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

#[test]
fn burst_keeps_anchor_and_focus_until_keyboard_jumps_through_it() {
    let mut rig = Rig::new();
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
    assert_eq!(rig.read(position), (6, px(13.), Some(2024), 30));
    rig.cx
        .update(|w, cx| assert!(rig.shell.read(cx).input.focus_handle(cx).is_focused(w)));
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    rig.cx.simulate_keystrokes("shift-tab");
    rig.cx.update(|w, cx| {
        w.draw(cx).clear(cx);
        let tree: serde_json::Value =
            serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap();
        assert_eq!(
            tree["nodes"][tree["gpui_focus"].as_str().unwrap()]["aria"]["tooltip"],
            "latest"
        );
    });
    rig.cx.simulate_keystrokes("enter");
    rig.cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse_with_os("enter", rig.cx.read(|cx| cx.platform_info().os))
            .unwrap(),
    });
    rig.cx.run_until_parked();
    // The jump puts the New line at the top. Only painted rows are read, and
    // each further jump continues down from the oldest one still unread.
    assert_eq!(rig.read(position), (24, px(0.), Some(2024), 30));
    let mut top = 24;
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
    capture(cx, window, "divider", &mut |s| {
        s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
            item_ix: 20,
            offset_in_item: px(0.),
        });
    });
    window.update(cx, |s, _, _| s.reveal_tail(DESIGN)).unwrap();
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
