//! What the notebook decides, told by hand.

use aulora_api::{
    Code, Failure, Id,
    access::{Cursor, Me, Permission, Permissions},
    notes::{
        DeleteNote, Folder, Library, Note, NoteChange, NoteHit, NotePage, NoteSummary, NoteText,
        Revision, RevisionAction, RevisionEntry, SearchPage, Tag, UpdateNote,
    },
};
use aulora_api_client::{Link, News};
use aulora_client_chat::seen;
use aulora_client_notes::{Kind, Text, Which};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{
    keeper::{Came, Kept, Work},
    *,
};

pub(crate) const START: i64 = 1_800_000_000_000;

pub(crate) fn id(text: &str) -> Id {
    Id::new(text).unwrap()
}

pub(crate) fn summary(name: &str, revision: i64) -> NoteSummary {
    NoteSummary {
        id: id(name),
        folder: None,
        title: format!("Title of {name}"),
        preview: format!("First line of {name}"),
        tags: vec![],
        creator: id("theo"),
        last_editor: id("theo"),
        created_at: START,
        updated_at: START + revision,
        revision,
        archived: false,
        damaged: false,
    }
}

pub(crate) fn note(name: &str, revision: i64, body: &str) -> Note {
    Note {
        summary: summary(name, revision),
        body: body.into(),
    }
}

pub(crate) fn library(notes: Vec<NoteSummary>) -> Library {
    Library {
        folders: vec![Folder {
            id: id("trips"),
            parent: None,
            name: "Trips".into(),
            position: 0,
            revision: 0,
        }],
        tags: vec![Tag {
            id: id("soon"),
            name: "Soon".into(),
            color: "#3366cc".into(),
            revision: 0,
        }],
        notes,
        next: None,
    }
}

pub(crate) const ALL: [Permission; 4] = [
    Permission::ViewNotes,
    Permission::CreateNotes,
    Permission::EditNotes,
    Permission::DeleteNotes,
];

fn opened(unsaved: Vec<(Id, aulora_client_notes::Editing)>) -> Came {
    Came::Opened {
        unsaved,
        order: None,
        whole: true,
    }
}

fn me(permissions: &[Permission]) -> Me {
    Me {
        user: id("mira"),
        owner: false,
        nickname: None,
        roles: vec![],
        timeout_until: None,
        permissions: Permissions::of(permissions),
        sections: vec![],
    }
}

pub(crate) fn failure(code: Code, message: &str) -> Failure {
    Failure {
        code,
        message: message.into(),
        retry_after_ms: None,
    }
}

/// A notebook with what it wants, in the hands of the test.
struct Hand {
    book: Notebook,
    ticks: u64,
    wants: Vec<Want>,
    says: Vec<Say>,
    wake: Option<u64>,
}

impl Hand {
    /// Connected, with this library and all rights.
    fn new(library: Library) -> Self {
        let (book, out) = Notebook::new(id("mira"));
        let mut this = Self {
            book,
            ticks: 0,
            wants: vec![],
            says: vec![],
            wake: None,
        };
        this.take(out);
        this.call(|book, now| book.back(vec![Back(opened(vec![]))], now));
        this.call(Notebook::open_library);
        this.call(|book, now| book.back(vec![Back(Came::Library(None))], now));
        this.hear(&News::Link(Link::Online));
        this.may(&ALL);
        this.hear(&News::Snapshot {
            stream: STREAM.into(),
            head: 10,
            data: json!(library),
        });
        this.hear(&News::Ready {
            stream: STREAM.into(),
        });
        this
    }

    fn now(&self) -> Now {
        Now {
            ticks: self.ticks,
            server: START + self.ticks as i64,
        }
    }

    fn take(&mut self, out: Out) {
        self.wants.extend(out.wants);
        self.says.extend(out.says);
        self.wake = out.wake;
    }

    fn call(&mut self, call: impl FnOnce(&mut Notebook, Now) -> Out) {
        let now = self.now();
        let out = call(&mut self.book, now);
        self.take(out);
    }

    fn hear(&mut self, news: &News) {
        self.call(|book, now| book.hear(news, now));
    }

    fn may(&mut self, permissions: &[Permission]) {
        let me = me(permissions);
        self.call(|book, now| book.allow(Some(&me), Some(true), now));
    }

    fn pass(&mut self, time: u64) {
        let end = self.ticks + time;
        while let Some(wake) = self.wake.filter(|wake| self.ticks + wake <= end) {
            self.ticks += wake;
            self.call(Notebook::tick);
        }
        self.wake = self.wake.map(|wake| wake - (end - self.ticks));
        self.ticks = end;
    }

    fn event(&mut self, seq: i64, change: NoteChange) {
        self.hear(&News::Event {
            stream: STREAM.into(),
            seq,
            kind: "note".into(),
            data: Some(json!(change)),
        });
    }

    /// The first question that isn't answered yet.
    fn question(&mut self) -> (u64, Question) {
        let at = self
            .wants
            .iter()
            .position(|want| matches!(want, Want::Ask { .. }));
        match self.wants.remove(at.expect("a question")) {
            Want::Ask { ask, question } => (ask, question),
            _ => unreachable!(),
        }
    }

    fn answer(&mut self, answer: &impl Serialize) {
        let (ask, _) = self.question();
        let answer = serde_json::to_string(answer).unwrap();
        self.call(|book, now| book.answered(ask, Ok(answer), now));
    }

    /// The first change that isn't answered yet.
    fn change(&mut self) -> Option<(u64, Act)> {
        let change = |want: &Want| matches!(want, Want::Change { .. });
        let at = self.wants.iter().position(change)?;
        match self.wants.remove(at) {
            Want::Change { act, act_on } => Some((act, *act_on)),
            _ => None,
        }
    }

