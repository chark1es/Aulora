//! With a real store in memory: what a device keeps, and messages on their way.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use aulora_api::{
    Code, Failure, Id,
    chat::{ArchivePage, ChannelSnapshot, Message, SendMessage, Window},
};
use aulora_api_client::{Link, News};
use aulora_client_chat::{outbox::Answer, track::quote_of};
use aulora_storage::{
    Account, Clock, DraftSave, KeyError, MemoryBackend, Options, SecretVault, Store, VaultKeys,
};
use serde_json::json;
use zeroize::Zeroizing;

use crate::{
    tests::{id, message, window},
    *,
};

#[derive(Clone, Default)]
pub(crate) struct Time(pub(crate) Arc<AtomicU64>);

impl Clock for Time {
    fn unix_ms(&self) -> u64 {
        1_800_000_000_000 + self.0.load(Relaxed)
    }

    fn monotonic(&self) -> Duration {
        Duration::from_millis(self.0.load(Relaxed))
    }
}

#[derive(Default)]
pub(crate) struct Vault(Mutex<BTreeMap<String, Vec<u8>>>);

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
    archives: Archives,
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
            archives: Archives::default(),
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
            .send(&mut self.store, &self.shelf, &id(own), &message, None, None)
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
        before: 200,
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
    let draft = device.shelf.draft(&device.store, &id("c"), &slot).unwrap();
    assert_eq!(draft, "");
    assert!(device.post.refresh(&device.store));
    assert!(device.waits().is_empty());
}

#[test]
fn whatever_someone_has_written_and_not_sent_is_found() {
    let has = |device: &Device, channel: &str| {
        has_unsent_words(&device.store, "user:mira", &[id("other"), id(channel)]).unwrap()
    };
    let reply = Slot::Thread(id("m1"));
    let edits = vec![(id("m2"), "Another text".to_owned())];
    let quotes = || std::iter::once((Slot::Channel, id("m3")));
    for (keep, counts) in [
        (
            Keep::Draft {
                slot: Slot::Channel,
                text: "Half a thought".into(),
            },
            true,
        ),
        // One in a thread that nobody has open.
        (
            Keep::Draft {
                slot: reply,
                text: "Me too".into(),
            },
            true,
        ),
        (
            Keep::Draft {
                slot: Slot::Channel,
                text: " \n".into(),
            },
            false,
        ),
        (Keep::Unfinished(Unfinished::new(edits, quotes())), true),
        // Whoever only began to reply has written nothing.
        (Keep::Unfinished(Unfinished::new(vec![], quotes())), false),
    ] {
        let mut device = Device::new();
        assert!(!has(&device, "c"));
        device.keep(&keep);
        assert_eq!(has(&device, "c"), counts, "{keep:?}");
        // It isn't in a channel of its own.
        assert!(!has(&device, "d"));
    }
    let mut device = Device::new();
    device.write("Half a thought");
    device.write("");
    assert!(!has(&device, "c"), "it was sent or taken away");
    // What nobody can read is something, too.
    for (stream, slot) in [("user:mira", ":files"), ("chat:c", ":unfinished")] {
        let mut device = Device::new();
        let saved = device.store.save_draft(stream, slot, 0, "{\"half").unwrap();
        assert!(matches!(saved, DraftSave::Saved(_)));
        assert!(has_unsent_words(&device.store, "user:mira", &[id("c")]).is_err());
        assert_eq!(is_written(&device.store, stream, slot), Some(true));
    }
    // After a long time offline nothing can be read, and that isn't the same.
    device.time.0.fetch_add(15 * 24 * 60 * 60 * 1000, Relaxed);
    assert!(has_unsent_words(&device.store, "user:mira", &[id("c")]).is_err());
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
            None,
            Some(&slot),
        )
        .unwrap();
    let draft = |device: &mut Device| {
        device
            .shelf
            .draft(&device.store, &id("c"), &Slot::Channel)
            .unwrap()
    };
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

