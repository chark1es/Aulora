//! The fault proxy stalls three sessions, then cuts a batch before any Ack.
use aulora_sync::{Live, Update};
use std::time::Duration;

fn main() {
    let mut live = Live::open().unwrap();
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
