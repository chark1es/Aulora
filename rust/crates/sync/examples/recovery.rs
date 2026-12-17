//! Real process exits and reconnections for m0b/recovery.py.
use aulora_sync::{Live, Update};
use std::time::{Duration, Instant};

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
                println!("{}", live.submit("offline".into()).unwrap());
                return;
            }
            Some(Update::Insert(row)) => {
                assert_eq!(row.id, *expected.as_ref().unwrap());
                if row.seq == 0 {
                    restored = true;
                } else {
                    assert!(restored);
                    assert!(!echo);
                    assert_eq!(row.seq, 1);
                    echo = true;
                }
            }
            Some(Update::Acknowledged(id)) => {
                assert_eq!(id, *expected.as_ref().unwrap());
                assert!(!ack);
                ack = true;
            }
            Some(Update::Online(false)) if ack && echo && !disconnected => {
                disconnected = true;
                live.submit("pending revocation".into()).unwrap();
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