#[test]
fn unfinished_work_survives_a_restart_and_not_the_loss_of_access() {
    let mut device = Device::new();
    let edits = vec![(id("m2"), "better".to_owned())];
    let quotes = [
        (Slot::Channel, id("m3")),
        (Slot::Thread(id("m1")), id("m4")),
    ];
    let unfinished = Unfinished::new(edits, quotes.clone().into_iter());
    device.keep(&Keep::Unfinished(unfinished.clone()));
    // Another start of the app knows nothing but the store.
    let mut shelf = Shelf::default();
    let found = shelf.unfinished(&device.store, &id("c")).unwrap();
    assert_eq!(found, unfinished);
    assert!(found.quotes().eq(quotes));
    device.shelf = shelf;
    device.keep(&Keep::Unfinished(Unfinished::default()));
    let mut shelf = Shelf::default();
    let found = shelf.unfinished(&device.store, &id("c")).unwrap();
    assert_eq!(found, Unfinished::default());

    device.keep(&Keep::Unfinished(unfinished));
    device.keep(&Keep::Purge);
    let found = shelf.unfinished(&device.store, &id("c")).unwrap();
    assert_eq!(found, Unfinished::default());
}

// The search.

const NOW: Now = Now {
    ticks: 0,
    server: 1_800_000_000_000,
};

impl Device {
    /// Does what the index wants on the store, and returns the rest.
    fn fill(&mut self, index: &mut Index, wants: Vec<Fill>, now: Now) -> Vec<Fill> {
        let mut rest = vec![];
        for want in wants {
            match want {
                Fill::Keep(channel, keep) => {
                    let kept = self.shelf.keep(&mut self.store, &channel, &keep);
                    kept.unwrap();
                }
                Fill::Next(channels) => {
                    let next = self.archives.next(&mut self.store, &self.shelf, &channels);
                    let progress = self.archives.progress(&self.store, &channels);
                    rest.extend(index.next(next, progress, now).0);
                }
                Fill::Save(page) => self.archives.save(&mut self.store, page.as_ref()),
                other => rest.push(other),
            }
        }
        rest
    }

    fn find(&mut self, search: &mut Search, words: &str) -> Option<Find> {
        let find = search.find(words, vec![id("c")]);
        self.look(search, find)
    }

    fn look(&mut self, search: &mut Search, find: Option<Find>) -> Option<Find> {
        let Some(Find::Look {
            ask,
            words,
            channels,
            after,
        }) = find
        else {
            panic!("the index comes first")
        };
        let found = self
            .archives
            .look(&mut self.store, &words, &channels, after.as_ref());
        search.looked(ask, found)
    }
}

fn news(head: i64, found: Window) -> News {
    News::Snapshot {
        stream: "chat:c".into(),
        head,
        data: serde_json::to_value(ChannelSnapshot {
            window: found,
            read: 0,
        })
        .unwrap(),
    }
}

/// The server says how far the channel is.
fn heads(head: i64) -> Result<String, Failure> {
    Ok(json!([{"channel": "c", "head": head}]).to_string())
}

fn ready() -> News {
    News::Ready {
        stream: "chat:c".into(),
    }
}

