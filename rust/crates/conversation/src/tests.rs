//! What the web client learned in its rounds with the real server, and what several views of
//! one conversation need. Everyone and everything here is made up.

use aulora_api::{
    Code, Failure, Id,
    chat::{Anchor, ChannelSnapshot, Mentions, Message, Quote, Unread, Window},
};
use aulora_api_client::{Link, News};
use aulora_client_chat::{Names, Unsent, mentions::READERS_STAY, text::Unsendable};
use serde_json::{Value, json};

use crate::*;

pub(crate) fn id(text: &str) -> Id {
    Id::new(text).unwrap()
}

pub(crate) fn message(seq: i64, author: &str) -> Message {
    Message {
        id: id(&format!("m{seq}")),
        channel: id("c"),
        seq,
        author: id(author),
        // Far apart, so that each has its name.
        at: seq * 600_000,
        body: Some(format!("text {seq}")),
        thread: None,
        reply_to: None,
        attachments: vec![],
        mentions: Mentions::default(),
        mentions_me: false,
        reactions: vec![],
        replies: None,
        edited_at: None,
        deleted_at: None,
        pinned_at: None,
        system: None,
    }
}

pub(crate) fn window(seqs: std::ops::RangeInclusive<i64>, older: bool, newer: bool) -> Window {
    Window {
        messages: seqs.map(|seq| message(seq, "theo")).collect(),
        older,
        newer,
    }
}

fn at(ticks: u64) -> Now {
    Now {
        ticks,
        server: 1_800_000_000_000 + ticks as i64,
    }
}

fn failure(code: Code) -> Failure {
    Failure {
        code,
        message: "No.".into(),
        retry_after_ms: None,
    }
}

fn snapshot(head: i64, window: Window, read: i64) -> News {
    News::Snapshot {
        stream: "chat:c".into(),
        head,
        data: serde_json::to_value(ChannelSnapshot { window, read }).unwrap(),
    }
}

fn event(seq: i64, message: &Message) -> News {
    News::Event {
        stream: "chat:c".into(),
        seq,
        kind: "message".into(),
        data: Some(serde_json::to_value(message).unwrap()),
    }
}

fn ready() -> News {
    News::Ready {
        stream: "chat:c".into(),
    }
}

/// A conversation with one view, which does with its rows only what it is told.
struct Screen {
    talk: Conversation,
    rows: Vec<Key>,
    wants: Vec<Want>,
    wake: Option<u64>,
}

impl Screen {
    fn new() -> Self {
        let (talk, first) = Conversation::new(id("c"), id("mira"));
        let asks = [Want::Draft(Slot::Channel), Want::Open, Want::Unfinished];
        assert_eq!(first.wants, asks);
        Self {
            talk,
            rows: vec![],
            wants: vec![],
            wake: None,
        }
    }

    /// With the messages of `window`, read up to `read`, and everything caught up.
    fn with(window: Window, read: i64) -> Self {
        let mut this = Self::new();
        this.run(|talk| talk.opened(None, at(0)));
        this.hear(&snapshot(100, window, read), 0);
        this.hear(&ready(), 0);
        this.wants.clear();
        this
    }

    fn run(&mut self, call: impl FnOnce(&mut Conversation) -> Out) {
        let out = call(&mut self.talk);
        for (place, change) in out.rows {
            if place != Place::Channel {
                continue;
            }
            match change {
                Change::Inserted { at, rows } => drop(self.rows.splice(at..at, rows)),
                Change::Changed { at, row } => {
                    assert_eq!(self.rows[at].id, row.id);
                    assert!(self.rows[at].revision < row.revision);
                    self.rows[at] = row;
                }
                Change::Removed { at, rows } => {
                    let gone = self.rows.drain(at..at + rows.len());
                    assert!(gone.map(|row| row.id).eq(rows));
                }
            }
        }
        // Following the changes always leads to what the conversation has.
        assert!(self.rows.iter().eq(self.talk.messages().keys()));
        self.wants.extend(out.wants);
        self.wake = out.wake;
    }

    fn hear(&mut self, news: &News, ticks: u64) {
        self.run(|talk| talk.hear(news, at(ticks)));
    }

    fn look(&mut self, last: i64, ticks: u64) {
        self.run(|talk| talk.look(1, Place::Channel, Some(last), at(ticks)));
    }

    fn tick(&mut self, ticks: u64) {
        self.run(|talk| talk.tick(at(ticks)));
    }

    fn answer(&mut self, ask: u64, answer: &Value) {
        let answer = Ok(answer.to_string());
        self.run(|talk| talk.answered(ask, answer, at(0)));
    }

    /// The last question, whatever else is wanted.
    fn asked(&self) -> (u64, Question) {
        let asks = self.wants.iter().rev().find_map(|want| match want {
            Want::Ask { ask, question } => Some((*ask, question.clone())),
            _ => None,
        });
        asks.expect("a question")
    }

    /// Up to where the reader is said to have read, each time that it was said.
    fn marks(&self) -> Vec<i64> {
        let marks = self.wants.iter().filter_map(|want| match want {
            Want::Change {
                act_on: Act::MarkRead(mark),
                ..
            } => Some(mark.seq),
            _ => None,
        });
        marks.collect()
    }

    fn spoken(&self) -> Vec<i64> {
        let spoken = self.wants.iter().filter_map(|want| match want {
            Want::Speak(message) => Some(message.seq),
            _ => None,
        });
        spoken.collect()
    }

    fn rescued(&self) -> Vec<(Slot, String)> {
        let rescued = self.wants.iter().filter_map(|want| match want {
            Want::Rescue(all) => Some(all.clone()),
            _ => None,
        });
        rescued.flatten().map(|one| (one.slot, one.text)).collect()
    }

    fn seqs(&self) -> Vec<i64> {
        self.rows.iter().map(|row| row.seq).collect()
    }

    /// Where the unread messages begin.
    fn fresh(&self) -> Option<i64> {
        let line = self.talk.messages();
        let mut rows = (0..line.len()).filter_map(|at| line.row(at));
        Some(rows.find(|row| row.fresh)?.message.seq)
    }

    fn act(&self) -> (u64, Act) {
        let acts = self.wants.iter().rev().find_map(|want| match want {
            Want::Change { act, act_on } => Some((*act, act_on.clone())),
            _ => None,
        });
        acts.expect("a change")
    }
}

// Rows.

#[test]
fn a_view_learns_of_each_row_that_differs_and_of_no_other() {
    let mut screen = Screen::with(window(3..=6, true, false), 6);
    let before = screen.rows.clone();
    screen.hear(&event(101, &message(7, "nina")), 0);
    assert_eq!(screen.seqs(), [3_i64, 4, 5, 6, 7]);
    // A reaction, for example.
    let changed = Message {
        edited_at: Some(1),
        ..message(4, "theo")
    };
    screen.hear(&event(102, &changed), 0);
    assert_eq!(screen.rows[0], before[0]);
    assert!(screen.rows[1].revision > before[1].revision);
    assert_eq!(screen.rows[2..4], before[2..]);

    // The stream has too much to catch up with. Only what differs is new.
    let before = screen.rows.clone();
    let mut fresh = window(5..=9, true, false);
    fresh.messages[2] = message(7, "nina");
    screen.hear(&snapshot(200, fresh, 6), 0);
    assert_eq!(screen.seqs(), [5_i64, 6, 7, 8, 9]);
    assert_eq!(screen.rows[..2], before[2..4]);
}

