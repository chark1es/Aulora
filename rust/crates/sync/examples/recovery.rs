//! Real process exits and reconnections for m0b/recovery.py.
use aulora_sync::{Live, Update};
use std::time::{Duration, Instant};

fn offline_submit(live: &mut Live, body: &str) -> String {
    let id = live.submit(body.into()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match live.next_update() {
            Some(Update::Saved(row, None)) => {
                assert_eq!(id, row.id);
                return id;
            }
            None => std::thread::sleep(Duration::from_millis(5)),
            _ => panic!("unexpected offline update"),
        }
    }
    panic!("offline save timeout")
}

fn main() {
    let mut live = Live::open().unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let expected = std::env::var("M0B_EXPECTED_OPERATION").ok();
    let mut restored = false;
    let mut ack = false;
    let mut echo = false;
    let mut reported = false;
    let mut disconnected = false;
    while Instant::now() < deadline {
        match live.next_update() {
            Some(Update::Online(false)) if expected.is_none() => {
                println!("{}", offline_submit(&mut live, "offline"));
                return;
            }
            Some(Update::Insert(row)) => {
                assert_eq!(row.id, *expected.as_ref().unwrap());
                observe(row.seq, &mut restored, &mut echo);
            }
            Some(Update::Acknowledged(id, _)) => {
                assert_eq!(id, *expected.as_ref().unwrap());
                assert!(!ack);
                ack = true;
            }
            Some(Update::Online(false)) if ack && echo && !disconnected => {
                disconnected = true;
                offline_submit(&mut live, "pending revocation");
                println!("offline");
            }
            Some(Update::SignInRequired) => {
                assert!(restored && !ack && !echo);
                println!("sign-in");
                return;
            }
            Some(Update::Denied) => {
                assert!(disconnected);
                assert!(live.submit("blocked".into()).is_none());
                return;
            }
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
        if ack && echo && !reported {
            println!("delivered");
            reported = true;
        }
    }
    panic!("recovery timed out");
}

fn observe(seq: i64, restored: &mut bool, echo: &mut bool) {
    if seq == 0 {
        *restored = true;
    } else {
        assert!(*restored && !*echo);
        assert_eq!(seq, 1);
        *echo = true;
    }
}