#[test]
fn the_index_catches_up_and_then_reads_the_past() {
    let mut device = Device::new();
    let mut index = Index::default();
    let channels = vec![(id("c"), Some(5))];
    let (wants, _) = index.run(channels.clone(), BTreeSet::new(), NOW);
    assert_eq!(wants, [Fill::Heads(1)]);
    let (wants, wake) = index.headed(1, heads(100), NOW);
    assert_eq!(wants, [Fill::Follow(id("c"))]);
    // It doesn't wait for one channel for ever.
    assert_eq!(wake, Some(5_000));
    let (wants, _) = index.hear(&news(100, window(200..=299, true, false)), NOW);
    assert!(device.fill(&mut index, wants, NOW).is_empty());
    let (wants, wake) = index.hear(&ready(), NOW);
    assert_eq!(wants, [Fill::Unfollow(id("c"))]);
    let later = Now {
        ticks: wake.unwrap(),
        ..NOW
    };
    let (wants, _) = index.tick(later);
    let asked = device.fill(&mut index, wants, later);
    let [Fill::Ask(2, question)] = &asked[..] else {
        panic!("{asked:?}")
    };
    assert_eq!((&question.channel, question.before), (&id("c"), None));
    assert_eq!(index.progress(), (0, 1));

    // Words from long before what is on screen.
    let mut old = message(7, "nina");
    old.body = Some("The hut has a stove".into());
    let page = ArchivePage {
        messages: vec![old.clone()],
        before: None,
    };
    let answer = Ok(serde_json::to_string(&page).unwrap());
    let (wants, wake) = index.answered(2, answer, later);
    assert!(device.fill(&mut index, wants, later).is_empty());
    device.time.0.store(10_000, Relaxed);
    let last = Now {
        ticks: later.ticks + wake.unwrap(),
        ..NOW
    };
    let (wants, _) = index.tick(last);
    assert!(device.fill(&mut index, wants, last).is_empty());
    assert_eq!(index.progress(), (1, 1));
    // Everything is there, so another start of it asks for nothing.
    let (wants, _) = index.run(channels.clone(), BTreeSet::new(), last);
    assert_eq!(wants, [Fill::Heads(3)]);
    let (wants, _) = index.headed(3, heads(100), last);
    assert!(device.fill(&mut index, wants, last).is_empty());

    let mut search = Search::default();
    let Some(Find::Ask { ask, question }) = device.find(&mut search, "stov") else {
        panic!("the server has the last word")
    };
    assert!(matches!(question, Question::MessagesById(asked) if asked.messages == [id("m7")]));
    search.answered(ask, Ok(json!([old]).to_string()));
    assert_eq!(search.messages, std::slice::from_ref(&old));
    assert!(search.is_done && !search.is_busy && search.more().is_none());

    // An edit leaves the last message as it is. Whoever goes on searching finds it too.
    let (_, wake) = index.tick(last);
    let next = Now {
        ticks: last.ticks + wake.unwrap(),
        ..NOW
    };
    let (wants, _) = index.tick(next);
    assert_eq!(wants, [Fill::Heads(4)]);
    let (wants, _) = index.headed(4, heads(101), next);
    assert_eq!(wants, [Fill::Follow(id("c"))]);
    old.body = Some("The hut has an oven".into());
    let event = News::Event {
        stream: "chat:c".into(),
        seq: 101,
        kind: "message".into(),
        data: Some(serde_json::to_value(&old).unwrap()),
    };
    let (wants, _) = index.hear(&event, next);
    device.fill(&mut index, wants, next);
    index.hear(&ready(), next);
    assert!(device.find(&mut search, "stove").is_none());
    assert!(device.find(&mut search, "oven").is_some());
    // Nobody searches any more, and then nobody has to know so soon.
    index.set_slow(true, next);
    let (wants, wake) = index.run(channels, BTreeSet::new(), next);
    let counts = wants.iter().any(|want| matches!(want, Fill::Heads(_)));
    assert!(!counts && wake.is_some());
}