#[test]
fn a_row_changes_with_the_ones_around_it() {
    // Two messages of one author, a minute apart.
    let close = |seq: i64| Message {
        at: 1_000_000 + seq * 60_000,
        ..message(seq, "theo")
    };
    let one = Window {
        messages: vec![close(2)],
        older: true,
        newer: false,
    };
    let mut screen = Screen::with(one, 9);
    assert!(!screen.talk.messages().row(0).unwrap().joined);
    let before = screen.rows[0].clone();
    screen.run(|talk| talk.near_start(&Place::Channel, at(0)));
    let Some(Want::Older { ask, before: edge }) = screen.wants.pop() else {
        panic!("the device comes first")
    };
    assert_eq!(edge.seq, 2);
    let page = Window {
        messages: vec![close(1)],
        older: false,
        newer: false,
    };
    screen.run(|talk| talk.found_older(ask, Some(page), at(0)));
    assert!(screen.talk.messages().row(1).unwrap().joined);
    assert!(screen.rows[1].revision > before.revision);
}

// Reading.

#[test]
fn the_mark_moves_only_as_far_as_someone_has_really_seen() {
    let mut screen = Screen::with(window(1..=20, false, false), 5);
    assert_eq!(screen.fresh(), Some(6));
    screen.look(8, 1_000);
    assert_eq!(screen.wake, Some(500));
    // On the way past it.
    screen.look(12, 1_300);
    screen.tick(1_500);
    assert!(screen.marks().is_empty());
    assert_eq!(screen.wake, Some(300));
    screen.tick(1_800);
    assert_eq!((screen.marks(), screen.wake), (vec![12], None));
    // Neither further up nor when nobody looks.
    screen.look(9, 2_000);
    screen.look(20, 3_000);
    screen.run(|talk| talk.hide(1, at(3_100)));
    screen.tick(9_000);
    assert_eq!(screen.marks(), [12_i64]);
    // The line stays where they left off, until they come back.
    assert_eq!(screen.fresh(), Some(6));
    screen.look(12, 10_000);
    assert_eq!(screen.fresh(), Some(13));
}

#[test]
fn nothing_counts_as_read_before_it_is_known_where_someone_left_off() {
    let mut screen = Screen::new();
    // The device has messages, and the stream goes on from them without a snapshot.
    let kept = Some((90, window(1..=20, false, false)));
    screen.run(|talk| talk.opened(kept, at(0)));
    assert_eq!(screen.wants, [Want::Follow(Some(90))]);
    screen.look(20, 0);
    screen.tick(5_000);
    assert_eq!((screen.marks(), screen.wake), (vec![], None));
    screen.hear(&ready(), 5_000);
    let (ask, question) = screen.asked();
    assert!(matches!(question, Question::UnreadCounts(_)));
    let counts = Unread {
        channel: id("c"),
        read: 15,
        unread: 5,
        mentions: 0,
        mass_mentions: 0,
        threads: 0,
        last_at: None,
        last_seq: None,
        last_author: None,
        cursor: 90,
    };
    screen.answer(ask, &json!([counts]));
    assert_eq!(screen.fresh(), Some(16));
    screen.tick(5_100);
    assert_eq!(screen.marks(), [20_i64]);
}

#[test]
fn a_mark_that_is_on_its_way_isnt_taken_back_by_a_snapshot() {
    let mut screen = Screen::with(window(1..=20, false, false), 5);
    screen.look(20, 0);
    screen.tick(500);
    screen.hear(&snapshot(200, window(1..=21, false, false), 5), 600);
    screen.look(21, 700);
    screen.tick(1_200);
    assert_eq!(screen.marks(), [20_i64, 21]);
}

#[test]
fn what_was_read_on_another_device_is_read_here_too() {
    let read = |channel: &str, seq: i64| News::Event {
        stream: "user:mira".into(),
        seq,
        kind: "read".into(),
        data: Some(json!({"id": channel, "seq": seq})),
    };
    let counts = |read: i64| {
        json!([{"channel": "c", "read": read, "unread": 1, "mentions": 0, "massMentions": 0,
            "threads": 0, "lastAt": null, "lastAuthor": null, "cursor": 100}])
    };
    let mut screen = Screen::with(window(1..=20, false, false), 5);
    screen.look(8, 0);
    screen.hear(&read("d", 20), 100);
    screen.hear(&read("c", 15), 100);
    // The line stays while someone looks at it.
    assert_eq!(screen.fresh(), Some(6));
    let back = |screen: &mut Screen| {
        screen.run(|talk| talk.hide(1, at(200)));
        screen.look(8, 200);
        screen.fresh()
    };
    assert_eq!(back(&mut screen), Some(16));
    screen.hear(&read("c", 9), 300);
    assert_eq!(back(&mut screen), Some(16));

    // After a long break nobody says what was read in it.
    let mine = News::Snapshot {
        stream: "user:mira".into(),
        head: 50,
        data: json!({}),
    };
    screen.hear(&mine, 400);
    let (ask, question) = screen.asked();
    assert!(matches!(question, Question::UnreadCounts(_)));
    screen.answer(ask, &counts(18));
    assert_eq!(back(&mut screen), Some(19));

    // An answer that is older than what the other device said.
    let mut screen = Screen::new();
    let kept = Some((90, window(1..=20, false, false)));
    screen.run(|talk| talk.opened(kept, at(0)));
    screen.hear(&ready(), 0);
    let (ask, _) = screen.asked();
    screen.hear(&read("c", 18), 0);
    screen.answer(ask, &counts(15));
    assert_eq!(screen.fresh(), Some(19));
}

#[test]
fn only_what_arrives_while_someone_looks_is_read_out() {
    let mut screen = Screen::new();
    screen.run(|talk| talk.opened(Some((90, window(1..=3, false, false))), at(0)));
    screen.look(3, 0);
    // It was sent while this was away.
    screen.hear(&event(91, &message(4, "theo")), 0);
    screen.hear(&ready(), 0);
    assert!(screen.spoken().is_empty());
    screen.hear(&event(92, &message(5, "theo")), 0);
    screen.hear(&event(93, &message(6, "mira")), 0);
    assert_eq!(screen.spoken(), [5_i64]);
    // After a break, the same as at first.
    screen.hear(&News::Link(Link::Offline), 0);
    screen.hear(&News::Link(Link::Online), 0);
    screen.hear(&event(94, &message(7, "theo")), 0);
    screen.hear(&ready(), 0);
    screen.run(|talk| talk.hide(1, at(0)));
    screen.hear(&event(95, &message(8, "theo")), 0);
    assert_eq!(screen.spoken(), [5_i64]);
}

#[test]
fn a_reply_is_read_out_to_whoever_looks_at_its_thread() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let reply = |seq: i64, author: &str| Message {
        thread: Some(id("m1")),
        ..message(seq, author)
    };
    screen.run(|talk| talk.open_thread(id("m1"), at(0)));
    let (ask, _) = screen.asked();
    let found = json!({"root": message(1, "theo"), "following": false,
        "replies": {"messages": [], "older": false, "newer": false}});
    screen.answer(ask, &found);
    // It is open, and behind something else.
    screen.look(3, 0);
    screen.hear(&event(101, &reply(4, "theo")), 0);
    assert!(screen.spoken().is_empty());
    // Both beside each other, as on a computer. Nobody needs to hear their own words.
    let thread = Place::Thread(id("m1"));
    screen.run(|talk| talk.look(2, thread, Some(4), at(0)));
    screen.hear(&event(102, &reply(5, "theo")), 0);
    screen.hear(&event(103, &reply(6, "mira")), 0);
    screen.hear(&event(104, &message(7, "theo")), 0);
    assert_eq!(screen.spoken(), [5_i64, 7]);
    // The thread in front of its channel, as on a phone.
    screen.run(|talk| talk.hide(1, at(0)));
    screen.hear(&event(105, &message(8, "theo")), 0);
    screen.hear(&event(106, &reply(9, "theo")), 0);
    assert_eq!(screen.spoken(), [5_i64, 7, 9]);
}

