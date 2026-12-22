//! The fault proxy stalls three sessions, then cuts a batch before any Ack.
use aulora_sync::{Live, State, Update};
use std::time::Duration;

fn main() {
    let mut live = Live::open().unwrap();
    if std::env::var("M0B_RESUME_CASE").as_deref() == Ok("epoch") {
        return epoch_change(live);
    }
    let mut ids = Vec::new();
    let mut displayed = Vec::new();
    let mut acks = Vec::new();
    while displayed.len() < 8 || acks.len() < 8 {
        match live.next_update() {
            Some(Update::Online(true)) if ids.is_empty() => {
                for index in 0..8 {
                    ids.push(live.submit(format!("resume-{index}")).unwrap());
                    while !matches!(live.next_update(), Some(Update::Saved(..))) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
            }
            Some(Update::Insert(row)) => {
                assert_eq!(row.seq, displayed.len() as i64 + 1);
                displayed.push(row.id);
            }
            Some(Update::Acknowledged(id, _)) => acks.push(id),
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    assert_eq!(displayed, ids);
    assert_eq!(acks, ids);
}

fn epoch_change(mut live: Live) {
    let mut checking = Vec::new();
    let mut retried = Vec::new();
    let mut submitted = Vec::new();
    let mut acks = Vec::new();
    while acks.len() < 5 {
        match live.next_update() {
            Some(Update::Online(true)) if submitted.is_empty() => {
                for body in ["new-a", "new-b"] {
                    submitted.push(live.submit(body.into()).unwrap());
                }
            }
            Some(Update::Status(id, State::Checking)) => checking.push(id),
            Some(Update::Status(id, State::Queued)) if checking.contains(&id) => retried.push(id),
            Some(Update::Acknowledged(id, _)) => acks.push(id),
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    assert_eq!(checking, ["old-a", "old-b", "old-c"]);
    assert_eq!(retried, checking);
    checking.extend(submitted);
    assert_eq!(acks, checking);
}