    fn update(&mut self) -> (u64, UpdateNote) {
        match self.change() {
            Some((act, Act::UpdateNote(update))) => (act, update),
            other => panic!("no update: {other:?}"),
        }
    }

    fn done(&mut self, act: u64, result: Result<Value, Failure>) {
        self.call(|book, now| book.done(act, result, now));
    }

    fn open(&mut self, note: &Note) {
        self.call(|book, now| book.open(&note.summary.id, now));
        self.answer(note);
    }

    fn write(&mut self, note: &str, body: &str) {
        self.call(|book, now| book.typed_body(&id(note), body.into(), now));
    }

    fn saving(&self, note: &str) -> Saving {
        self.book.saving(&id(note), self.now())
    }

    fn page(&self, note: &str) -> &Page {
        self.book.page(&id(note)).unwrap()
    }

    /// Brings this version of `a` back, over the third one.
    fn restore(&mut self, number: i64, now: Now) -> (u64, Out) {
        let history = self.page("a").history();
        let version = history.and_then(|history| history.version(number));
        self.book.restore(&id("a"), version, 3, now)
    }
}

#[test]
fn the_places_count_what_is_in_them() {
    let mut one = summary("a", 1);
    one.folder = Some(id("trips"));
    one.tags = vec![id("soon")];
    let mut old = summary("b", 1);
    old.archived = true;
    old.tags = vec![id("soon")];
    let hand = Hand::new(library(vec![one, old, summary("c", 3)]));
    let places = hand.book.places();
    assert_eq!((places.all, places.unfiled, places.archived), (2, 1, 1));
    assert_eq!(places.folders[0].notes, 1);
    assert_eq!(places.tags[0].1, 1);
    let list = hand.book.list(&Which::All);
    let names: Vec<&str> = list.iter().map(|note| note.id.as_str()).collect();
    assert_eq!(names, ["c", "a"]);
    assert_eq!(hand.book.age(), Age::Now);
}

#[test]
fn typing_is_saved_after_a_pause_and_one_at_a_time() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    hand.write("a", "one two");
    assert_eq!(hand.saving("a"), Saving::Waiting);
    hand.pass(1000);
    hand.write("a", "one two three");
    hand.pass(1000);
    assert!(hand.change().is_none());
    hand.pass(500);
    let (act, update) = hand.update();
    assert_eq!(update.revision, 1);
    assert_eq!(update.body.as_deref(), Some("one two three"));
    assert_eq!(update.title, None);
    assert_eq!(hand.saving("a"), Saving::Sending);
    // More is typed on the way. It waits for the answer.
    hand.write("a", "one two three four");
    hand.pass(5000);
    assert!(hand.change().is_none());
    hand.done(act, Ok(json!(2)));
    let (act, update) = hand.update();
    assert_eq!(update.revision, 2);
    hand.done(act, Ok(json!(3)));
    assert_eq!(hand.saving("a"), Saving::Saved);
    // The event about it comes afterwards, and there is nothing to ask for.
    let change = summary("a", 3);
    hand.event(
        11,
        NoteChange {
            id: id("a"),
            note: Some(change),
        },
    );
    assert!(
        !hand
            .wants
            .iter()
            .any(|want| matches!(want, Want::Ask { .. }))
    );
}

#[test]
fn whoever_undoes_a_change_during_its_save_has_the_old_text_in_the_end() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    hand.write("a", "one two");
    hand.pass(1500);
    let (act, update) = hand.update();
    assert_eq!(update.body.as_deref(), Some("one two"));
    hand.write("a", "one");
    hand.call(|book, now| book.end_writing(&id("a"), now));
    // The server hasn't said anything, so nobody may take it for saved.
    assert!(hand.page("a").is_unsaved() && hand.book.unsaved_mark().is_some());
    assert_eq!(hand.saving("a"), Saving::Sending);
    hand.pass(1000);
    assert!(hand.change().is_none());
    hand.done(act, Ok(json!(2)));
    let (act, update) = hand.update();
    assert_eq!((update.revision, update.body.as_deref()), (2, Some("one")));
    hand.done(act, Ok(json!(3)));
    assert!(!hand.page("a").is_unsaved() && !hand.page("a").is_writing());
    assert_eq!(hand.page("a").body(), "one");
}

/// The server broke off, and nobody knows whether it has the change.
#[test]
fn an_undone_change_that_got_there_all_the_same_is_taken_back() {
    for got_there in [true, false] {
        let mut hand = Hand::new(library(vec![summary("a", 1)]));
        hand.open(&note("a", 1, "one"));
        hand.write("a", "one two");
        hand.pass(1500);
        let (act, _) = hand.update();
        hand.write("a", "one");
        hand.call(|book, now| book.end_writing(&id("a"), now));
        hand.done(act, Err(failure(Code::Unavailable, "Not now.")));
        let now = if got_there {
            note("a", 2, "one two")
        } else {
            note("a", 1, "one")
        };
        hand.answer(&now);
        hand.pass(60_000);
        if got_there {
            let (act, update) = hand.update();
            assert_eq!((update.revision, update.body.as_deref()), (2, Some("one")));
            hand.done(act, Ok(json!(3)));
        } else {
            assert!(hand.change().is_none());
        }
        assert!(!hand.page("a").is_unsaved());
        assert_eq!(hand.page("a").body(), "one");
    }
}