#[test]
fn the_line_doesnt_run_ahead_of_someone_who_reads_along() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    screen.look(3, 0);
    screen.hear(&event(101, &message(4, "theo")), 0);
    assert_eq!(screen.fresh(), None);
    screen.run(|talk| talk.hide(1, at(0)));
    screen.hear(&event(102, &message(5, "theo")), 0);
    assert_eq!(screen.fresh(), Some(5));
}

// Losing the connection, and losing access.

#[test]
fn a_stream_that_only_waits_costs_nobody_anything() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    screen.run(|talk| talk.typed(Slot::Channel, "half a tho".into(), at(0)));
    let delayed = News::Delayed {
        stream: "chat:c".into(),
        error: failure(Code::Unavailable),
    };
    screen.hear(&delayed, 0);
    assert!(screen.talk.is_delayed() && !screen.talk.is_closed());
    // What comes before it goes on was missed, also with the connection still there.
    screen.look(3, 0);
    screen.hear(&event(101, &message(4, "theo")), 0);
    assert!(screen.spoken().is_empty());
    assert_eq!(screen.seqs(), [1_i64, 2, 3, 4]);
    assert_eq!(screen.talk.draft(&Slot::Channel), "half a tho");
    screen.hear(&ready(), 0);
    assert!(!screen.talk.is_delayed());
    screen.hear(&event(102, &message(5, "theo")), 0);
    assert_eq!(screen.spoken(), [5_i64]);
}

#[test]
fn lost_access_takes_everything_and_hands_over_the_words() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let root = id("m1");
    screen.run(|talk| talk.open_thread(root.clone(), at(0)));
    screen.run(|talk| talk.typed(Slot::Channel, "a thought".into(), at(0)));
    let slot = Slot::Thread(root.clone());
    screen.run(|talk| talk.typed(slot.clone(), "a reply".into(), at(0)));
    let waiting = Unsent {
        id: id("o1"),
        message: serde_json::from_value(json!({"channel": "c", "body": "on its way"})).unwrap(),
        copy: None,
        stream: "chat:c".into(),
        failed: None,
    };
    let other = Unsent {
        id: id("o2"),
        message: serde_json::from_value(json!({"channel": "d", "body": "elsewhere"})).unwrap(),
        copy: None,
        stream: "chat:d".into(),
        failed: None,
    };
    screen.talk.waits(&[waiting, other]);
    assert_eq!(screen.talk.unsent(&Place::Channel).count(), 1);
    screen.wants.clear();
    let closed = News::Closed {
        stream: "chat:c".into(),
        error: failure(Code::Denied),
    };
    screen.hear(&closed, 0);
    assert_eq!(
        screen.rescued(),
        [
            (Slot::Channel, "a thought".into()),
            (slot, "a reply".into()),
            (Slot::Channel, "on its way".into()),
        ]
    );
    assert_eq!(screen.wants.last(), Some(&Want::Keep(Keep::Purge)));
    let talk = &screen.talk;
    assert!(talk.is_closed() && screen.rows.is_empty() && talk.thread(&root).is_none());
    assert_eq!(talk.draft(&Slot::Channel), "");
    assert_eq!(talk.unsent(&Place::Channel).count(), 0);

    // Nothing brings any of it back.
    screen.wants.clear();
    screen.hear(&snapshot(300, window(1..=3, false, false), 3), 0);
    screen.run(|talk| talk.typed(Slot::Channel, "more".into(), at(0)));
    screen.run(|talk| talk.go_to(id("m2"), at(0)));
    screen.run(|talk| talk.opened(Some((1, window(1..=3, false, false))), at(0)));
    screen.run(|talk| talk.found_draft(Slot::Channel, "old".into(), at(0)));
    assert!(screen.rows.is_empty() && screen.wants.is_empty());
    assert_eq!(screen.talk.draft(&Slot::Channel), "");
}

// Writing.

#[test]
fn a_draft_is_kept_and_a_late_one_doesnt_undo_what_was_typed() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    screen.run(|talk| talk.found_draft(Slot::Channel, "from before".into(), at(0)));
    assert_eq!(screen.talk.draft(&Slot::Channel), "from before");
    screen.run(|talk| talk.typed(Slot::Channel, String::new(), at(0)));
    screen.run(|talk| talk.found_draft(Slot::Channel, "from before".into(), at(0)));
    assert_eq!(screen.talk.draft(&Slot::Channel), "");
    let kept = Want::Keep(Keep::Draft {
        slot: Slot::Channel,
        text: String::new(),
    });
    assert_eq!(screen.wants, [kept]);
}

/// What the device is told to keep as the draft of the channel, in order.
fn kept_drafts(screen: &Screen) -> Vec<&str> {
    let kept = screen.wants.iter().filter_map(|want| match want {
        Want::Keep(Keep::Draft { text, .. }) => Some(text.as_str()),
        _ => None,
    });
    kept.collect()
}

#[test]
fn shared_text_goes_below_a_draft_whenever_that_comes() {
    let add = |screen: &mut Screen, text: &str| {
        screen.run(|talk| talk.add_text(Slot::Channel, text.into(), at(0)));
    };
    let find = |screen: &mut Screen, text: &str| {
        screen.run(|talk| talk.found_draft(Slot::Channel, text.into(), at(0)));
    };
    // Later, and also if there is none.
    for (earlier, text) in [("from before", "from before\none\ntwo"), ("", "one\ntwo")] {
        let mut screen = Screen::with(window(1..=3, false, false), 3);
        add(&mut screen, "one");
        add(&mut screen, "two");
        assert!(screen.wants.is_empty());
        // A field that shows that it is empty hasn't written anything.
        screen.run(|talk| talk.typed(Slot::Channel, String::new(), at(0)));
        assert_eq!(screen.talk.draft(&Slot::Channel), "");
        find(&mut screen, earlier);
        assert_eq!(screen.talk.draft(&Slot::Channel), text);
        assert_eq!(kept_drafts(&screen), [text]);
        // It is there already.
        add(&mut screen, "three");
        assert_eq!(screen.talk.draft(&Slot::Channel), format!("{text}\nthree"));
    }
    // Someone writes in between, without knowing what is there.
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    add(&mut screen, "one");
    screen.run(|talk| talk.typed(Slot::Channel, "typed".into(), at(0)));
    find(&mut screen, "from before");
    let whole = "from before\ntyped\none";
    assert_eq!(screen.talk.draft(&Slot::Channel), whole);
    assert_eq!(kept_drafts(&screen), ["typed\none", whole]);
    // By now they know, so a late one brings nothing back.
    find(&mut screen, "from before");
    screen.run(|talk| talk.typed(Slot::Channel, "typed".into(), at(0)));
    find(&mut screen, "from before");
    assert_eq!(screen.talk.draft(&Slot::Channel), "typed");
}

#[test]
fn shared_text_asks_for_the_draft_of_a_closed_thread_once() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let slot = Slot::Thread(id("m1"));
    for text in ["one", "two"] {
        screen.run(|talk| talk.add_text(slot.clone(), text.into(), at(0)));
    }
    assert_eq!(screen.wants, [Want::Draft(slot.clone())]);
    screen.run(|talk| talk.found_draft(slot.clone(), "from before".into(), at(0)));
    assert_eq!(screen.talk.draft(&slot), "from before\none\ntwo");
}