/// An older server refuses the question, and a request can get lost.
#[test]
fn without_word_of_what_is_new_the_index_goes_on() {
    let channels = || vec![(id("c"), Some(5))];
    let mut index = Index::default();
    index.run(channels(), BTreeSet::new(), NOW);
    let (wants, _) = index.headed(1, Err(refusal(Code::NotFound, None)), NOW);
    assert_eq!(wants, [Fill::Follow(id("c"))]);

    let mut index = Index::default();
    let (wants, wake) = index.run(channels(), BTreeSet::new(), NOW);
    assert_eq!(wants, [Fill::Heads(1)]);
    let at = |ticks| Now { ticks, ..NOW };
    let end = wake.unwrap();
    assert!(index.tick(at(end - 1)).0.is_empty());
    // Whoever opens the search meanwhile doesn't make it wait longer.
    assert!(
        index
            .run(channels(), BTreeSet::new(), at(end - 1))
            .0
            .is_empty()
    );
    assert_eq!(index.tick(at(end)).0, [Fill::Follow(id("c"))]);
    // Its answer comes too late, and changes nothing.
    assert!(index.headed(1, heads(100), at(end + 1)).0.is_empty());
}

#[test]
fn a_result_that_was_changed_meanwhile_is_none_any_more() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=2, false, false));
    let mut search = Search::default();
    let Some(Find::Ask { ask, .. }) = device.find(&mut search, "text") else {
        panic!("a question")
    };
    let mut changed = message(1, "theo");
    changed.body = Some("other words".into());
    let answer = json!([changed, message(2, "theo")]);
    search.answered(ask, Ok(answer.to_string()));
    assert_eq!(search.messages, [message(2, "theo")]);
}

#[test]
fn a_page_is_given_back_when_the_connection_ends() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=3, true, false));
    let mut index = Index::default();
    // A view keeps this one current.
    let open = BTreeSet::from([id("c")]);
    let channels = vec![(id("c"), None)];
    index.run(channels.clone(), open.clone(), NOW);
    let (wants, _) = index.headed(1, heads(100), NOW);
    let asked = device.fill(&mut index, wants, NOW);
    assert!(matches!(asked[..], [Fill::Ask(2, _)]));
    let (wants, wake) = index.hear(&News::Link(Link::Offline), NOW);
    assert_eq!((&wants[..], wake), (&[Fill::Save(None)][..], None));
    device.fill(&mut index, wants, NOW);
    // Nobody waits for the answer any more.
    let late = index.answered(2, Ok("{}".into()), NOW);
    assert_eq!(late, (vec![], None));
    // Later the same page is asked for again.
    device.time.0.store(600_000, Relaxed);
    index.run(channels, open, NOW);
    // A server that doesn't know the question changes nothing.
    let (wants, _) = index.headed(3, Err(refusal(Code::NotFound, None)), NOW);
    let asked = device.fill(&mut index, wants, NOW);
    assert!(matches!(asked[..], [Fill::Ask(4, _)]));
}

/// The search was closed while a page of `c` was on its way, and opened again once `d` came
/// first.
#[test]
fn a_late_page_never_becomes_the_past_of_another_channel() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=3, true, false));
    let mut other = window(4..=6, true, false);
    for message in &mut other.messages {
        message.channel = id("d");
    }
    let snapshot = ChannelSnapshot {
        window: other,
        read: 0,
    };
    let keep = Keep::Snapshot {
        head: 100,
        snapshot,
    };
    let shelf = &mut device.shelf;
    shelf.keep(&mut device.store, &id("d"), &keep).unwrap();
    let mut index = Index::default();
    // Views keep both of them current.
    let open = BTreeSet::from([id("c"), id("d")]);
    let ask = |index: &mut Index, device: &mut Device, first: &str, second: &str| {
        let channels = vec![(id(first), None), (id(second), None)];
        let (wants, _) = index.run(channels, open.clone(), NOW);
        let [Fill::Heads(ask)] = wants[..] else {
            panic!("{wants:?}")
        };
        let (wants, _) = index.headed(ask, Ok("[]".into()), NOW);
        let asked = device.fill(index, wants, NOW);
        let [Fill::Ask(ask, archive)] = &asked[..] else {
            panic!("{asked:?}")
        };
        assert_eq!(archive.channel, id(first));
        *ask
    };
    let page = |channel: &str| {
        let mut old = message(1, "nina");
        old.id = id(&format!("old-{channel}"));
        old.channel = id(channel);
        let page = ArchivePage {
            messages: vec![old],
            before: None,
        };
        Ok(serde_json::to_string(&page).unwrap())
    };
    let early = ask(&mut index, &mut device, "c", "d");
    let wants = index.stop();
    device.fill(&mut index, wants, NOW);
    device.time.0.store(600_000, Relaxed);
    let late = ask(&mut index, &mut device, "d", "c");
    assert_eq!(index.answered(early, page("c"), NOW), (vec![], None));
    let done = |device: &Device, channel: &str| {
        let (done, _) = device.archives.progress(&device.store, &[id(channel)]);
        done == 1
    };
    assert!(!done(&device, "c") && !done(&device, "d"));
    // Its own page is still welcome.
    let (wants, _) = index.answered(late, page("d"), NOW);
    device.fill(&mut index, wants, NOW);
    assert!(!done(&device, "c") && done(&device, "d"));
}

