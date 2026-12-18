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
            Some(Update::Acknowledged(id)) => acks.push(id),
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    assert_eq!(displayed, ids);
    assert_eq!(acks, ids);
}

fn epoch_change(mut live: Live) {
    let mut checking = false;
    let mut retried = false;
    loop {
        match live.next_update() {
            Some(Update::Status(id, State::Checking)) if id == "older" => checking = true,
            Some(Update::Status(id, State::Absent)) => {
                assert!(checking && id == "older");
                assert_eq!(live.retry(id.clone(), &id, State::Absent), Some(id));
                retried = true;
            }
            Some(Update::Acknowledged(id)) if id == "newer" => {
                assert!(retried);
                return;
            }
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}
