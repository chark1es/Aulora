//! With a real store in memory: what a device keeps, and messages on their way.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use aulora_api::{
    Code, Failure, Id,
    chat::{ChannelSnapshot, Message, SendMessage, Window},
};
use aulora_client_chat::{outbox::Answer, track::quote_of};
use aulora_storage::{
    Account, Clock, KeyError, MemoryBackend, Options, SecretVault, Store, VaultKeys,
};
use serde_json::json;
use zeroize::Zeroizing;

use crate::{
    tests::{id, message, window},
    *,
};

#[derive(Clone, Default)]
struct Time(Arc<AtomicU64>);

impl Clock for Time {
    fn unix_ms(&self) -> u64 {
        1_800_000_000_000 + self.0.load(Relaxed)
    }

    fn monotonic(&self) -> Duration {
        Duration::from_millis(self.0.load(Relaxed))
    }
}

#[derive(Default)]
struct Vault(Mutex<BTreeMap<String, Vec<u8>>>);

impl SecretVault for Vault {
    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
        let found = self.0.lock().unwrap().get(name).cloned();
        Ok(found.map(Zeroizing::new))
    }

    fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
        self.0.lock().unwrap().insert(name.into(), secret.into());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

/// One account's device, and its clock.
struct Device {
    store: Store,
    shelf: Shelf,
    post: Post,
    time: Time,
}

impl Device {
    fn new() -> Self {
        let time = Time::default();
        let mut store = Store::open_with_clock(
            MemoryBackend::default(),
            VaultKeys(Vault::default()),
            Account::new("https://fixture.test", "mira").unwrap(),
            Options::default(),
            time.clone(),
        )
        .unwrap();
        store.authorize().unwrap();
        Self {
            store,
            shelf: Shelf::default(),
            post: Post::default(),
            time,
        }
    }

    fn keep(&mut self, keep: &Keep) {
        self.shelf.keep(&mut self.store, &id("c"), keep).unwrap();
    }

    fn snapshot(&mut self, head: i64, window: Window) {
        let snapshot = ChannelSnapshot { window, read: 0 };
        self.keep(&Keep::Snapshot { head, snapshot });
    }

    fn open(&self) -> Option<Kept> {
        self.shelf.open(&self.store, &id("c"))
    }

    fn write(&mut self, text: &str) {
        self.keep(&Keep::Draft {
            slot: Slot::Channel,
            text: text.into(),
        });
    }

    /// Sends a message whose first letter is its channel.
    fn send(&mut self, own: &str) {
        let message = body(&own[..1], own);
        self.post
            .send(&mut self.store, &self.shelf, &id(own), &message, None)
            .unwrap();
    }

    /// The IDs of what leaves, if the connection has `room` for so many.
    fn leave(&mut self, room: usize) -> Vec<String> {
        let now = self.time.0.load(Relaxed);
        let leave = self.post.due(&mut self.store, 7, now).now;
        // Nobody asks twice while this is on its way to the connection.
        if !leave.is_empty() {
            assert!(self.post.due(&mut self.store, 7, now).now.is_empty());
        }
        self.post.left(&mut self.store, &leave, room);
        let ids = leave.iter().take(room).map(|next| next.call.op.to_string());
        ids.collect()
    }

    fn answer(&mut self, own: &str, answer: Answer<'_>) -> bool {
        let now = self.time.0.load(Relaxed);
        self.post.answered(&mut self.store, &id(own), answer, now)
    }

    fn waits(&self) -> Vec<(&str, Option<&str>)> {
        let unsent = self.post.unsent().iter();
        unsent
            .map(|one| (one.id.as_str(), one.failed.as_deref()))
            .collect()
    }
}

fn body(channel: &str, body: &str) -> SendMessage {
    serde_json::from_value(json!({"channel": channel, "body": body})).unwrap()
}

fn seqs(window: &Window) -> Vec<i64> {
    window.messages.iter().map(|one| one.seq).collect()
}

fn refusal(code: Code, retry_after_ms: Option<u64>) -> Failure {
    Failure {
        code,
        message: "Not here.".into(),
        retry_after_ms,
    }
}

#[test]
fn the_next_start_shows_what_was_there() {
    let mut device = Device::new();
    assert!(device.open().is_none());
    device.snapshot(100, window(200..=299, true, false));
    device.keep(&Keep::Event {
        seq: 101,
        message: Some(Box::new(message(300, "nina"))),
    });
    // Of something else in the same stream.
    device.keep(&Keep::Event {
        seq: 102,
        message: None,
    });
    let (cursor, first) = device.open().unwrap();
    assert_eq!(cursor, 102);
    assert_eq!(seqs(&first), (201..=300).collect::<Vec<i64>>());
    assert!(first.older && !first.newer);

    // The rest of what is here, and then nothing: the server knows more.
    let before = |seq: i64| Edge {
        id: id(&format!("m{seq}")),
        seq,
    };
    let older = |device: &Device, seq: i64| {
        let shelf = &device.shelf;
        shelf.older(&device.store, &id("c"), &before(seq))
    };
    assert_eq!(seqs(&older(&device, 201).unwrap()), [200_i64]);
    assert!(older(&device, 200).is_none());
    device.keep(&Keep::Page {
        as_of: 102,
        window: window(150..=199, false, false),
    });
    let page = older(&device, 200).unwrap();
    assert_eq!(seqs(&page), (150..=199).collect::<Vec<i64>>());
    assert!(!page.older);
}