/// Someone writes Japanese, and thinks about which signs to choose.
#[test]
fn half_a_word_stays_on_the_device() {
    let composing = |hand: &mut Hand, is: bool| {
        hand.call(|book, now| book.composes(&id("a"), is, now));
    };
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    composing(&mut hand, true);
    hand.write("a", "one か");
    hand.pass(20_000);
    assert!(hand.change().is_none() && hand.page("a").is_unsaved());
    let kept = |want: &Want| matches!(want, Want::Keep(Job(Work::Draft { .. })));
    assert!(hand.wants.iter().any(kept));
    // It ends as it was.
    composing(&mut hand, false);
    hand.pass(1499);
    assert!(hand.change().is_none());
    hand.pass(1);
    let (act, update) = hand.update();
    assert_eq!(update.body.as_deref(), Some("one か"));
    // The next word begins during that save.
    composing(&mut hand, true);
    hand.write("a", "one か k");
    hand.done(act, Ok(json!(2)));
    hand.pass(20_000);
    assert!(hand.change().is_none());
    // Whoever leaves is done with it.
    hand.call(|book, now| book.end_writing(&id("a"), now));
    let (act, update) = hand.update();
    assert_eq!(update.body.as_deref(), Some("one か k"));
    hand.done(act, Ok(json!(3)));

    // So is whoever closes the app.
    hand.call(|book, now| book.begin_writing(&id("a"), now));
    composing(&mut hand, true);
    hand.write("a", "one か ka");
    hand.call(Notebook::pause);
    let (act, update) = hand.update();
    assert_eq!(update.body.as_deref(), Some("one か ka"));
    hand.done(act, Ok(json!(4)));

    // A keyboard that never ends a word doesn't keep it from the others for good.
    hand.call(|book, now| book.begin_writing(&id("a"), now));
    composing(&mut hand, true);
    hand.write("a", "rope");
    hand.pass(29_999);
    assert!(hand.change().is_none());
    hand.pass(1);
    assert!(hand.change().is_some());
}

#[test]
fn a_change_goes_on_over_a_faster_one() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one\ntwo"));
    hand.write("a", "one\ntwo\nthree");
    hand.pass(1500);
    let (act, _) = hand.update();
    hand.done(act, Err(failure(Code::Conflict, "Changed.")));
    assert_eq!(hand.saving("a"), Saving::Waiting);
    let mut theirs = note("a", 2, "one\ntwo");
    theirs.summary.title = "Theirs".into();
    hand.answer(&theirs);
    // Another part, so both stay.
    assert_eq!(hand.page("a").title(), "Theirs");
    let (_, update) = hand.update();
    assert_eq!((update.revision, update.title), (2, None));
    assert_eq!(update.body.as_deref(), Some("one\ntwo\nthree"));
}

#[test]
fn a_person_decides_about_the_same_part() {
    for mine in [true, false] {
        let mut hand = Hand::new(library(vec![summary("a", 1)]));
        hand.open(&note("a", 1, "one"));
        hand.write("a", "mine");
        hand.event(
            11,
            NoteChange {
                id: id("a"),
                note: Some(summary("a", 2)),
            },
        );
        hand.answer(&note("a", 2, "theirs"));
        assert_eq!(hand.saving("a"), Saving::Contested);
        assert_eq!(hand.page("a").body(), "mine");
        let rows = hand.page("a").conflict().unwrap().rows;
        let line = |kind, text: &str| Row::Line {
            kind,
            text: text.into(),
        };
        let wanted = [line(Kind::Removed, "mine"), line(Kind::Added, "theirs")];
        assert_eq!(rows, wanted);
        hand.pass(60_000);
        assert!(hand.change().is_none());
        if mine {
            hand.call(|book, now| book.keep_mine(&id("a"), now));
            let (_, update) = hand.update();
            assert_eq!(update.revision, 2);
            assert_eq!(update.body.as_deref(), Some("mine"));
        } else {
            let seen = hand.page("a").seen();
            hand.call(|book, now| book.take_theirs(&id("a"), seen, now));
            assert_eq!(hand.page("a").body(), "theirs");
            assert_eq!(hand.saving("a"), Saving::Saved);
            assert!(hand.change().is_none());
        }
    }
}

#[test]
fn a_refused_save_says_why_and_waits_for_the_person() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    hand.write("a", "two");
    hand.pass(1500);
    let (act, _) = hand.update();
    hand.done(act, Err(failure(Code::Invalid, "That can’t be.")));
    assert_eq!(hand.saving("a"), Saving::Refused("That can’t be.".into()));
    hand.pass(600_000);
    assert!(hand.change().is_none());
    hand.call(|book, now| book.save(&id("a"), now));
    let (act, _) = hand.update();
    // One that may pass is tried again by itself.
    let mut busy = failure(Code::RateLimited, "Too many changes.");
    busy.retry_after_ms = Some(9000);
    hand.done(act, Err(busy));
    hand.pass(8999);
    assert!(hand.change().is_none());
    hand.pass(1);
    assert!(hand.change().is_some());
}

#[test]
fn others_can_be_faster_only_so_often() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    hand.write("a", "two");
    hand.pass(1500);
    for revision in 2..7 {
        let (act, _) = hand.update();
        hand.done(act, Err(failure(Code::Conflict, "Changed.")));
        hand.answer(&note("a", revision, "one"));
    }
    let (act, _) = hand.update();
    hand.done(act, Err(failure(Code::Conflict, "Changed.")));
    assert_eq!(hand.saving("a"), Saving::Refused(words::TOO_BUSY.into()));
    hand.answer(&note("a", 7, "one"));
    assert!(hand.change().is_none());
    assert_eq!(hand.page("a").body(), "two");
}