#[test]
fn shared_text_is_handed_back_when_access_is_lost() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    screen.run(|talk| talk.add_text(Slot::Channel, "one".into(), at(0)));
    let closed = News::Closed {
        stream: "chat:c".into(),
        error: failure(Code::Denied),
    };
    screen.hear(&closed, 0);
    assert_eq!(screen.rescued(), [(Slot::Channel, "one".into())]);
    screen.wants.clear();
    screen.run(|talk| talk.add_text(Slot::Channel, "two".into(), at(0)));
    assert_eq!(screen.rescued(), [(Slot::Channel, "two".into())]);
}

#[test]
fn a_message_leaves_its_field_and_comes_back_if_it_cant_be_saved() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let (slot, names) = (Slot::Channel, Names::default());
    let send = |talk: &mut Conversation, own: &str| {
        talk.send(&Slot::Channel, id(own), None, &names, at(0))
    };
    assert_eq!(send(&mut screen.talk, "o1"), Err(Unsendable::Empty));
    screen.run(|talk| talk.typed(slot.clone(), "  hello \n".into(), at(0)));
    screen.run(|talk| talk.quote(slot.clone(), Some(&id("m2")), at(0)));
    screen.wants.clear();
    screen.run(|talk| send(talk, "o1").unwrap());
    let [
        Want::Signal(typing),
        Want::Send {
            message,
            slot: Some(Slot::Channel),
            ..
        },
        Want::Keep(Keep::Unfinished(_)),
        Want::End(Place::Channel),
    ] = &screen.wants[..]
    else {
        panic!("{:?}", screen.wants)
    };
    assert!(!typing.typing);
    // Completing a name leaves a space at the end. Those at the start can mean code.
    assert_eq!(message.body, "  hello");
    assert_eq!(message.reply_to, Some(id("m2")));
    assert_eq!(screen.talk.draft(&slot), "");
    assert!(screen.talk.quoted(&slot).is_none());

    screen.run(|talk| talk.typed(slot.clone(), "and more".into(), at(0)));
    screen.run(|talk| talk.saved(&id("o1"), Err("Too many.".into()), at(0)));
    // As they were typed.
    assert_eq!(screen.talk.draft(&slot), "  hello \n\nand more");
    // With what it replies to.
    assert_eq!(screen.talk.quoted(&slot).unwrap().id, id("m2"));
    assert_eq!(screen.wants.last(), Some(&Want::Tell("Too many.".into())));
}

#[test]
fn a_reply_can_go_to_the_channel_too() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let slot = Slot::Thread(id("m1"));
    screen.run(|talk| talk.open_thread(id("m1"), at(0)));
    screen.run(|talk| talk.typed(slot.clone(), "both".into(), at(0)));
    screen.wants.clear();
    let names = Names::default();
    let copy = Some(id("o2"));
    screen.run(|talk| talk.send(&slot, id("o1"), copy, &names, at(0)).unwrap());
    let sent: Vec<_> = screen
        .wants
        .iter()
        .filter_map(|want| match want {
            Want::Send { message, copy, .. } => Some((message.thread.clone(), copy.clone())),
            _ => None,
        })
        .collect();
    // One message with two IDs, so that the second one can wait for the first.
    assert_eq!(sent, [(Some(id("m1")), Some(id("o2")))]);
}

#[test]
fn an_edit_stays_until_the_server_has_it() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let (own, slot) = (id("m2"), Slot::Edit(id("m2")));
    screen.run(|talk| talk.start_edit(&own, at(0)));
    assert_eq!(screen.talk.draft(&slot), "text 2");
    screen.run(|talk| talk.typed(slot.clone(), "better ".into(), at(0)));
    screen.run(|talk| talk.save_edit(&own, at(0)).unwrap());
    let (act, edit) = screen.act();
    assert!(matches!(edit, Act::Correct(edit) if edit.body == "better"));
    let refused = Err(failure(Code::Unavailable));
    screen.run(|talk| talk.done(act, refused, at(0)));
    assert_eq!(screen.talk.draft(&slot), "better ");
    screen.run(|talk| talk.save_edit(&own, at(0)).unwrap());
    let (act, _) = screen.act();
    screen.run(|talk| talk.done(act, Ok(()), at(0)));
    assert_eq!(screen.talk.draft(&slot), "");

    // Someone else deletes a message while it is being changed.
    screen.run(|talk| talk.start_edit(&own, at(0)));
    screen.run(|talk| talk.typed(slot.clone(), "in vain".into(), at(0)));
    let deleted = Message {
        body: None,
        deleted_at: Some(1),
        ..message(2, "theo")
    };
    screen.hear(&event(101, &deleted), 0);
    assert_eq!(screen.rescued(), [(slot, "in vain".into())]);
}

/// The second message, as it is after somebody has changed it.
fn changed(body: &str, revision: i64) -> Message {
    Message {
        body: Some(body.into()),
        edited_at: Some(revision),
        ..message(2, "theo")
    }
}

/// Every other text that left for the server, and the revision that it goes over.
fn corrections(screen: &Screen) -> Vec<(String, Option<i64>)> {
    let acts = screen.wants.iter().filter_map(|want| match want {
        Want::Change {
            act_on: Act::Correct(edit),
            ..
        } => Some((edit.body.clone(), edit.seen)),
        _ => None,
    });
    acts.collect()
}

fn told(screen: &Screen) -> Vec<String> {
    let told = screen.wants.iter().filter_map(|want| match want {
        Want::Tell(what) => Some(what.clone()),
        _ => None,
    });
    told.collect()
}

fn save(screen: &mut Screen, text: &str) {
    let slot = Slot::Edit(id("m2"));
    screen.run(|talk| talk.typed(slot, text.into(), at(0)));
    screen.run(|talk| talk.save_edit(&id("m2"), at(0)).unwrap());
}

#[test]
fn an_edit_goes_over_what_someone_else_wrote_only_when_asked_twice() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let (own, slot) = (id("m2"), Slot::Edit(id("m2")));
    screen.run(|talk| talk.start_edit(&own, at(0)));
    screen.hear(&event(101, &changed("at eleven", 5)), 0);
    // The field keeps what this person began with.
    assert_eq!(screen.talk.draft(&slot), "text 2");
    save(&mut screen, "text two");
    assert!(corrections(&screen).is_empty());
    let said = told(&screen);
    assert!(
        said.len() == 1 && said[0].contains("“at eleven”"),
        "{said:?}"
    );
    assert_eq!(screen.talk.draft(&slot), "text two");
    // Now they know what it says.
    screen.run(|talk| talk.save_edit(&own, at(0)).unwrap());
    assert_eq!(corrections(&screen), [("text two".to_owned(), Some(5))]);
    let (act, _) = screen.act();
    screen.run(|talk| talk.done(act, Ok(()), at(0)));
    assert!(!screen.talk.has_draft(&slot));

    // The next one begins with the text as it is then.
    screen.hear(&event(102, &changed("text two", 6)), 0);
    screen.run(|talk| talk.start_edit(&own, at(0)));
    save(&mut screen, "text 2, again");
    let last = corrections(&screen).pop();
    assert_eq!(last, Some(("text 2, again".to_owned(), Some(6))));
}