/// The answer was on its way when they were changed, and says what they were before.
#[test]
fn a_late_answer_brings_nothing_back() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=4, false, false));
    let mut search = Search::default();
    let Some(Find::Ask { ask, .. }) = device.find(&mut search, "text") else {
        panic!("a question")
    };
    let deleted = Message {
        body: None,
        deleted_at: Some(9),
        ..message(1, "theo")
    };
    let other = Message {
        body: Some("other words".into()),
        edited_at: Some(9),
        ..message(2, "theo")
    };
    let edited = Message {
        body: Some("text of today".into()),
        edited_at: Some(9),
        ..message(3, "theo")
    };
    for changed in [&deleted, &other, &edited] {
        search.receive(changed);
    }
    let old = window(1..=4, false, false).messages;
    search.answered(ask, Ok(json!(old).to_string()));
    assert_eq!(search.messages, [message(4, "theo"), edited.clone()]);

    // The same for what is on screen already. What is older than that changes nothing.
    assert!(!search.receive(&message(3, "theo")));
    let gone = Message {
        body: None,
        deleted_at: Some(10),
        ..edited
    };
    assert!(search.receive(&gone));
    assert_eq!(search.messages, [message(4, "theo")]);

    // Nor does it bring back a channel that they have lost since.
    let Some(Find::Ask { ask, .. }) = device.find(&mut search, "text") else {
        panic!("a question")
    };
    search.forget(&id("c"));
    search.answered(ask, Ok(json!(old).to_string()));
    assert!(search.messages.is_empty() && search.is_done);
}

/// They had the words when they came, and not any more when the answer comes.
#[test]
fn what_came_and_went_before_the_answer_is_no_result() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=2, false, false));
    let mut search = Search::default();
    let Some(Find::Ask { ask, .. }) = device.find(&mut search, "text") else {
        panic!("a question")
    };
    let changed = |seq: i64, body: Option<&str>, at: i64| Message {
        body: body.map(str::to_owned),
        edited_at: body.map(|_| at),
        deleted_at: body.is_none().then_some(at),
        ..message(seq, "theo")
    };
    for seq in 6..=8 {
        search.receive(&message(seq, "theo"));
    }
    let last = changed(8, Some("text of today"), 9);
    for later in [
        &changed(6, None, 9),
        &changed(7, Some("other words"), 9),
        &last,
    ] {
        search.receive(later);
    }
    let answer = json!([message(2, "theo"), message(1, "theo")]);
    search.answered(ask, Ok(answer.to_string()));
    assert_eq!(
        search.messages,
        [last, message(2, "theo"), message(1, "theo")]
    );
}