#[test]
fn what_cannot_be_saved_says_so_before_it_is_sent() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    hand.call(|book, now| book.typed_title(&id("a"), "  ".into(), now));
    hand.pass(5000);
    assert_eq!(hand.saving("a"), Saving::Unnamed);
    assert!(hand.change().is_none());
    // Every letter counts once, whatever it takes in memory.
    hand.call(|book, now| book.typed_title(&id("a"), "é".repeat(200), now));
    hand.write("a", &"é".repeat(100_002));
    hand.pass(5000);
    assert_eq!(hand.saving("a"), Saving::TooLong { over: 2 });
    assert!(hand.change().is_none());
    hand.write("a", &"é".repeat(100_000));
    hand.pass(5000);
    let (_, update) = hand.update();
    assert_eq!(update.body.map(|body| body.chars().count()), Some(100_000));
}

#[test]
fn rights_that_end_stop_the_saving_and_not_the_text() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    hand.write("a", "two");
    hand.may(&[Permission::ViewNotes]);
    hand.pass(60_000);
    assert!(hand.change().is_none());
    assert_eq!(hand.page("a").body(), "two");
    assert_eq!(hand.saving("a"), Saving::Refused(words::NOT_ALLOWED.into()));
    // Nothing is due for ever because of it.
    assert_eq!(hand.wake, None);
    hand.may(&ALL);
    assert!(hand.change().is_some());
}

#[test]
fn a_timeout_ends_by_itself() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    hand.write("a", "two");
    let mut me = me(&ALL);
    me.timeout_until = Some(START + 60_000);
    hand.call(|book, now| book.allow(Some(&me), Some(true), now));
    hand.pass(59_000);
    assert_eq!(hand.saving("a"), Saving::Refused(words::TIMEOUT.into()));
    assert!(hand.change().is_none());
    hand.pass(1000);
    assert!(hand.change().is_some());
}

#[test]
fn a_tag_goes_on_over_what_others_tag() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    let now = hand.now();
    let (act, out) = hand.book.tag(&id("a"), &id("soon"), true, now);
    hand.take(out);
    let (change, update) = hand.update();
    assert_eq!(act, change);
    assert_eq!(update.tags, Some(vec![id("soon")]));
    hand.done(act, Err(failure(Code::Conflict, "Changed.")));
    assert!(hand.book.is_busy(act));
    let mut theirs = note("a", 2, "");
    theirs.summary.tags = vec![id("later")];
    hand.answer(&theirs);
    let (_, update) = hand.update();
    assert_eq!(update.revision, 2);
    assert_eq!(update.tags, Some(vec![id("later"), id("soon")]));
    hand.done(act, Ok(json!(3)));
    let result = Ok(());
    assert!(hand.says.contains(&Say::Acted { act, result }));
    // It is there already, so nothing has to be sent.
    let mut tagged = summary("a", 3);
    tagged.tags = vec![id("soon")];
    let note = Some(tagged);
    hand.event(11, NoteChange { id: id("a"), note });
    let (act, out) = hand.book.tag(&id("a"), &id("soon"), true, now);
    hand.take(out);
    assert!(hand.change().is_none() && !hand.book.is_busy(act));
}

#[test]
fn nothing_but_writing_works_offline() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    hand.ticks = 7000;
    hand.hear(&News::Link(Link::Offline));
    assert_eq!(hand.book.age(), Age::Since(START + 7000));
    let now = hand.now();
    let (act, out) = hand.book.act(
        DeleteNote {
            note: id("a"),
            revision: Some(1),
        },
        now,
    );
    let result = Err(words::OFFLINE.to_owned());
    assert_eq!(out.says, [Say::Acted { act, result }]);
    hand.write("a", "two");
    hand.pass(60_000);
    assert_eq!(hand.saving("a"), Saving::Offline);
    // Nobody has said that the draft is written.
    assert!(!hand.page("a").is_kept());
    assert!(hand.change().is_none());
    hand.hear(&News::Link(Link::Online));
    assert!(hand.change().is_some());
}

#[test]
fn a_box_is_ticked_without_writing() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    let text = "- [ ] water\n- [ ] maps";
    hand.open(&note("a", 1, text));
    let at = text.rfind("[ ]").unwrap() + 1;
    let tick = aulora_client_chat::document::Tick { done: false, at };
    hand.call(|book, now| book.tick_box(&id("a"), tick, now));
    assert!(!hand.page("a").is_writing());
    let (act, update) = hand.update();
    assert_eq!(update.body.as_deref(), Some("- [ ] water\n- [x] maps"));
    // Somebody changed the text in the same instant. The person looks again.
    hand.done(act, Err(failure(Code::Conflict, "Changed.")));
    hand.answer(&note("a", 2, "- [ ] maps"));
    assert_eq!(hand.page("a").body(), "- [ ] maps");
    let told = Say::Tell {
        note: id("a"),
        why: words::CHANGED.into(),
    };
    assert!(hand.says.contains(&told));
    assert!(hand.change().is_none());
}

fn entry(number: i64) -> RevisionEntry {
    RevisionEntry {
        number,
        actor: id("theo"),
        action: RevisionAction::Updated,
        at: START,
    }
}

fn text(body: &str) -> NoteText {
    NoteText {
        title: "Title of a".into(),
        body: body.into(),
        folder_id: None,
        tag_ids: vec![],
    }
}