#[test]
fn words_that_were_deleted_dont_stay_in_a_quote() {
    let mut device = Device::new();
    let first = message(1, "theo");
    let quoting = Message {
        reply_to: Some(quote_of(&first)),
        ..message(2, "nina")
    };
    let both = Window {
        messages: vec![first.clone(), quoting.clone()],
        older: false,
        newer: false,
    };
    device.snapshot(100, both);
    let excerpt = |device: &Device| {
        let (_, window) = device.open().unwrap();
        let last = window.messages.last().unwrap().clone();
        last.reply_to.unwrap().excerpt
    };
    assert_eq!(excerpt(&device).as_deref(), Some("text 1"));
    let deleted = Message {
        body: None,
        deleted_at: Some(1),
        ..first
    };
    device.keep(&Keep::Event {
        seq: 101,
        message: Some(Box::new(deleted)),
    });
    // Empty means that the server has to be asked.
    assert_eq!(excerpt(&device).as_deref(), Some(""));
}

#[test]
fn lost_access_leaves_nothing_on_the_device() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=3, false, false));
    device.write("a thought");
    device.send("c1");
    device.keep(&Keep::Purge);
    assert!(device.open().is_none());
    let slot = Slot::Channel;
    let draft = device.shelf.draft(&device.store, &id("c"), &slot);
    assert_eq!(draft, "");
    assert!(device.post.refresh(&device.store));
    assert!(device.waits().is_empty());
}

#[test]
fn a_message_and_the_draft_it_came_from_change_together() {
    let mut device = Device::new();
    let slot = Slot::Channel;
    device.write("hel");
    device.write("hello");
    let message = body("c", "hello");
    device
        .post
        .send(
            &mut device.store,
            &device.shelf,
            &id("o1"),
            &message,
            Some(&slot),
        )
        .unwrap();
    let draft = |device: &mut Device| device.shelf.draft(&device.store, &id("c"), &Slot::Channel);
    assert_eq!(draft(&mut device), "");
    assert_eq!(device.waits(), [("o1", None)]);
    // And the next one is kept as ever.
    device.write("more");
    assert_eq!(draft(&mut device), "more");
}

#[test]
fn one_message_of_a_conversation_leaves_at_a_time() {
    let mut device = Device::new();
    for own in ["c1", "c2", "d1"] {
        device.send(own);
    }
    assert_eq!(device.leave(9), ["c1", "d1"]);
    let sent = json!({"id": "m9", "seq": 9, "at": 0});
    assert!(device.answer("c1", Answer::Done(&sent)));
    assert_eq!(device.leave(9), ["c2"]);
    // Something that isn't a message.
    assert!(!device.answer("other", Answer::Done(&sent)));
}

#[test]
fn a_refused_message_lets_the_next_one_go_and_waits_for_the_person() {
    let mut device = Device::new();
    device.send("c1");
    device.send("c2");
    assert_eq!(device.leave(9), ["c1"]);
    let refused = refusal(Code::NotFound, None);
    assert!(device.answer("c1", Answer::Failed(&refused)));
    assert_eq!(device.waits(), [("c1", Some("Not here.")), ("c2", None)]);
    assert_eq!(device.leave(9), ["c2"]);
    let (failed, own) = (id("c1"), id("c3"));
    device.post.retry(&mut device.store, &failed, &own).unwrap();
    assert_eq!(device.waits(), [("c2", None), ("c3", None)]);
}

#[test]
fn a_limit_holds_everything_back_in_order() {
    let mut device = Device::new();
    device.send("c1");
    device.send("c2");
    assert_eq!(device.leave(9), ["c1"]);
    let limited = refusal(Code::RateLimited, Some(2_000));
    // It says nothing about the message itself.
    assert!(!device.answer("c1", Answer::Failed(&limited)));
    assert!(device.leave(9).is_empty());
    device.time.0.fetch_add(2_000, Relaxed);
    assert_eq!(device.leave(9), ["c1"]);
}

#[test]
fn what_the_connection_didnt_take_is_handed_out_again() {
    let mut device = Device::new();
    device.send("c1");
    device.send("d1");
    // It has room for one.
    assert_eq!(device.leave(1), ["c1"]);
    let again: Vec<Id> = {
        let leave = device.post.due(&mut device.store, 7, 0).now;
        leave.into_iter().map(|next| next.call.op).collect()
    };
    assert_eq!(again, [id("d1")]);
    // The connection ends before anyone says whether that left.
    assert!(device.post.due(&mut device.store, 7, 0).now.is_empty());
    device.post.offline();
    assert_eq!(device.post.due(&mut device.store, 7, 0).now.len(), 1);
}
