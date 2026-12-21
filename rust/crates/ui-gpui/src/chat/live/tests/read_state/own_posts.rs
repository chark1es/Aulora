//! The signed-in author's posts: other devices, sending, Acks, echoes and
//! messages queued offline.
use super::*;
use core::prelude::v1::test;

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
fn manual_retry_reads_through_the_head_at_retry_time() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.push(Update::Online(true));
    rig.paint();
    rig.send("Not sent the first time");
    let (id, _) = rig.sent().unwrap();
    rig.push(Update::Status(id.clone(), State::Failed));
    // Two messages arrive while another conversation is open.
    rig.go(GENERAL);
    rig.arrivals(25..=26);
    // Back without window focus, so nothing is read by painting.
    rig.focus_window(false);
    rig.go(DESIGN);
    assert_eq!(rig.unread(), [25, 26]);
    assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2025.new");
    // Try again at head 26 is a new local save, which reads through 26.
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.retry(&id, DESIGN, w, cx);
        s.poll_live(cx)
    });
    rig.sent().unwrap();
    assert!(rig.unread().is_empty());
    assert!(rig.new_line().is_none());
}

#[test]
fn late_events_before_an_acknowledged_send_stay_unread_until_painted() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.push(Update::Online(true));
    rig.send("Posted at thirty");
    let (id, _) = rig.sent().unwrap();
    rig.scroll(DESIGN, 3);
    rig.push(Update::Acknowledged(id.clone(), 30));
    // Events 25 to 29 were committed before the send but arrive after it.
    // The draft was saved with 24 as the head, so only rows through 24 are
    // read by sending. The rest wait for paint under a New line.
    rig.arrivals(25..=29);
    assert_eq!(rig.read(position), (3, px(9.), Some(2025), 5));
    rig.confirm(30, id, "Posted at thirty");
    assert_eq!(rig.read(position), (3, px(9.), Some(2025), 5));
    assert_eq!(rig.read(|s| s.messages.len()), 30);
    rig.scroll_to_end();
    assert_eq!(rig.read(position), (30, px(0.), Some(2025), 0));
}

#[test]
fn echo_matching_a_pending_draft_reads_only_what_the_save_saw() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.send("Queued while offline");
    let (id, _) = rig.sent().unwrap();
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=29);
    assert_eq!(rig.read(position), (3, px(9.), Some(2025), 5));
    // No Ack: the echo reconciles the pending row at 30. It was saved with
    // 24 as the head, so 25 to 29 stay unread.
    rig.confirm(30, id.clone(), "Queued while offline");
    assert_eq!(rig.state(29).0, Delivery::Sent);
    assert_eq!(rig.read(position), (3, px(9.), Some(2025), 5));
    // A snapshot repeating the post changes nothing.
    let mut snapshot = history();
    snapshot.extend((25..=29).map(|n| row(n, "theo", "Arrived while away")));
    let mut repeat = row(30, "mira", "Queued while offline");
    repeat.id = id;
    snapshot.push(repeat);
    rig.push(Update::Reset(snapshot));
    assert_eq!(rig.read(position), (3, px(9.), Some(2025), 5));
    // A post from another device still reads everything before it.
    rig.push(Update::Insert(row(31, "mira", "From my phone")));
    assert_eq!(rig.read(position), (3, px(9.), None, 0));
}

#[test]
fn offline_queued_post_leaves_arrivals_from_the_outage_unread() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.push(Update::Online(true));
    rig.paint();
    rig.push(Update::Online(false));
    rig.send("Written on the train");
    let (id, _) = rig.sent().unwrap();
    rig.scroll(DESIGN, 3);
    // Reconnect: the snapshot brings five messages from the outage, then
    // the queued post commits after them.
    rig.push(Update::Online(true));
    let mut snapshot = history();
    snapshot.extend((25..=29).map(|n| row(n, "theo", "Sent during the outage")));
    rig.push(Update::Reset(snapshot));
    rig.push(Update::Acknowledged(id.clone(), 30));
    rig.confirm(30, id, "Written on the train");
    assert_eq!(rig.unread(), [25, 26, 27, 28, 29]);
    assert_eq!(rig.read(position), (3, px(9.), Some(2025), 5));
    // The New line sits above them. Look without focus, so nothing is read.
    rig.focus_window(false);
    rig.scroll_to_end();
    assert_eq!(rig.new_line().unwrap()["tooltip"], "row.2025.new");
    assert_eq!(rig.unread(), [25, 26, 27, 28, 29]);
}