#[test]
fn an_earlier_version_is_compared_and_comes_back() {
    let mut hand = Hand::new(library(vec![summary("a", 3)]));
    hand.open(&note("a", 3, "one\nthree"));
    hand.call(|book, now| book.look_back(&id("a"), now));
    hand.answer(&[entry(3), entry(2), entry(1)]);
    let history = |hand: &Hand| hand.page("a").history().unwrap().entries().unwrap().len();
    assert_eq!(history(&hand), 3);
    hand.call(|book, now| book.compare(&id("a"), 2, Against::Before, now));
    hand.answer(&Revision {
        entry: entry(2),
        before: Some(text("one")),
        after: Some(text("one\ntwo")),
    });
    let rows = |hand: &Hand| {
        let compared = hand.page("a").history().unwrap().compared();
        let rows = compared.unwrap().rows.iter();
        rows.map(|row| match row {
            Row::Line { kind, text } => format!("{kind:?} {text}"),
            Row::Skipped(many) => format!("{many}"),
        })
        .collect::<Vec<_>>()
    };
    assert_eq!(rows(&hand), ["Same one", "Added two"]);
    hand.call(|book, now| book.compare(&id("a"), 2, Against::Now, now));
    assert_eq!(rows(&hand), ["Same one", "Removed two", "Added three"]);
    // Not over what isn't saved.
    hand.write("a", "mine");
    let now = hand.now();
    let (_, out) = hand.restore(2, now);
    let refused =
        |say: &Say| matches!(say, Say::Acted { result: Err(why), .. } if why == words::SAVE_FIRST);
    assert!(out.says.iter().any(refused));
    let seen = hand.page("a").seen();
    hand.call(|book, now| book.discard(&id("a"), seen, now));
    let (act, out) = hand.restore(2, now);
    hand.take(out);
    let (_, update) = hand.update();
    assert_eq!((update.revision, update.folder), (3, None));
    assert_eq!(update.body.as_deref(), Some("one\ntwo"));
    hand.done(act, Ok(json!(4)));
    assert!(hand.says.contains(&Say::Restored(id("a"))));
    // Every view gets the new text, and the history its new entry.
    let version = hand.page("a").version();
    hand.answer(&note("a", 4, "one\ntwo"));
    assert_eq!(hand.page("a").body(), "one\ntwo");
    assert!(hand.page("a").version() > version);
    hand.answer(&[entry(4), entry(3), entry(2), entry(1)]);
    assert_eq!(history(&hand), 4);
}

fn hit(name: &str, score: u32) -> NoteHit {
    NoteHit {
        id: id(name),
        title: name.into(),
        snippet: String::new(),
        score,
        archived: false,
        updated_at: START,
    }
}

#[test]
fn a_search_says_what_it_has_not_searched() {
    let mut hand = Hand::new(library(vec![summary("harbour", 1), summary("b", 2)]));
    hand.call(|book, now| book.look_for("harb", now));
    // Titles and first lines are there at once.
    assert_eq!(hand.book.search().hits()[0].id, id("harbour"));
    assert_eq!(words::found(hand.book.search()), "Searching…");
    hand.call(|book, now| book.look_for("harbour", now));
    hand.pass(250);
    let older = Some(Cursor {
        at: START,
        id: "b".into(),
    });
    hand.answer(&SearchPage {
        hits: vec![hit("b", 1)],
        scanned: 200,
        next: older.clone(),
    });
    assert_eq!(
        words::found(hand.book.search()),
        "One note was found in the 200 that changed last. Older ones haven’t been searched."
    );
    hand.call(Notebook::look_further);
    let (ask, question) = hand.question();
    assert!(matches!(question, Question::SearchNotes(question) if question.before == older));
    let page = SearchPage {
        hits: vec![hit("harbour", 5), hit("b", 1)],
        scanned: 40,
        next: None,
    };
    let page = serde_json::to_string(&page).unwrap();
    hand.call(|book, now| book.answered(ask, Ok(page), now));
    let hits = hand.book.search().hits().iter();
    let names: Vec<&str> = hits.map(|hit| hit.id.as_str()).collect();
    assert_eq!(names, ["harbour", "b"]);
    assert_eq!(words::found(hand.book.search()), "2 notes were found.");
    // Offline it says why it is less, and it asks once it can.
    hand.hear(&News::Link(Link::Offline));
    hand.call(|book, now| book.look_for("first line", now));
    let said = words::found(hand.book.search());
    assert!(said.starts_with("2 notes were found by title and first line. You’re offline."));
    hand.hear(&News::Link(Link::Online));
    let (_, question) = hand.question();
    assert!(matches!(question, Question::SearchNotes(question) if question.text == "first line"));
}

#[test]
fn a_long_list_comes_in_pages() {
    let mut first = library(vec![summary("a", 9)]);
    let next = Cursor {
        at: START,
        id: "a".into(),
    };
    first.next = Some(next.clone());
    let mut hand = Hand::new(first);
    assert!(!hand.book.is_whole());
    let (ask, question) = hand.question();
    assert!(
        matches!(question, Question::ListNotes(question) if question.before.as_ref() == Some(&next))
    );
    // The connection fails, and it asks again later.
    let gone = failure(Code::Unavailable, "Not now.");
    hand.call(|book, now| book.answered(ask, Err(gone), now));
    hand.pass(5000);
    // A note goes while its page is on the way.
    hand.event(
        11,
        NoteChange {
            id: id("c"),
            note: None,
        },
    );
    hand.answer(&NotePage {
        notes: vec![summary("b", 1), summary("c", 1)],
        next: None,
    });
    assert!(hand.book.is_whole());
    assert_eq!(hand.book.places().all, 2);
}