/// Someone writes or edits it while the results are on screen, or on their way.
#[test]
fn what_has_the_words_now_takes_its_place_among_the_results() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=2, false, false));
    let mut search = Search::default();
    let Some(Find::Ask { ask, .. }) = device.find(&mut search, "text") else {
        panic!("a question")
    };
    assert!(!search.receive(&message(7, "theo")));
    let answer = json!([message(2, "theo"), message(1, "theo")]);
    search.answered(ask, Ok(answer.to_string()));
    let seqs =
        |search: &Search| -> Vec<i64> { search.messages.iter().map(|one| one.seq).collect() };
    assert_eq!(seqs(&search), [7_i64, 2, 1]);
    let body = |seq: i64, body: &str, edited_at: i64| Message {
        body: Some(body.into()),
        edited_at: Some(edited_at),
        ..message(seq, "theo")
    };
    assert!(!search.receive(&body(5, "other words", 1)));
    assert!(search.receive(&body(5, "text after all", 2)));
    assert_eq!(seqs(&search), [7_i64, 5, 2, 1]);
    let elsewhere = Message {
        channel: id("d"),
        ..message(6, "theo")
    };
    assert!(!search.receive(&elsewhere));

    // A page of the past can be from before it was deleted.
    let gone = Message {
        body: None,
        deleted_at: Some(3),
        ..message(5, "theo")
    };
    assert!(search.receive(&gone));
    assert!(!search.receive(&body(5, "text after all", 2)));
    assert_eq!(seqs(&search), [7_i64, 2, 1]);
}

/// The list doesn't grow without an end, and nothing is lost between two pages.
#[test]
fn a_full_page_stays_a_page() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=60, false, false));
    let mut search = Search::default();
    let Some(Find::Ask { ask, .. }) = device.find(&mut search, "text") else {
        panic!("a question")
    };
    let found: Vec<Message> = (11..=60).rev().map(|seq| message(seq, "theo")).collect();
    search.answered(ask, Ok(json!(found).to_string()));
    assert!(search.receive(&message(70, "theo")));
    // This one comes with the next page.
    assert!(!search.receive(&message(5, "theo")));
    let ends = |search: &Search| {
        let (first, last) = (search.messages.first(), search.messages.last());
        (search.messages.len(), first.unwrap().seq, last.unwrap().seq)
    };
    assert_eq!(ends(&search), (50, 70, 12));
    let more = search.more();
    let Some(Find::Ask { question, .. }) = device.look(&mut search, more) else {
        panic!("a question")
    };
    let Question::MessagesById(asked) = question else {
        panic!("{question:?}")
    };
    assert_eq!((asked.messages.len(), &asked.messages[0]), (11, &id("m11")));
}

/// The device knows both channels from before, and `d` has something new.
#[test]
fn a_channel_with_changes_comes_before_the_busiest() {
    let mut index = Index::default();
    index.known(vec![(id("c"), 100), (id("d"), 5)]);
    let channels = vec![(id("c"), Some(9)), (id("d"), Some(1)), (id("e"), None)];
    index.run(channels, BTreeSet::new(), NOW);
    let heads = json!([{"channel": "c", "head": 100}, {"channel": "d", "head": 6},
        {"channel": "e", "head": 3}]);
    let (wants, _) = index.headed(1, Ok(heads.to_string()), NOW);
    assert_eq!(wants, [Fill::Follow(id("d"))]);
}

/// Reading everything once can take many minutes.
#[test]
fn what_is_new_doesnt_wait_for_the_past() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=3, true, false));
    let mut index = Index::default();
    // A view keeps this one current.
    let open = BTreeSet::from([id("c")]);
    index.run(vec![(id("c"), None)], open, NOW);
    let (wants, _) = index.headed(1, heads(100), NOW);
    let asked = device.fill(&mut index, wants, NOW);
    assert!(matches!(asked[..], [Fill::Ask(2, _)]));
    let page = json!({"messages": [], "before": 1});
    index.answered(2, Ok(page.to_string()), NOW);
    let later = Now {
        ticks: 60_000,
        ..NOW
    };
    assert_eq!(index.tick(later).0, [Fill::Heads(3)]);
}