#[test]
fn an_edit_that_the_server_refuses_shows_what_the_message_says_now() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let (own, slot) = (id("m2"), Slot::Edit(id("m2")));
    screen.run(|talk| talk.start_edit(&own, at(0)));
    save(&mut screen, "text two");
    assert_eq!(corrections(&screen), [("text two".to_owned(), Some(0))]);
    // The other edit was there first, and nothing here has heard of it.
    let refused = |screen: &mut Screen| {
        let (act, _) = screen.act();
        screen.run(|talk| talk.done(act, Err(failure(Code::Conflict)), at(0)));
        let (ask, question) = screen.asked();
        assert!(matches!(question, Question::MessagesById(_)));
        ask
    };
    let ask = refused(&mut screen);
    assert!(told(&screen).is_empty());
    screen.answer(ask, &json!([changed("at eleven", 5)]));
    let said = told(&screen);
    assert!(
        said.len() == 1 && said[0].contains("“at eleven”"),
        "{said:?}"
    );
    assert_eq!(corrections(&screen).len(), 1);
    assert_eq!(screen.talk.draft(&slot), "text two");
    screen.run(|talk| talk.save_edit(&own, at(0)).unwrap());
    let last = corrections(&screen).pop();
    assert_eq!(last, Some(("text two".to_owned(), Some(5))));

    // It was deleted by then.
    let ask = refused(&mut screen);
    let gone = Message {
        body: None,
        deleted_at: Some(7),
        ..message(2, "theo")
    };
    screen.answer(ask, &json!([gone]));
    assert_eq!(screen.rescued(), [(slot, "text two".into())]);
}

#[test]
fn an_edit_goes_over_ones_own_from_a_moment_ago_without_a_question() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let (own, slot) = (id("m2"), Slot::Edit(id("m2")));
    screen.run(|talk| talk.start_edit(&own, at(0)));
    save(&mut screen, "first");
    let (first, _) = screen.act();
    // The server has the first one before it reads this, and its event is late.
    save(&mut screen, "second");
    let (second, _) = screen.act();
    screen.run(|talk| talk.done(first, Ok(()), at(0)));
    assert_eq!(screen.talk.draft(&slot), "second");
    screen.run(|talk| talk.done(second, Err(failure(Code::Conflict)), at(0)));
    let (ask, _) = screen.asked();
    screen.answer(ask, &json!([changed("first", 5)]));
    let last = corrections(&screen).pop();
    assert_eq!(last, Some(("second".to_owned(), Some(5))));
    assert!(told(&screen).is_empty());

    // The same when the event was quicker than the next save.
    screen.hear(&event(101, &changed("second", 6)), 0);
    save(&mut screen, "third");
    let last = corrections(&screen).pop();
    assert_eq!(last, Some(("third".to_owned(), Some(6))));
    assert!(told(&screen).is_empty());
}

#[test]
fn an_edit_from_before_a_restart_knows_what_it_goes_over() {
    let mut first = window(1..=3, false, false);
    first.messages[1] = changed("at ten", 4);
    let mut screen = Screen::with(first.clone(), 3);
    screen.run(|talk| talk.start_edit(&id("m2"), at(0)));
    let slot = Slot::Edit(id("m2"));
    screen.run(|talk| talk.typed(slot, "at 10".into(), at(0)));
    // As the store has it.
    let kept = serde_json::to_string(&unfinished(&screen)).unwrap();
    let kept: Unfinished = serde_json::from_str(&kept).unwrap();

    let again = |now: Window| {
        let mut again = Screen::new();
        again.run(|talk| talk.opened(None, at(0)));
        again.run(|talk| talk.found_unfinished(&kept, at(0)));
        again.hear(&snapshot(100, now, 3), 0);
        again.hear(&ready(), 0);
        again.run(|talk| talk.save_edit(&id("m2"), at(0)).unwrap());
        (corrections(&again), told(&again).len())
    };
    assert_eq!(again(first.clone()), (vec![("at 10".into(), Some(4))], 0));
    // Somebody changed it while this was closed.
    first.messages[1] = changed("at eleven", 5);
    assert_eq!(again(first), (vec![], 1));
}

/// What the device is told to keep of what someone is in the middle of.
fn unfinished(screen: &Screen) -> Unfinished {
    let kept = screen.wants.iter().rev().find_map(|want| match want {
        Want::Keep(Keep::Unfinished(kept)) => Some(kept.clone()),
        _ => None,
    });
    kept.expect("something unfinished")
}

#[test]
fn an_edit_from_before_stays_when_another_one_was_begun_first() {
    let before = Unfinished::new(
        vec![(id("m3"), "text 3, once more".into())],
        std::iter::empty(),
    );
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let edits = |screen: &Screen| {
        let mut edits = unfinished(screen).edits;
        edits.sort();
        edits
    };
    screen.run(|talk| talk.start_edit(&id("m2"), at(0)));
    screen.run(|talk| talk.start_edit(&id("m3"), at(0)));
    // The device says only now what it had. Nobody has changed the second one yet.
    screen.run(|talk| talk.found_unfinished(&before, at(0)));
    let wanted = [
        (id("m2"), "text 2".to_owned()),
        (id("m3"), "text 3, once more".to_owned()),
    ];
    assert_eq!(edits(&screen), wanted);
    assert_eq!(screen.talk.draft(&Slot::Edit(id("m3"))), wanted[1].1);
}

#[test]
fn an_edit_and_a_quote_are_there_again_after_a_restart() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let (edit, slot) = (Slot::Edit(id("m2")), Slot::Channel);
    screen.run(|talk| talk.start_edit(&id("m2"), at(0)));
    screen.run(|talk| talk.typed(edit.clone(), "better".into(), at(0)));
    screen.run(|talk| talk.quote(slot.clone(), Some(&id("m3")), at(0)));
    let kept = unfinished(&screen);

    let mut again = Screen::new();
    // The device has only the newest message.
    again.run(|talk| talk.opened(Some((90, window(3..=3, true, false))), at(0)));
    again.run(|talk| talk.found_unfinished(&kept, at(0)));
    assert_eq!(again.talk.draft(&edit), "better");
    assert!(again.talk.edits().eq([&id("m2")]));
    assert_eq!(again.talk.quoted(&slot).unwrap().id, id("m3"));

    // Now it doesn't have the message at all, and the server does.
    let mut again = Screen::new();
    again.run(|talk| talk.opened(None, at(0)));
    again.run(|talk| talk.found_unfinished(&kept, at(0)));
    assert!(again.talk.awaits_quote(&slot) && again.talk.quoted(&slot).is_none());
    let asks = |screen: &Screen| {
        let asks = screen.wants.iter().filter(|want| {
            matches!(
                want,
                Want::Ask {
                    question: Question::MessagesById(_),
                    ..
                }
            )
        });
        asks.count()
    };
    assert_eq!(asks(&again), 0);
    again.hear(&snapshot(100, window(8..=9, true, false), 9), 0);
    again.hear(&ready(), 0);
    let (ask, _) = again.asked();
    assert_eq!(asks(&again), 1);
    again.answer(ask, &json!([message(3, "theo")]));
    assert_eq!(again.talk.quoted(&slot).unwrap().id, id("m3"));
    assert!(!again.talk.awaits_quote(&slot));
}