#[test]
fn a_kept_library_says_how_old_it_is() {
    let (mut book, first) = Notebook::new(id("mira"));
    assert_eq!(first.wants, [Want::Keep(Job(Work::Open))]);
    let now = Now {
        ticks: 0,
        server: START,
    };
    let about = keeper::About {
        at: START - 5000,
        whole: true,
        me: Some(me(&ALL)),
    };
    let kept = Kept {
        cursor: 7,
        about,
        library: library(vec![summary("a", 1)]),
    };
    assert!(book.back(vec![Back(opened(vec![]))], now).wants.is_empty());
    let out = book.open_library(now);
    assert_eq!(out.wants, [Want::Keep(Job(Work::Library))]);
    // Whoever else needs it changes nothing.
    assert!(book.open_library(now).wants.is_empty());
    let out = book.back(vec![Back(Came::Library(Some(Box::new(kept))))], now);
    // It goes on from there, instead of getting everything again.
    assert_eq!(out.wants, [Want::Follow(Some(7))]);
    assert_eq!(book.state(), State::Here);
    assert_eq!(book.age(), Age::Since(START - 5000));
    assert_eq!(book.may(Doing::Edit, now), Ok(()));
    assert_eq!(book.now_may(Doing::Edit, now), Err(words::OFFLINE.into()));
}

#[test]
fn notes_that_nobody_may_see_are_never_followed_twice() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.wants.clear();
    let error = failure(Code::Denied, "No.");
    let stream = STREAM.to_owned();
    hand.hear(&News::Closed { stream, error });
    assert_eq!(hand.book.state(), State::Hidden);
    assert!(hand.book.list(&Which::All).is_empty());
    assert_eq!(hand.wants, [Want::Unfollow, Want::Keep(Job(Work::Purge))]);
    hand.wants.clear();
    // The roles still say yes, because their change is on its way.
    hand.may(&ALL);
    assert!(hand.wants.is_empty());
    hand.may(&[]);
    assert!(hand.wants.is_empty());
    hand.may(&ALL);
    assert_eq!(hand.wants, [Want::Follow(None)]);
    assert_eq!(hand.book.state(), State::Loading);
}

/// The rights are back already when the end of the stream arrives.
#[test]
fn notes_whose_end_comes_late_are_asked_for_again() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    let ends = |hand: &mut Hand| {
        let error = failure(Code::Denied, "No.");
        let stream = STREAM.to_owned();
        hand.hear(&News::Closed { stream, error });
        hand.may(&ALL);
        hand.wants.clear();
    };
    let asks = |hand: &Hand| {
        hand.wants
            .iter()
            .filter(|want| **want == Want::Follow(None))
            .count()
    };
    let comes = |hand: &mut Hand| {
        hand.hear(&News::Snapshot {
            stream: STREAM.into(),
            head: 20,
            data: json!(library(vec![summary("a", 1)])),
        });
    };
    ends(&mut hand);
    // Nobody has asked for this one.
    comes(&mut hand);
    assert_eq!(hand.book.state(), State::Hidden);
    hand.pass(4_999);
    assert_eq!(asks(&hand), 0);
    hand.pass(1);
    assert_eq!(asks(&hand), 1);
    ends(&mut hand);
    hand.pass(9_999);
    assert_eq!(asks(&hand), 0);
    hand.pass(1);
    assert_eq!((asks(&hand), hand.book.state()), (1, State::Hidden));
    comes(&mut hand);
    assert_eq!(hand.book.state(), State::Here);
    hand.answer(&note("a", 1, "one"));
    assert_eq!(hand.page("a").body(), "one");
    hand.pass(600_000);
    assert_eq!(asks(&hand), 1);
}

/// The question names a text, and the yes comes after somebody has written on or saved another one,
/// such as in another window. Nothing that nobody has seen is thrown away.
#[test]
fn a_yes_throws_away_only_what_the_question_was_about() {
    for is_mine in [true, false] {
        let mut hand = Hand::new(library(vec![summary("a", 1)]));
        hand.open(&note("a", 1, "one"));
        hand.write("a", "mine");
        let theirs = |hand: &mut Hand, revision: i64, body: &str| {
            let change = NoteChange {
                id: id("a"),
                note: Some(summary("a", revision)),
            };
            hand.event(9 + revision, change);
            hand.answer(&note("a", revision, body));
        };
        theirs(&mut hand, 2, "theirs");
        assert!(hand.page("a").is_contested());
        let seen = hand.page("a").seen();
        if is_mine {
            hand.write("a", "mine and more");
        } else {
            theirs(&mut hand, 3, "theirs and more");
        }
        let body = hand.page("a").body().to_owned();
        hand.says.clear();
        hand.call(|book, now| book.take_theirs(&id("a"), seen, now));
        hand.call(|book, now| book.discard(&id("a"), seen, now));
        assert_eq!(hand.page("a").body(), body);
        assert!(hand.page("a").is_contested());
        let tells = |say: &&Say| matches!(say, Say::Tell { why, .. } if why == seen::CHANGED);
        assert_eq!(hand.says.iter().filter(tells).count(), 2);
        // They look again.
        let seen = hand.page("a").seen();
        hand.call(|book, now| book.take_theirs(&id("a"), seen, now));
        assert!(hand.page("a").body().starts_with("theirs"));
        assert!(!hand.page("a").is_unsaved());
    }
}

/// Somebody closes the history while its list is on the way, and opens it again.
#[test]
fn an_older_list_of_changes_never_takes_the_place_of_a_newer_one() {
    for closes_all in [true, false] {
        let mut hand = Hand::new(library(vec![summary("a", 2)]));
        hand.open(&note("a", 2, "two"));
        hand.call(|book, now| book.look_back(&id("a"), now));
        let (late, _) = hand.question();
        if closes_all {
            hand.call(|book, now| book.close(&id("a"), now));
            hand.open(&note("a", 2, "two"));
        } else {
            hand.call(|book, now| book.look_away(&id("a"), now));
        }
        hand.call(|book, now| book.look_back(&id("a"), now));
        hand.answer(&[entry(3), entry(2)]);
        let old = serde_json::to_string(&[entry(2)]).unwrap();
        hand.call(|book, now| book.answered(late, Ok(old), now));
        let history = hand.page("a").history().unwrap();
        assert_eq!(history.entries().unwrap().len(), 2);
    }
}