/// Everything on the first page has other words by now. That isn't the end of the results.
#[test]
fn a_page_without_results_leads_to_the_next_one() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=60, false, false));
    let mut search = Search::default();
    let Some(Find::Ask { ask, .. }) = device.find(&mut search, "text") else {
        panic!("a question")
    };
    let next = search.answered(ask, Ok("[]".into()));
    let Some(Find::Ask { ask, question }) = device.look(&mut search, next) else {
        panic!("it goes on by itself")
    };
    assert!(search.is_busy);
    assert!(matches!(question, Question::MessagesById(asked) if asked.messages.len() == 10));
    let answer = json!([message(10, "theo")]);
    assert_eq!(search.answered(ask, Ok(answer.to_string())), None);
    assert_eq!(search.messages, [message(10, "theo")]);
    assert!(!search.has_more() && !search.is_further);
}

/// Whoever has nothing yet can try again too.
#[test]
fn a_first_page_that_fails_can_be_asked_for_again() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=2, false, false));
    let mut search = Search::default();
    let Some(Find::Ask { ask, .. }) = device.find(&mut search, "text") else {
        panic!("a question")
    };
    search.answered(ask, Err(refusal(Code::Unavailable, None)));
    assert!(search.has_more());
    let again = search.more();
    let Some(Find::Ask { ask, .. }) = device.look(&mut search, again) else {
        panic!("a question")
    };
    let answer = json!([message(2, "theo"), message(1, "theo")]);
    search.answered(ask, Ok(answer.to_string()));
    assert_eq!(search.messages, [message(2, "theo"), message(1, "theo")]);
    assert!(search.problem.is_none() && !search.has_more());
}

#[test]
fn a_search_shows_only_what_the_server_still_gives() {
    let mut device = Device::new();
    device.snapshot(100, window(1..=60, false, false));
    let mut search = Search::default();
    let Some(Find::Ask { ask: early, .. }) = device.find(&mut search, "text") else {
        panic!("a question")
    };
    // Someone types on before the answer comes.
    let Some(Find::Ask { ask, question }) = device.find(&mut search, "text ") else {
        panic!("a question")
    };
    let Question::MessagesById(asked) = question else {
        panic!("{question:?}")
    };
    assert_eq!((asked.messages.len(), &asked.messages[0]), (50, &id("m60")));
    search.answered(early, Ok("[]".into()));
    assert!(search.is_busy && !search.is_done);
    let deleted = Message {
        deleted_at: Some(1),
        ..message(59, "theo")
    };
    // In any order, without those that this account can't read now.
    let answer = json!([message(58, "theo"), deleted, message(60, "theo")]);
    search.answered(ask, Ok(answer.to_string()));
    let seqs =
        |search: &Search| -> Vec<i64> { search.messages.iter().map(|one| one.seq).collect() };
    assert_eq!(seqs(&search), [60_i64, 58]);

    // The other ten. Without a connection for a moment, they are asked for again.
    for fails in [true, false] {
        let more = search.more();
        let Some(Find::Ask { ask, question }) = device.look(&mut search, more) else {
            panic!("a question")
        };
        assert!(matches!(question, Question::MessagesById(asked) if asked.messages.len() == 10));
        let answer = if fails {
            Err(refusal(Code::Unavailable, None))
        } else {
            Ok(json!([message(10, "theo"), message(1, "theo")]).to_string())
        };
        search.answered(ask, answer);
        assert_eq!(search.problem.is_some(), fails);
        assert_eq!(search.has_more(), fails);
        if fails {
            assert_eq!(seqs(&search), [60_i64, 58]);
        }
    }
    assert_eq!(seqs(&search), [60_i64, 58, 10, 1]);
    search.forget(&id("c"));
    assert!(search.messages.is_empty());
    assert!(search.find("  ", vec![id("c")]).is_none() && !search.is_done);
}