#[test]
fn a_reply_that_leaves_early_still_replies_to_the_same_message() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let slot = Slot::Channel;
    screen.run(|talk| talk.quote(slot.clone(), Some(&id("m3")), at(0)));
    let kept = unfinished(&screen);
    let mut again = Screen::new();
    again.run(|talk| talk.opened(None, at(0)));
    again.run(|talk| talk.found_unfinished(&kept, at(0)));
    again.run(|talk| talk.typed(slot.clone(), "yes".into(), at(0)));
    let names = Names::default();
    again.run(|talk| talk.send(&slot, id("o1"), None, &names, at(0)).unwrap());
    let replies: Vec<_> = again
        .wants
        .iter()
        .filter_map(|want| match want {
            Want::Send { message, .. } => Some(message.reply_to.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(replies, [Some(id("m3"))]);
    assert_eq!(unfinished(&again), Unfinished::default());
}

#[test]
fn what_was_deleted_meanwhile_gives_the_words_back() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    screen.run(|talk| talk.start_edit(&id("m2"), at(0)));
    screen.run(|talk| talk.quote(Slot::Channel, Some(&id("m2")), at(0)));
    let kept = unfinished(&screen);
    let mut again = Screen::new();
    again.run(|talk| talk.opened(Some((90, window(1..=3, false, false))), at(0)));
    again.run(|talk| talk.found_unfinished(&kept, at(0)));
    let mut now = window(1..=3, false, false);
    now.messages[1].body = None;
    now.messages[1].deleted_at = Some(1);
    again.hear(&snapshot(100, now, 3), 0);
    let words = (Slot::Edit(id("m2")), "text 2".to_owned());
    assert_eq!(again.rescued(), [words]);
    assert!(again.talk.quoted(&Slot::Channel).is_none());
    assert_eq!(unfinished(&again), Unfinished::default());
}

// Pages, jumps and threads.

#[test]
fn an_answer_for_a_list_that_is_gone_joins_no_other() {
    let mut screen = Screen::with(window(50..=60, true, false), 60);
    screen.run(|talk| talk.near_start(&Place::Channel, at(0)));
    let Some(Want::Older { ask: late, .. }) = screen.wants.pop() else {
        panic!("a page")
    };
    // This device doesn't have it, and the server is slow.
    screen.run(|talk| talk.found_older(late, None, at(0)));
    assert!(matches!(screen.asked().1, Question::History(_)));
    let jump = message(12, "theo");
    screen.run(|talk| talk.go_to(jump.id.clone(), at(0)));
    let (ask, _) = screen.asked();
    let found = json!({"message": jump, "root": null, "window": window(10..=15, true, true)});
    screen.answer(ask, &found);
    let show = Want::Show {
        place: Place::Channel,
        message: jump.id,
    };
    assert_eq!(screen.wants.last(), Some(&show));
    screen.run(|talk| talk.near_start(&Place::Channel, at(0)));
    screen.answer(late, &json!(window(40..=49, true, false)));
    assert_eq!(screen.seqs(), [10_i64, 11, 12, 13, 14, 15]);
    // What the server said was right all the same, so the device keeps it.
    assert!(matches!(
        screen.wants.last(),
        Some(Want::Keep(Keep::Page { as_of: 100, .. }))
    ));
    // New messages don't show up in the middle of old ones.
    screen.hear(&event(101, &message(61, "theo")), 0);
    assert_eq!(screen.rows.len(), 6);
    assert!(screen.talk.messages().has_newer());
}

#[test]
fn a_deletion_isnt_undone_by_an_answer_that_is_older() {
    let mut screen = Screen::with(window(50..=60, true, false), 60);
    screen.run(|talk| talk.go_to(id("m12"), at(0)));
    let (ask, _) = screen.asked();
    let deleted = Message {
        body: None,
        deleted_at: Some(1),
        ..message(13, "theo")
    };
    screen.hear(&event(101, &deleted), 0);
    let found = json!({"message": message(12, "theo"), "root": null,
        "window": window(10..=15, true, true)});
    screen.answer(ask, &found);
    assert_eq!(screen.talk.messages().row(3).unwrap().message, &deleted);
}

#[test]
fn only_the_last_question_for_a_list_takes_its_place() {
    let mut screen = Screen::with(window(10..=15, true, true), 100);
    let newest = |screen: &mut Screen| {
        screen.run(|talk| talk.newest(&Place::Channel, at(0)));
        screen.asked().0
    };
    // Twice, before either has an answer. The server reads both up to 100.
    let (first, second) = (newest(&mut screen), newest(&mut screen));
    screen.hear(&event(101, &message(101, "theo")), 0);
    let deleted = Message {
        body: None,
        deleted_at: Some(1),
        ..message(99, "theo")
    };
    screen.hear(&event(102, &deleted), 0);
    let page = json!(window(98..=100, true, false));
    screen.answer(first, &page);
    assert_eq!(screen.seqs(), (10..=15).collect::<Vec<i64>>());
    screen.answer(second, &page);
    assert_eq!(screen.seqs(), [98_i64, 99, 100, 101]);
    assert_eq!(screen.talk.messages().row(1).unwrap().message, &deleted);
    screen.hear(&event(103, &message(102, "theo")), 0);
    assert_eq!(screen.seqs(), [98_i64, 99, 100, 101, 102]);
}

#[test]
fn an_answer_from_before_a_snapshot_doesnt_take_its_place() {
    let mut screen = Screen::with(window(50..=60, true, false), 60);
    screen.run(|talk| talk.go_to(id("m12"), at(0)));
    let (late, _) = screen.asked();
    screen.hear(&snapshot(200, window(150..=160, true, false), 160), 0);
    let found = json!({"message": message(12, "theo"), "root": null,
        "window": window(10..=15, true, true)});
    screen.answer(late, &found);
    assert_eq!(screen.seqs(), (150..=160).collect::<Vec<i64>>());
    // It is looked for again after that, because someone still wants to go there.
    screen.hear(&ready(), 0);
    let (ask, question) = screen.asked();
    assert!(ask != late && matches!(question, Question::Locate(_)));
    screen.answer(ask, &found);
    assert_eq!(screen.seqs(), [10_i64, 11, 12, 13, 14, 15]);
}

#[test]
fn a_thread_shows_the_answer_to_its_last_question() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    let reply = |seq: i64| Message {
        thread: Some(id("m1")),
        ..message(seq, "theo")
    };
    let thread = |replies: Vec<Message>| {
        json!({"root": message(1, "theo"), "following": false,
            "replies": {"messages": replies, "older": false, "newer": false}})
    };
    let shown = |screen: &Screen| {
        let line = &screen.talk.thread(&id("m1")).unwrap().line;
        line.keys().map(|key| key.seq).collect::<Vec<i64>>()
    };
    screen.run(|talk| talk.open_thread(id("m1"), at(0)));
    let (first, _) = screen.asked();
    // Too much was missed, so nobody says that there is a new reply.
    screen.hear(&snapshot(200, window(1..=3, false, false), 3), 0);
    let (second, question) = screen.asked();
    assert!(first != second && matches!(question, Question::GetThread(_)));
    screen.answer(second, &thread(vec![reply(4), reply(5)]));
    screen.answer(first, &thread(vec![reply(4)]));
    assert_eq!(shown(&screen), [4_i64, 5]);
}

#[test]
fn a_message_is_looked_for_once_the_channel_is_here() {
    let mut screen = Screen::new();
    screen.run(|talk| talk.opened(None, at(0)));
    screen.wants.clear();
    screen.run(|talk| talk.go_to(id("m12"), at(0)));
    screen.hear(&snapshot(100, window(50..=60, true, false), 60), 0);
    // It would come before the snapshot, which replaces everything.
    let asks = |want: &Want| matches!(want, Want::Ask { .. });
    assert!(!screen.wants.iter().any(asks));
    screen.hear(&ready(), 0);
    let (ask, question) = screen.asked();
    assert!(matches!(question, Question::Locate(found) if found.message == id("m12")));
    let found = json!({"message": message(12, "theo"), "root": null,
        "window": window(10..=15, true, true)});
    screen.answer(ask, &found);
    assert_eq!(screen.seqs(), [10_i64, 11, 12, 13, 14, 15]);
    // Only once.
    screen.wants.clear();
    screen.hear(&ready(), 0);
    assert!(!screen.wants.iter().any(asks));
}