/// Two windows show the history of one note, and one of them closes it.
#[test]
fn the_history_stays_for_as_long_as_a_view_shows_it() {
    let mut hand = Hand::new(library(vec![summary("a", 2)]));
    hand.open(&note("a", 2, "two"));
    hand.call(|book, now| book.open(&id("a"), now));
    hand.call(|book, now| book.look_back(&id("a"), now));
    hand.answer(&[entry(2), entry(1)]);
    hand.call(|book, now| book.look_back(&id("a"), now));
    hand.call(|book, now| book.look_away(&id("a"), now));
    let history = hand.page("a").history().unwrap();
    assert_eq!(history.entries().unwrap().len(), 2);
    hand.call(|book, now| book.look_away(&id("a"), now));
    assert!(hand.page("a").history().is_none());
}

/// A field had `Room 一`. While somebody composes another sign there, somebody else saves, and the
/// page has that already when the word is done.
#[test]
fn a_word_that_took_a_while_never_stands_beside_somebody_elses() {
    let text = |body: &str| Text {
        title: "Title of a".into(),
        body: body.into(),
    };
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "Room 一"));
    hand.call(|book, now| book.begin_writing(&id("a"), now));
    let change = NoteChange {
        id: id("a"),
        note: Some(summary("a", 2)),
    };
    hand.event(11, change);
    hand.answer(&note("a", 2, "Room 二"));
    assert_eq!(hand.page("a").body(), "Room 二");
    let (had, mine) = (text("Room 一"), text("Room 三"));
    hand.call(|book, now| book.typed_apart(&id("a"), had, mine, now));
    assert_eq!(hand.page("a").body(), "Room 三");
    assert_eq!(hand.saving("a"), Saving::Contested);
    hand.pass(60_000);
    assert!(hand.change().is_none());
    // Whoever wants theirs loses nothing else.
    let seen = hand.page("a").seen();
    hand.call(|book, now| book.take_theirs(&id("a"), seen, now));
    assert_eq!(hand.page("a").body(), "Room 二");
}

/// Two windows share the history. While one asks whether to bring a version back, the other one
/// looks at another, or closes the list.
#[test]
fn the_version_comes_back_that_the_question_was_about() {
    for closes in [false, true] {
        let mut hand = Hand::new(library(vec![summary("a", 3)]));
        hand.open(&note("a", 3, "three"));
        hand.call(|book, now| book.look_back(&id("a"), now));
        hand.answer(&[entry(3), entry(2), entry(1)]);
        let look = |hand: &mut Hand, number: i64, body: &str| {
            hand.call(|book, now| book.compare(&id("a"), number, Against::Now, now));
            hand.answer(&Revision {
                entry: entry(number),
                before: None,
                after: Some(text(body)),
            });
        };
        look(&mut hand, 2, "two");
        let asked = hand.page("a").history().unwrap().version(2);
        assert_eq!(asked.as_ref().unwrap().body, "two");
        look(&mut hand, 1, "one");
        assert_eq!(hand.page("a").history().unwrap().picked().unwrap().0, 1);
        if closes {
            hand.call(|book, now| book.look_away(&id("a"), now));
        }
        let now = hand.now();
        let (_, out) = hand.book.restore(&id("a"), asked, 3, now);
        hand.take(out);
        let (_, update) = hand.update();
        assert_eq!(update.body.as_deref(), Some("two"));
    }
}

/// Somebody else saves between the question and the answer, or between that and the server.
#[test]
fn an_earlier_version_never_goes_over_what_nobody_has_seen() {
    let refused = |hand: &Hand, act| {
        let result = Err(words::CHANGED.to_owned());
        assert!(hand.says.contains(&Say::Acted { act, result }));
        assert!(!hand.says.contains(&Say::Restored(id("a"))));
    };
    for is_heard in [true, false] {
        let mut hand = Hand::new(library(vec![summary("a", 3)]));
        hand.open(&note("a", 3, "one\nthree"));
        hand.call(|book, now| book.look_back(&id("a"), now));
        hand.answer(&[entry(3), entry(2), entry(1)]);
        hand.call(|book, now| book.compare(&id("a"), 2, Against::Now, now));
        hand.answer(&Revision {
            entry: entry(2),
            before: Some(text("one")),
            after: Some(text("one\ntwo")),
        });
        if is_heard {
            let change = NoteChange {
                id: id("a"),
                note: Some(summary("a", 4)),
            };
            hand.event(11, change);
        }
        let now = hand.now();
        let (act, out) = hand.restore(2, now);
        hand.take(out);
        if !is_heard {
            let (sent, update) = hand.update();
            assert_eq!(update.revision, 3);
            hand.done(sent, Err(failure(Code::Conflict, "Changed.")));
        }
        refused(&hand, act);
        // It is loaded, so that they can look again, and nothing goes over it by itself.
        hand.answer(&note("a", 4, "four"));
        assert_eq!(hand.page("a").body(), "four");
        assert!(hand.change().is_none());
    }
}

/// While two people change the same text, one of them takes their change back.
#[test]
fn an_undone_change_leaves_what_the_other_one_wrote() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    hand.write("a", "mine");
    let change = NoteChange {
        id: id("a"),
        note: Some(summary("a", 2)),
    };
    hand.event(11, change);
    hand.answer(&note("a", 2, "theirs"));
    assert!(hand.page("a").is_contested());
    let version = hand.page("a").version();
    hand.write("a", "one");
    let page = hand.page("a");
    assert_eq!((page.body(), page.is_contested()), ("theirs", false));
    // The field that has "one" hears that there is more than what it typed.
    assert_eq!(page.version(), version + 2);
    assert_eq!(hand.saving("a"), Saving::Saved);
    hand.pass(5_000);
    assert!(hand.change().is_none());
}

/// The answer to a save is about what was sent, and not about what was typed since.
#[test]
fn what_is_typed_during_a_beaten_save_is_saved_after_it() {
    for goes_back in [true, false] {
        let mut hand = Hand::new(library(vec![summary("a", 1)]));
        hand.open(&note("a", 1, "one"));
        hand.write("a", "mine");
        hand.pass(1500);
        let (act, _) = hand.update();
        let change = NoteChange {
            id: id("a"),
            note: Some(summary("a", 2)),
        };
        hand.event(11, change);
        // Its pause ends before the answer is here.
        hand.write("a", if goes_back { "one" } else { "mine too" });
        hand.pass(3000);
        assert!(hand.change().is_none());
        hand.done(act, Err(failure(Code::Conflict, "Changed.")));
        hand.answer(&note("a", 2, "theirs"));
        if !goes_back {
            assert!(hand.page("a").is_contested() && hand.change().is_none());
            hand.write("a", "one");
        }
        assert_eq!(hand.page("a").body(), "theirs");
        assert_eq!(hand.saving("a"), Saving::Saved);
        hand.write("a", "theirs and mine");
        hand.pass(1500);
        let (_, update) = hand.update();
        assert_eq!(update.revision, 2);
        assert_eq!(update.body.as_deref(), Some("theirs and mine"));
    }
}

/// What the device was given and hasn't answered yet can come back with the next start.
#[test]
fn a_note_stays_until_the_device_has_thrown_its_draft_away() {
    let mut hand = Hand::new(library(vec![summary("a", 1)]));
    hand.open(&note("a", 1, "one"));
    let drafted = |hand: &mut Hand, kept| {
        let mut drafts = hand.wants.iter().filter_map(|want| match want {
            Want::Keep(Job(Work::Draft { text, mark, .. })) => Some((text.clone(), *mark)),
            _ => None,
        });
        let (text, mark) = drafts.next_back().unwrap();
        let note = id("a");
        let came = Came::Drafted { note, mark, kept };
        hand.call(|book, now| book.back(vec![Back(came)], now));
        text
    };
    let rests = |hand: &Hand| hand.says.contains(&Say::Rested);
    hand.write("a", "mine");
    hand.pass(500);
    assert!(!drafted(&mut hand, true).is_empty());
    hand.write("a", "one");
    hand.call(|book, now| book.close(&id("a"), now));
    hand.call(Notebook::pause);
    assert!(!rests(&hand) && hand.book.page(&id("a")).is_some());
    // It can't, and that is no reason to wait. It tries again.
    assert_eq!(drafted(&mut hand, false), "");
    assert!(rests(&hand) && hand.book.page(&id("a")).is_some());
    hand.wants.clear();
    hand.pass(30_000);
    assert_eq!(drafted(&mut hand, true), "");
    assert!(hand.book.page(&id("a")).is_none());
    assert!(hand.change().is_none());
}

/// The start costs nothing but a look into the store, and what isn't saved is all that leaves.
#[test]
fn a_start_sends_only_what_is_not_saved() {
    for unsaved in [false, true] {
        let (book, _) = Notebook::new(id("mira"));
        let mut hand = Hand {
            book,
            ticks: 0,
            wants: vec![],
            says: vec![],
            wake: None,
        };
        let before = note("a", 1, "one");
        let mut editing = aulora_client_notes::Editing::new(&before);
        editing.text.body = "one two".into();
        let left = if unsaved {
            vec![(id("a"), editing)]
        } else {
            vec![]
        };
        hand.call(|book, now| book.back(vec![Back(opened(left))], now));
        hand.hear(&News::Link(Link::Online));
        hand.may(&ALL);
        if !unsaved {
            assert!(hand.wants.is_empty(), "{:?}", hand.wants);
            continue;
        }
        assert!(matches!(&hand.wants[..], [Want::Ask { .. }]));
        hand.answer(&before);
        let (act, update) = hand.update();
        assert_eq!(update.body.as_deref(), Some("one two"));
        hand.done(act, Ok(json!(2)));
        assert_eq!(hand.book.unsaved().count(), 0);
        let more = |want: &Want| !matches!(want, Want::Keep(_));
        assert!(!hand.wants.iter().any(more), "{:?}", hand.wants);
        assert!(!hand.book.is_library_open());
    }
}

/// Only a finished look that found nothing says that something isn't on this device.
#[test]
fn the_device_says_when_it_has_looked() {
    let now = Now {
        ticks: 0,
        server: START,
    };
    let (mut book, _) = Notebook::new(id("mira"));
    assert!(book.is_unpacking());
    drop(book.open(&id("a"), now));
    let is_recalling = |book: &Notebook| book.page(&id("a")).unwrap().is_recalling();
    assert!(is_recalling(&book));
    // What isn't saved comes first, also for this note, and that is no answer.
    let editing = aulora_client_notes::Editing::new(&note("a", 1, "one"));
    drop(book.back(vec![Back(opened(vec![(id("a"), editing)]))], now));
    assert!(is_recalling(&book) && book.is_unpacking());
    let out = book.back(vec![Back(Came::Library(None))], now);
    assert!(!book.is_unpacking() && out.says.contains(&Say::Library));
    let out = book.back(vec![Back(Came::Read(id("a"), None))], now);
    assert!(!is_recalling(&book) && out.says.contains(&Say::Note(id("a"))));
}