#[test]
fn a_link_to_a_reply_opens_its_thread_there() {
    let mut screen = Screen::with(window(50..=60, true, false), 60);
    let root = message(55, "theo");
    let reply = Message {
        thread: Some(root.id.clone()),
        ..message(58, "nina")
    };
    screen.run(|talk| talk.go_to(id("elsewhere"), at(0)));
    let (ask, _) = screen.asked();
    let found = json!({"message": reply, "root": root, "window": window(50..=60, true, false)});
    screen.answer(ask, &found);
    let (ask, question) = screen.asked();
    let Question::GetThread(question) = question else {
        panic!("{question:?}")
    };
    assert_eq!(question.thread, root.id);
    let replies = Window {
        messages: vec![reply.clone()],
        older: false,
        newer: false,
    };
    let view = json!({"root": root, "replies": replies, "following": true});
    screen.answer(ask, &view);
    let place = Place::Thread(root.id.clone());
    let show = Want::Show {
        place: place.clone(),
        message: reply.id,
    };
    assert_eq!(screen.wants.last(), Some(&show));
    let thread = screen.talk.thread(&root.id).unwrap();
    assert!(thread.following && thread.line.len() == 1);
    assert_eq!(thread.root.as_ref(), Some(&root));

    // A mention in it is seen like a message of the channel.
    screen.run(|talk| talk.look(2, place, Some(58), at(0)));
    screen.tick(500);
    assert!(matches!(screen.act().1, Act::SeeThread(seen) if seen.seq == 58));
    // After a gap its replies can be missing too.
    screen.hear(&snapshot(300, window(50..=60, true, false), 60), 600);
    assert!(matches!(screen.asked().1, Question::GetThread(_)));
}

/// As from a notice: the thread is open, and newer replies fill what is loaded of it.
#[test]
fn a_reply_further_up_is_found_in_its_open_thread() {
    let root = message(55, "theo");
    let reply = |seq| Message {
        thread: Some(root.id.clone()),
        ..message(seq, "nina")
    };
    let view = |replies: Vec<Message>, older| {
        let replies = Window {
            messages: replies,
            older,
            newer: !older,
        };
        json!({"root": root, "replies": replies, "following": true})
    };
    let wanted = reply(58);
    let place = Place::Thread(root.id.clone());
    let show = Want::Show {
        place: place.clone(),
        message: wanted.id.clone(),
    };
    let mut screen = Screen::with(window(50..=60, true, false), 60);
    screen.run(|talk| talk.open_thread(root.id.clone(), at(0)));
    let (ask, _) = screen.asked();
    screen.answer(ask, &view(vec![reply(90), reply(91)], true));
    let (own, target) = (root.id.clone(), wanted.id.clone());
    screen.run(|talk| talk.go_to_reply(own, target, at(0)));
    let (ask, question) = screen.asked();
    assert!(matches!(&question, Question::Locate(one) if one.message == wanted.id));
    let found = json!({"message": wanted, "root": root, "window": window(50..=60, true, false)});
    screen.answer(ask, &found);
    let (ask, question) = screen.asked();
    assert!(matches!(&question, Question::GetThread(one) if one.from == Anchor::Around(58)));
    screen.answer(ask, &view(vec![wanted.clone(), reply(59)], false));
    assert_eq!(screen.wants.last(), Some(&show));
    // The channel behind it didn't move, or the app would open that over the thread.
    let moved = |want: &Want| {
        matches!(
            want,
            Want::Show {
                place: Place::Channel,
                ..
            }
        )
    };
    assert!(!screen.wants.iter().any(moved));

    // It is there now, so nobody has to be asked.
    screen.wants.clear();
    let (own, target) = (root.id.clone(), wanted.id.clone());
    screen.run(|talk| talk.go_to_reply(own, target, at(0)));
    assert_eq!(screen.wants, [show]);
}

#[test]
fn kept_messages_learn_what_they_quote() {
    let quoting = Message {
        reply_to: Some(Quote {
            id: id("m1"),
            author: id("theo"),
            excerpt: Some(String::new()),
        }),
        ..message(9, "nina")
    };
    let mut screen = Screen::new();
    let kept = Window {
        messages: vec![quoting],
        older: true,
        newer: false,
    };
    screen.run(|talk| talk.opened(Some((90, kept)), at(0)));
    let (ask, _) = screen.asked();
    screen.answer(ask, &json!([message(1, "theo")]));
    let row = screen.talk.messages().row(0).unwrap();
    let quote = row.message.reply_to.as_ref().unwrap();
    assert_eq!(quote.excerpt.as_deref(), Some("text 1"));
    assert_eq!(screen.seqs(), [9_i64]);
}

#[test]
fn a_quote_that_changes_while_it_is_asked_for_stays_as_it_is_now() {
    let mut quoting = message(9, "nina");
    quoting.reply_to = Some(Quote {
        id: id("m1"),
        author: id("theo"),
        excerpt: Some(String::new()),
    });
    let kept = Window {
        messages: vec![message(1, "theo"), quoting],
        older: true,
        newer: false,
    };
    let mut screen = Screen::new();
    screen.run(|talk| talk.opened(Some((90, kept)), at(0)));
    let (ask, _) = screen.asked();
    let mut changed = message(1, "theo");
    changed.body = Some("changed".into());
    screen.hear(&event(91, &changed), 0);
    screen.answer(ask, &json!([message(1, "theo")]));
    let line = screen.talk.messages();
    assert_eq!(line.row(0).unwrap().message, &changed);
    let quote = line.row(1).unwrap().message.reply_to.as_ref().unwrap();
    assert_eq!(quote.excerpt.as_deref(), Some("changed"));
}

#[test]
fn pins_come_newest_first_and_stay_current() {
    let mut screen = Screen::with(window(1..=9, false, false), 9);
    let pinned = |seq: i64, at: i64| Message {
        pinned_at: Some(at),
        ..message(seq, "theo")
    };
    screen.run(|talk| talk.pins(false, at(0)));
    let (ask, _) = screen.asked();
    screen.answer(ask, &json!({"items": [pinned(3, 30)], "next": null}));
    screen.hear(&event(101, &pinned(2, 40)), 0);
    let ids = |screen: &Screen| -> Vec<i64> {
        let pins = &screen.talk.pinned().messages;
        pins.iter().map(|one| one.seq).collect()
    };
    assert_eq!(ids(&screen), [2_i64, 3]);
    screen.hear(&event(102, &message(3, "theo")), 0);
    assert_eq!(ids(&screen), [2_i64]);
}

#[test]
fn a_late_page_of_pins_doesnt_undo_what_happened_meanwhile() {
    let mut screen = Screen::with(window(1..=9, false, false), 9);
    let pinned = |seq: i64, at: i64| Message {
        pinned_at: Some(at),
        ..message(seq, "theo")
    };
    let ids = |screen: &Screen| -> Vec<i64> {
        let pins = &screen.talk.pinned().messages;
        pins.iter().map(|one| one.seq).collect()
    };
    screen.run(|talk| talk.pins(false, at(0)));
    let (ask, _) = screen.asked();
    screen.hear(&event(101, &message(3, "theo")), 0);
    screen.hear(&event(102, &pinned(4, 40)), 0);
    // The server read it before both.
    let page = json!({"items": [pinned(3, 30), pinned(2, 20)], "next": null});
    screen.answer(ask, &page);
    assert_eq!(ids(&screen), [4_i64, 2]);
    // The events were too many, so nobody says which pins have changed.
    screen.hear(&snapshot(200, window(1..=9, false, false), 9), 0);
    let (ask, question) = screen.asked();
    assert!(matches!(question, Question::Pins(_)));
    screen.answer(ask, &json!({"items": [pinned(2, 20)], "next": null}));
    assert_eq!(ids(&screen), [2_i64]);
}

#[test]
fn the_first_pins_from_before_a_snapshot_are_asked_for_again() {
    let mut screen = Screen::with(window(1..=9, false, false), 9);
    let pinned = |seq: i64| Message {
        pinned_at: Some(seq),
        ..message(seq, "theo")
    };
    let ids = |screen: &Screen| -> Vec<i64> {
        let pins = &screen.talk.pinned().messages;
        pins.iter().map(|one| one.seq).collect()
    };
    screen.run(|talk| talk.pins(false, at(0)));
    let (late, _) = screen.asked();
    screen.hear(&snapshot(200, window(1..=9, false, false), 9), 0);
    let (ask, question) = screen.asked();
    assert!(ask != late && matches!(question, Question::Pins(_)));
    screen.answer(
        late,
        &json!({"items": [pinned(3), pinned(2)], "next": null}),
    );
    assert!(!screen.talk.pinned().is_loaded);
    screen.answer(ask, &json!({"items": [pinned(2)], "next": null}));
    assert_eq!(ids(&screen), [2_i64]);

    // The same if they lose the channel meanwhile, and have it back.
    let mut screen = Screen::with(window(1..=9, false, false), 9);
    screen.run(|talk| talk.pins(false, at(0)));
    let closed = News::Closed {
        stream: "chat:c".into(),
        error: failure(Code::Denied),
    };
    screen.hear(&closed, 0);
    screen.run(Conversation::ask_again);
    screen.hear(&snapshot(200, window(1..=9, false, false), 9), 0);
    assert!(matches!(screen.asked().1, Question::Pins(_)));
}

#[test]
fn an_answer_about_a_thread_doesnt_undo_what_was_chosen_since() {
    let answer = |following: bool| {
        json!({"root": message(1, "theo"), "following": following,
            "replies": {"messages": [], "older": false, "newer": false}})
    };
    let following = |screen: &Screen| screen.talk.thread(&id("m1")).unwrap().following;
    let opened = || {
        let mut screen = Screen::with(window(1..=3, false, false), 3);
        screen.run(|talk| talk.open_thread(id("m1"), at(0)));
        let (ask, _) = screen.asked();
        (screen, ask)
    };
    // They reply on another device, and follow it from then on.
    let (mut screen, ask) = opened();
    let reply = Message {
        thread: Some(id("m1")),
        ..message(4, "mira")
    };
    screen.hear(&event(101, &reply), 0);
    screen.answer(ask, &answer(false));
    assert!(following(&screen));

    // They leave it here.
    let (mut screen, ask) = opened();
    screen.run(|talk| talk.follow_thread(id("m1"), false, at(0)));
    let (act, _) = screen.act();
    screen.run(|talk| talk.done(act, Ok(()), at(0)));
    screen.answer(ask, &answer(true));
    assert!(!following(&screen));

    // Without either, the server says it.
    let (mut screen, ask) = opened();
    screen.answer(ask, &answer(true));
    assert!(following(&screen));
}

#[test]
fn a_message_that_a_draft_replies_to_stays_as_it_is_now() {
    let quotes = || std::iter::once((Slot::Channel, id("m1")));
    let mut screen = Screen::with(window(5..=9, true, false), 9);
    let found = Unfinished::new(vec![], quotes());
    screen.run(|talk| talk.found_unfinished(&found, at(0)));
    let (ask, question) = screen.asked();
    assert!(matches!(question, Question::MessagesById(_)));
    let changed = Message {
        body: Some("changed".into()),
        edited_at: Some(9),
        ..message(1, "theo")
    };
    screen.hear(&event(101, &changed), 0);
    screen.answer(ask, &json!([message(1, "theo")]));
    assert_eq!(screen.talk.quoted(&Slot::Channel), Some(&changed));

    // Too much was missed, so the answer from before says nothing.
    let mut screen = Screen::with(window(5..=9, true, false), 9);
    screen.run(|talk| talk.found_unfinished(&found, at(0)));
    let (late, _) = screen.asked();
    screen.hear(&snapshot(200, window(5..=9, true, false), 9), 0);
    screen.answer(late, &json!([message(1, "theo")]));
    assert_eq!(screen.talk.quoted(&Slot::Channel), None);
    screen.hear(&ready(), 0);
    let (ask, _) = screen.asked();
    assert_ne!(ask, late);
    screen.answer(ask, &json!([changed]));
    assert_eq!(screen.talk.quoted(&Slot::Channel), Some(&changed));
}

#[test]
fn who_can_be_named_is_asked_again_after_a_while() {
    let mut screen = Screen::with(window(1..=1, false, false), 1);
    let asks = |screen: &mut Screen, ticks: u64| {
        screen.wants.clear();
        screen.run(|talk| talk.ask_readers(at(ticks)));
        let asked = screen.wants.iter().any(|want| {
            matches!(want, Want::Ask { question, .. } if matches!(question, Question::Readers(_)))
        });
        asked.then(|| screen.asked().0)
    };
    let first = asks(&mut screen, 1).unwrap();
    // Never two at a time, however long the first takes.
    assert_eq!(asks(&mut screen, READERS_STAY + 1), None);
    screen.answer(first, &json!(["mira", "theo"]));
    assert_eq!(asks(&mut screen, READERS_STAY), None);
    let second = asks(&mut screen, READERS_STAY + 1).unwrap();
    // Whoever is known can be named meanwhile, and also if there is no answer.
    let known = [id("mira"), id("theo")];
    assert_eq!(screen.talk.readers(), Some(&known[..]));
    let refused = Err(failure(Code::Unavailable));
    screen.run(|talk| talk.answered(second, refused, at(READERS_STAY + 1)));
    assert_eq!(screen.talk.readers(), Some(&known[..]));
    let third = asks(&mut screen, READERS_STAY + 2).unwrap();
    screen.answer(third, &json!(["mira", "theo", "nina"]));
    assert_eq!(screen.talk.readers().unwrap().len(), 3);
    // Nobody knows who came during a break.
    assert_eq!(asks(&mut screen, READERS_STAY + 3), None);
    screen.hear(&News::Link(Link::Offline), 0);
    assert!(asks(&mut screen, READERS_STAY + 3).is_some());
}

#[test]
fn a_thread_that_couldnt_be_loaded_is_asked_for_again_with_the_connection() {
    let mut screen = Screen::with(window(1..=3, false, false), 3);
    screen.hear(&News::Link(Link::Offline), 0);
    screen.run(|talk| talk.open_thread(id("m1"), at(0)));
    let (ask, _) = screen.asked();
    screen.run(|talk| talk.answered(ask, Err(failure(Code::Unavailable)), at(0)));
    let problem = |screen: &Screen| screen.talk.thread(&id("m1")).unwrap().problem.is_some();
    assert!(problem(&screen));
    screen.wants.clear();
    // The stream goes on from where it was, so no snapshot asks for it.
    screen.hear(&ready(), 0);
    assert!(!problem(&screen));
    let (again, question) = screen.asked();
    assert!(again != ask && matches!(question, Question::GetThread(_)));
    // Only once, as long as it is on its way.
    screen.wants.clear();
    screen.hear(&ready(), 0);
    assert!(screen.wants.is_empty(), "{:?}", screen.wants);
}
