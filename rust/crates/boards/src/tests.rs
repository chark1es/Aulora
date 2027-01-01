//! Boards with a real store in memory, and a server that says what the test wants it to.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use aulora_account::Bytes;
use aulora_api::{
    Code, Failure, Id,
    access::{Cursor, Me, Permission, Permissions},
    attachments::Started,
    board::{
        Board, BoardChange, BoardSnapshot, BoardSummary, Card, CardChange, CardHit, CardPage,
        CardSnapshot, CardSummary, ChecklistItem, Column, ColumnOrder, Comment, CommentChange,
        CommentPage, Label, Priority, SearchCards, Timer, UpdateCard,
    },
};
use aulora_api_client::{Link, News};
use aulora_client_board::{Change, Filter, Slot, Step, Writing};
use aulora_client_chat::{outbox::Posted, seen::Seen};
use aulora_storage::{
    Account, Clock, KeyError, MemoryBackend, Options, SecretVault, Store, VaultKeys,
};
use serde::Serialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::*;

pub(crate) const START: i64 = 1_800_000_000_000;

pub(crate) fn id(text: &str) -> Id {
    Id::new(text).unwrap()
}

pub(crate) fn board() -> Board {
    let column = |id: &str, wip_limit| Column {
        id: id.into(),
        name: format!("The {id}"),
        wip_limit,
    };
    Board {
        id: id("b"),
        name: "Trail".into(),
        description: String::new(),
        columns: vec![column("todo", None), column("doing", Some(2))],
        labels: vec![Label {
            id: "wood".into(),
            name: "Wood".into(),
            color: "#15803d".into(),
        }],
        private: false,
        members: vec![],
        creator: id("mira"),
        archived: false,
        created_at: 1,
        updated_at: 1,
        revision: 1,
        damaged: false,
    }
}

pub(crate) fn summary(name: &str, column: &str) -> CardSummary {
    CardSummary {
        id: id(name),
        column: column.into(),
        title: format!("Card {name}"),
        priority: Priority::None,
        labels: vec![],
        assignees: vec![],
        start_at: None,
        due_at: None,
        estimate_minutes: None,
        has_notes: false,
        checklist_done: 0,
        checklist_total: 0,
        links: 0,
        files: 0,
        timer: Timer {
            tracked_ms: 0,
            running: None,
        },
        archived: false,
        creator: id("mira"),
        created_at: 1,
        updated_at: 1,
        revision: 1,
        changes: 0,
        damaged: false,
    }
}

pub(crate) fn snapshot() -> BoardSnapshot {
    BoardSnapshot {
        board: board(),
        cards: vec![
            summary("c1", "todo"),
            summary("c2", "todo"),
            summary("c3", "doing"),
        ],
    }
}

pub(crate) fn card() -> Card {
    Card {
        board: id("b"),
        summary: summary("c1", "todo"),
        notes: "Bring nails".into(),
        checklist: vec![ChecklistItem {
            id: "rope".into(),
            text: "Rope".into(),
            done: false,
        }],
        github_links: vec![],
        links: vec![],
        files: vec![],
    }
}

fn comment(name: &str, author: &str, body: &str) -> Comment {
    Comment {
        id: id(name),
        author: id(author),
        body: Some(body.into()),
        at: 5,
        updated_at: 5,
        revision: 0,
    }
}

pub(crate) fn whole(card: Card) -> CardSnapshot {
    CardSnapshot {
        card,
        comments: CommentPage {
            comments: vec![comment("k1", "noor", "Which ladder?")],
            next: None,
        },
        activity: vec![],
    }
}

pub(crate) fn listed(name: &str) -> BoardSummary {
    BoardSummary {
        id: id(name),
        name: format!("Board {name}"),
        private: false,
        archived: false,
        updated_at: 1,
    }
}

fn person(permissions: &[Permission]) -> Me {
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

fn everything() -> Me {
    person(&[
        Permission::ViewKanban,
        Permission::EditKanban,
        Permission::CommentKanban,
        Permission::ManageKanban,
        Permission::AttachFiles,
    ])
}

pub(crate) fn failure(code: Code, why: &str) -> Failure {
    Failure {
        code,
        message: why.into(),
        retry_after_ms: None,
    }
}

#[derive(Clone, Default)]
pub(crate) struct Time(pub(crate) Arc<AtomicU64>);

impl Clock for Time {
    fn unix_ms(&self) -> u64 {
        START as u64 + self.0.load(Relaxed)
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

pub(crate) fn device(time: &Time) -> Store {
    let mut store = Store::open_with_clock(
        MemoryBackend::default(),
        VaultKeys(Vault::default()),
        Account::new("https://chat.example.org", "mira").unwrap(),
        Options::default(),
        time.clone(),
    )
    .unwrap();
    store.authorize().unwrap();
    store
}

/// Mira's device.
struct Rig {
    boards: Boards,
    cabinet: Cabinet,
    store: Store,
    time: Time,
    /// What nobody has done yet. The store works at once.
    wants: Vec<Want>,
    says: Vec<Say>,
    /// The store can't do anything now.
    broken: bool,
    /// It is busy with something else, and these wait for it.
    held: Option<VecDeque<Job>>,
    wake: Option<u64>,
    ids: u32,
    /// The outbox of the account, which outlives the app.
    outbox: Vec<Posted>,
}

impl Rig {
    fn new() -> Self {
        let time = Time::default();
        let store = device(&time);
        let (boards, first) = Boards::new();
        let mut this = Self {
            boards,
            cabinet: Cabinet::default(),
            store,
            time,
            wants: vec![],
            says: vec![],
            broken: false,
            held: None,
            wake: None,
            ids: 0,
            outbox: vec![],
        };
        this.take(first);
        this
    }

    /// Online, with every right, two boards, and the first one open.
    fn ready() -> Self {
        let mut this = Self::new();
        this.enter();
        this.open();
        this.hears_board(1, snapshot());
        this.quiet();
        this
    }

    fn enter(&mut self) {
        self.hear(News::Link(Link::Online));
        self.call(|boards, now| boards.set_rights(Some(&everything()), now));
        self.arrives("boards", 1, vec![listed("b"), listed("other")]);
    }

    fn open(&mut self) {
        self.call(|boards, now| boards.open(&id("b"), now));
    }

    fn open_card(&mut self) {
        self.call(|boards, now| boards.open_card(&id("c1"), None, now));
        self.arrives("card:c1", 1, whole(card()));
        self.quiet();
    }

    /// The app ends and starts again on the same device, without a connection.
    fn restart(&mut self) {
        let (boards, first) = Boards::new();
        self.boards = boards;
        self.cabinet = Cabinet::default();
        self.quiet();
        self.take(first);
    }

    fn quiet(&mut self) {
        self.wants.clear();
        self.says.clear();
    }

    fn now(&self) -> Now {
        let ticks = self.time.0.load(Relaxed);
        Now {
            ticks,
            server: START + ticks as i64,
        }
    }

    /// The store does one job after the other, in the order in which they were handed out.
    fn take(&mut self, out: Out) {
        let jobs = self.sort(out);
        match &mut self.held {
            Some(held) => held.extend(jobs),
            None => self.work(jobs),
        }
    }

    /// The store has time again.
    fn frees(&mut self) {
        let jobs = self.held.take().unwrap();
        self.work(jobs);
    }

    fn work(&mut self, mut jobs: VecDeque<Job>) {
        while let Some(job) = jobs.pop_front() {
            let back = if self.broken {
                job.without_store()
            } else {
                self.cabinet.run(&mut self.store, job)
            };
            if let Some(back) = back {
                let out = self.boards.back(back, self.now());
                jobs.extend(self.sort(out));
            }
        }
    }

    fn sort(&mut self, out: Out) -> VecDeque<Job> {
        self.says.extend(out.says);
        self.wake = out.wake;
        let mut jobs = VecDeque::new();
        for want in out.wants {
            match want {
                Want::Store(job) => jobs.push_back(job),
                want => self.wants.push(want),
            }
        }
        jobs
    }

    fn call(&mut self, call: impl FnOnce(&mut Boards, Now) -> Out) {
        while self.boards.needs_ids() {
            self.ids += 1;
            self.boards.supply(id(&format!("new{}", self.ids)));
        }
        let now = self.now();
        let out = call(&mut self.boards, now);
        self.take(out);
    }

    fn hear(&mut self, news: News) {
        self.call(|boards, now| boards.hear(&news, now));
    }

    fn arrives(&mut self, stream: &str, head: i64, data: impl Serialize) {
        self.hear(News::Snapshot {
            stream: stream.into(),
            head,
            data: serde_json::to_value(data).unwrap(),
        });
        self.hear(News::Ready {
            stream: stream.into(),
        });
    }

    fn hears_board(&mut self, head: i64, snapshot: BoardSnapshot) {
        self.arrives("board:b", head, snapshot);
    }

    fn event(&mut self, stream: &str, seq: i64, kind: &str, data: impl Serialize) {
        self.hear(News::Event {
            stream: stream.into(),
            seq,
            kind: kind.into(),
            data: Some(serde_json::to_value(data).unwrap()),
        });
    }

    fn closes(&mut self, stream: &str) {
        self.hear(News::Closed {
            stream: stream.into(),
            error: failure(Code::Denied, "Not here."),
        });
    }

    /// The outbox takes what is for it, and says what it has then.
    fn posts(&mut self) {
        for want in std::mem::take(&mut self.wants) {
            match want {
                Want::Post(Post::New(one)) => {
                    self.outbox.push(Posted {
                        id: one.id.clone(),
                        stream: one.stream,
                        name: one.name,
                        args: one.args,
                        failed: None,
                    });
                    self.call(|boards, now| boards.written(&one.id, Ok(()), now));
                }
                Want::Post(Post::Again(failed)) => {
                    let at = self.outbox.iter().position(|own| own.id == failed);
                    let mut again = self.outbox.remove(at.unwrap());
                    (again.id, again.failed) = (id(&format!("{failed}-again")), None);
                    self.outbox.push(again);
                }
                Want::Post(Post::GiveUp(gone)) => self.outbox.retain(|own| own.id != gone),
                other => self.wants.push(other),
            }
        }
        self.tells();
    }

    fn tells(&mut self) {
        let all = self.outbox.clone();
        self.call(|boards, now| boards.posted(&all, now));
    }

    /// The server has the first one, or refuses it.
    fn takes(&mut self, refused: Option<&str>) {
        match refused {
            None => drop(self.outbox.remove(0)),
            why => self.outbox[0].failed = why.map(str::to_owned),
        }
        self.tells();
    }

    fn cut(&mut self) {
        self.hear(News::Link(Link::Offline));
    }

    fn waits(&mut self, ms: u64) {
        self.time.0.fetch_add(ms, Relaxed);
        self.call(Boards::tick);
    }

    /// The change that waits for the server.
    fn sent(&mut self) -> (u64, Act) {
        let at = self.wants.iter();
        let mut at = at.enumerate().filter_map(|(at, want)| {
            let is_change = matches!(want, Want::Change { .. });
            is_change.then_some(at)
        });
        let at = at.next().unwrap_or_else(|| panic!("{:?}", self.wants));
        match self.wants.remove(at) {
            Want::Change { act, act_on } => (act, *act_on),
            _ => unreachable!(),
        }
    }

    fn sends_nothing(&self) {
        let change = |want: &Want| matches!(want, Want::Change { .. } | Want::Ask { .. });
        assert!(!self.wants.iter().any(change), "{:?}", self.wants);
    }

    fn asked(&mut self) -> (u64, Question) {
        let is_ask = |want: &Want| matches!(want, Want::Ask { .. });
        let at = self.wants.iter().position(is_ask);
        match self
            .wants
            .remove(at.unwrap_or_else(|| panic!("{:?}", self.wants)))
        {
            Want::Ask { ask, question } => (ask, question),
            _ => unreachable!(),
        }
    }

    fn done(&mut self, act: u64, output: impl Serialize) {
        let output = serde_json::to_value(output).unwrap();
        self.call(|boards, now| boards.done(act, Ok(output), now));
    }

    fn refuses(&mut self, act: u64, code: Code, why: &str) {
        self.call(|boards, now| boards.done(act, Err(failure(code, why)), now));
    }

    fn answers(&mut self, ask: u64, answer: impl Serialize) {
        let answer = serde_json::to_string(&answer).unwrap();
        self.call(|boards, now| boards.answered(ask, Ok(answer), now));
    }

    fn write(&mut self, spot: Spot, text: &str) {
        self.call(|boards, now| boards.write(&id("c1"), &spot, text.into(), now));
    }

    fn save(&mut self, spot: Spot) {
        self.call(|boards, now| boards.save(&id("c1"), &spot, now));
    }

    fn change(&mut self, change: Change) {
        self.call(|boards, now| boards.change(&id("c1"), change, now));
    }

    fn column(&self, column: &str) -> Vec<String> {
        let open = self.boards.board(&id("b")).unwrap();
        let rows = open.rows(column, &Filter::default());
        let name = |row: Row| match row.key {
            Key::Card(card) => card.to_string(),
            Key::New(number) => open.new_card(number).unwrap().title.clone(),
        };
        rows.into_iter().map(name).collect()
    }

    fn sheet(&self) -> &Sheet {
        self.boards.card(&id("c1")).unwrap()
    }

    fn state(&self, spot: &Spot) -> Option<&FormState> {
        self.sheet().form(spot).map(|form| &form.state)
    }

    fn told(&self) -> Vec<&str> {
        let told = self.says.iter().filter_map(|say| match say {
            Say::Tell(why) => Some(why.as_str()),
            _ => None,
        });
        told.collect()
    }

    fn rescued(&self) -> Vec<(&str, &str)> {
        let all = self.says.iter().filter_map(|say| match say {
            Say::Rescue(words) => Some(words),
            _ => None,
        });
        let all = all.flatten();
        all.map(|one| (one.what.as_str(), one.text.as_str()))
            .collect()
    }
}

fn updated(act: &Act) -> &UpdateCard {
    match act {
        Act::UpdateCard(change) => change,
        other => panic!("{other:?}"),
    }
}

// Opening, restarts and the connection.

#[test]
fn a_board_is_there_after_a_restart_and_says_how_old_it_is() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.event(
        "board:b",
        2,
        "column",
        ColumnOrder {
            column: "todo".into(),
            cards: vec![id("c2"), id("c1")],
        },
    );
    rig.waits(60_000);
    rig.cut();
    let last = START + 60_000;
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(*open.fresh(), Fresh::Old(last));

    rig.time.0.fetch_add(3_600_000, Relaxed);
    rig.restart();
    assert_eq!(*rig.boards.fresh(), Fresh::Old(last));
    assert_eq!(rig.boards.list().len(), 2);
    rig.open();
    assert_eq!(rig.column("todo"), ["c2", "c1"]);
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(*open.fresh(), Fresh::Old(last));
    // Only what came since is asked for, but all of the list: other roles can have hidden a
    // board while the app was closed.
    let follows = |rig: &Rig, wanted: &str| {
        rig.wants.iter().find_map(|want| match want {
            Want::Follow { stream, from } if stream == wanted => Some(*from),
            _ => None,
        })
    };
    assert_eq!(follows(&rig, "board:b"), Some(Some(2)));
    assert_eq!(follows(&rig, "boards"), Some(None));

    // The whole card is there too, by nothing but its ID.
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    assert_eq!(rig.sheet().card().unwrap().notes, "Bring nails");
    assert_eq!(rig.sheet().comments().len(), 1);
    assert!(matches!(rig.sheet().fresh(), Fresh::Old(_)));

    rig.hear(News::Link(Link::Online));
    rig.hear(News::Ready {
        stream: "board:b".into(),
    });
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(*open.fresh(), Fresh::Now);
}

#[test]
fn a_card_from_a_link_finds_its_board() {
    let mut rig = Rig::new();
    rig.enter();
    rig.quiet();
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    assert_eq!(*rig.sheet().fresh(), Fresh::Loading);
    assert_eq!(rig.sheet().board(), None);
    rig.arrives("card:c1", 1, whole(card()));
    assert_eq!(rig.sheet().board(), Some(&id("b")));
    // Its board is needed for its columns, its labels and what one may do there.
    rig.hears_board(1, snapshot());
    let now = rig.now();
    let may = rig
        .boards
        .may_card(&id("c1"), now, |rights, card| rights.edit(card));
    assert_eq!(may, Ok(()));
    rig.quiet();
    rig.call(|boards, now| boards.close_card(&id("c1"), now));
    assert!(rig.boards.board(&id("b")).is_none(), "nobody needs it");
    let left = |stream: &str| rig.wants.contains(&Want::Leave(stream.into()));
    assert!(left("card:c1") && left("board:b"));
}

#[test]
fn a_stream_that_is_late_costs_nobody_anything() {
    let mut rig = Rig::ready();
    rig.waits(5000);
    rig.hear(News::Delayed {
        stream: "board:b".into(),
        error: failure(Code::Unavailable, "Later."),
    });
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(*open.fresh(), Fresh::Old(START + 5000));
    assert_eq!(rig.column("todo"), ["c1", "c2"]);
    rig.hear(News::Ready {
        stream: "board:b".into(),
    });
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(*open.fresh(), Fresh::Now);
}

#[test]
fn an_event_that_comes_twice_counts_once() {
    let mut rig = Rig::ready();
    let change = |title: &str| CardChange {
        id: id("c1"),
        card: Some(CardSummary {
            title: title.into(),
            ..summary("c1", "todo")
        }),
    };
    rig.event("board:b", 2, "card", change("Old"));
    rig.event("board:b", 3, "card", change("New"));
    rig.event("board:b", 2, "card", change("Old"));
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(open.card(&id("c1")).unwrap().title, "New");
}

#[test]
fn only_a_row_that_looks_different_has_another_revision() {
    let mut rig = Rig::ready();
    let rows = |rig: &Rig| {
        let open = rig.boards.board(&id("b")).unwrap();
        open.rows("todo", &Filter::default())
    };
    let before = rows(&rig);
    let change = CardChange {
        id: id("c1"),
        card: Some(CardSummary {
            title: "Other".into(),
            ..summary("c1", "todo")
        }),
    };
    rig.event("board:b", 2, "card", change);
    let after = rows(&rig);
    assert_ne!(before[0], after[0]);
    assert_eq!(before[1], after[1]);
    // Another name of a label can be on any card.
    let mut other = board();
    other.revision = 2;
    rig.event("board:b", 3, "board", other);
    assert_ne!(rows(&rig)[1], after[1]);
}

#[test]
fn other_roles_ask_for_the_list_again_from_the_start() {
    let mut rig = Rig::ready();
    let mut me = everything();
    rig.call(|boards, now| boards.set_rights(Some(&me), now));
    assert!(rig.wants.is_empty(), "nothing is different");
    me.roles = vec![id("ranger")];
    rig.call(|boards, now| boards.set_rights(Some(&me), now));
    let follow = Want::Follow {
        stream: "boards".into(),
        from: None,
    };
    assert_eq!(rig.wants, [Want::Leave("boards".into()), follow]);
    assert_eq!(rig.boards.list().len(), 2, "it stays until then");
}

// Moves.

#[test]
fn a_move_shows_at_once_and_goes_back_if_it_is_refused() {
    let mut rig = Rig::ready();
    rig.call(|boards, now| boards.step(&id("c1"), Step::Right, now));
    assert_eq!(rig.column("doing"), ["c3", "c1"]);
    let spoken = Say::Speak("Card c1: The doing, 2 of 2".into());
    assert!(rig.says.contains(&spoken), "{:?}", rig.says);
    let open = rig.boards.board(&id("b")).unwrap();
    assert!(open.is_waiting(&id("c1")));
    assert!(rig.boards.is_busy());

    let (act, sent) = rig.sent();
    assert_eq!(sent.name(), "board.move_card");
    rig.refuses(act, Code::Conflict, "That column is full.");
    assert_eq!(rig.told(), ["That column is full."]);
    assert_eq!(rig.column("todo"), ["c1", "c2"]);
    let open = rig.boards.board(&id("b")).unwrap();
    assert!(!open.is_waiting(&id("c1")));
    assert!(!rig.boards.is_busy());
}

#[test]
fn a_step_that_leads_nowhere_says_so() {
    let mut rig = Rig::ready();
    rig.call(|boards, now| boards.step(&id("c1"), Step::Up, now));
    assert!(matches!(rig.says.last(), Some(Say::Speak(_))));
    rig.sends_nothing();
    let to = |column: &str| Slot {
        column: column.into(),
        before: None,
    };
    rig.call(|boards, now| boards.go(&id("c1"), to("doing"), now));
    rig.quiet();
    rig.call(|boards, now| boards.go(&id("c2"), to("doing"), now));
    assert_eq!(rig.told(), ["That column is full."]);
    rig.sends_nothing();
}

#[test]
fn without_the_right_nothing_moves_and_the_reason_is_told() {
    let mut rig = Rig::ready();
    let me = person(&[Permission::ViewKanban]);
    rig.call(|boards, now| boards.set_rights(Some(&me), now));
    rig.quiet();
    rig.call(|boards, now| boards.step(&id("c1"), Step::Right, now));
    rig.change(Change::Priority(Priority::High));
    rig.call(|boards, now| boards.archive_card(&id("c1"), true, now));
    let seen = rig.boards.board_seen(&id("b")).unwrap();
    rig.call(|boards, now| boards.delete_board(&id("b"), seen, now));
    rig.sends_nothing();
    assert_eq!(rig.told(), ["Your roles don’t allow this."; 4]);
    assert_eq!(rig.column("todo"), ["c1", "c2"]);
}

/// Somebody else puts a card on the board, and a comment on another card, before the yes.
#[test]
fn a_yes_deletes_only_what_was_there_at_the_question() {
    let mut rig = Rig::ready();
    let change = |changes: i64, name: &str| CardChange {
        id: id(name),
        card: Some(CardSummary {
            changes,
            ..summary(name, "todo")
        }),
    };
    for (seq, theirs) in [(2, change(0, "c9")), (3, change(1, "c1"))] {
        let board = rig.boards.board_seen(&id("b")).unwrap();
        let card = rig.boards.card_seen(&id("c1")).unwrap();
        rig.event("board:b", seq, "card", theirs.clone());
        rig.call(|boards, now| boards.delete_board(&id("b"), board, now));
        rig.sends_nothing();
        assert_eq!(rig.told(), [aulora_client_chat::seen::CHANGED]);
        rig.quiet();
        // Another card doesn't matter for the question about this one.
        if theirs.id == id("c1") {
            rig.call(|boards, now| boards.delete_card(&id("c1"), card, now));
            rig.sends_nothing();
            assert_eq!(rig.told(), [aulora_client_chat::seen::CHANGED]);
            rig.quiet();
        }
    }
    // The server hears what they saw, because more can have come to it by then.
    let card = rig.boards.card_seen(&id("c1")).unwrap();
    rig.call(|boards, now| boards.delete_card(&id("c1"), card, now));
    let Act::DeleteCard(sent) = rig.sent().1 else {
        panic!();
    };
    assert_eq!((sent.revision, sent.changes), (Some(1), Some(1)));
    let board = rig.boards.board_seen(&id("b")).unwrap();
    rig.call(|boards, now| boards.delete_board(&id("b"), board, now));
    let Act::DeleteBoard(sent) = rig.sent().1 else {
        panic!();
    };
    let cards = sent.cards.unwrap();
    assert_eq!(sent.revision, Some(1));
    assert_eq!((cards[&id("c1")], cards[&id("c9")]), (1, 0));
}

// Changes of a card.

#[test]
fn a_change_goes_over_what_somebody_else_did_meanwhile() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.change(Change::Priority(Priority::High));
    let shown = rig.sheet().card().unwrap();
    assert_eq!(shown.summary.priority, Priority::High);
    let (act, _) = rig.sent();
    rig.refuses(act, Code::Conflict, "Someone else changed this card.");
    let (ask, question) = rig.asked();
    assert_eq!(question.name(), "board.card");
    let mut theirs = card();
    theirs.summary.title = "Fix the roof".into();
    theirs.summary.revision = 4;
    rig.answers(ask, theirs);
    let (act, again) = rig.sent();
    assert_eq!(updated(&again).revision, 4);
    assert_eq!(updated(&again).priority, Some(Priority::High));
    rig.done(act, 5);
    let shown = rig.sheet().card().unwrap();
    assert_eq!(shown.summary.priority, Priority::High);
    assert_eq!(shown.summary.title, "Fix the roof");
    assert!(rig.told().is_empty());
    assert!(!rig.boards.is_busy());
}

#[test]
fn a_conflict_about_something_else_gives_its_reason() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.change(Change::Label("wood".into(), true));
    let (act, _) = rig.sent();
    rig.refuses(act, Code::Conflict, "One of the labels is gone.");
    let (ask, _) = rig.asked();
    rig.answers(ask, card());
    assert_eq!(rig.told(), ["One of the labels is gone."]);
    assert!(rig.sheet().card().unwrap().summary.labels.is_empty());
    rig.sends_nothing();
}

#[test]
fn others_can_not_be_quicker_forever() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.change(Change::Priority(Priority::Low));
    for revision in 2..7 {
        let (act, _) = rig.sent();
        rig.refuses(act, Code::Conflict, "Too old.");
        let (ask, _) = rig.asked();
        let mut theirs = card();
        theirs.summary.revision = revision;
        rig.answers(ask, theirs);
    }
    assert_eq!(rig.told().len(), 1);
    rig.sends_nothing();
    assert!(!rig.boards.is_busy());
}

#[test]
fn one_change_goes_after_the_other() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.change(Change::Priority(Priority::High));
    rig.change(Change::Person(id("mira"), true));
    let (act, _) = rig.sent();
    rig.sends_nothing();
    rig.done(act, 2);
    let (act, second) = rig.sent();
    assert_eq!(updated(&second).revision, 2);
    assert_eq!(updated(&second).assignees, Some(vec![id("mira")]));
    // The view closes, and the change still counts.
    rig.call(|boards, now| boards.close_card(&id("c1"), now));
    assert!(rig.boards.card(&id("c1")).is_some());
    rig.done(act, 3);
    assert!(rig.boards.card(&id("c1")).is_none());
}

#[test]
fn a_change_from_the_board_asks_for_the_card_first() {
    let mut rig = Rig::ready();
    rig.change(Change::Person(id("mira"), true));
    let (ask, question) = rig.asked();
    assert_eq!(question.name(), "board.card");
    let mut now = card();
    now.summary.assignees = vec![id("noor")];
    now.summary.revision = 3;
    rig.answers(ask, now);
    let (act, sent) = rig.sent();
    let people = updated(&sent).assignees.clone().unwrap();
    assert_eq!(people, [id("noor"), id("mira")], "nobody is thrown out");
    rig.done(act, 4);
    assert!(!rig.boards.is_busy());
}

#[test]
fn the_same_text_of_two_people_has_to_be_decided() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Notes, "Bring nails and tar");
    let mut theirs = card();
    theirs.notes = "Bring screws".into();
    theirs.summary.revision = 2;
    rig.event("card:c1", 2, "card", &theirs);
    assert_eq!(rig.state(&Spot::Notes), Some(&FormState::Contested));
    assert_eq!(rig.sheet().text(&Spot::Notes), "Bring nails and tar");
    assert_eq!(rig.sheet().saved(&Spot::Notes), Some("Bring screws"));
    // Saving alone doesn't decide it.
    rig.save(Spot::Notes);
    rig.sends_nothing();
    rig.call(|boards, now| boards.replace(&id("c1"), &Spot::Notes, now));
    assert_eq!(rig.state(&Spot::Notes), Some(&FormState::Saving));
    let (act, sent) = rig.sent();
    let notes = updated(&sent).notes.as_deref();
    assert_eq!(notes, Some("Bring nails and tar"));
    assert_eq!(updated(&sent).revision, 2);
    rig.done(act, 3);
    assert_eq!(rig.state(&Spot::Notes), None);
    assert_eq!(rig.sheet().text(&Spot::Notes), "Bring nails and tar");
}

#[test]
fn a_refused_text_stays_with_its_reason() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Title, " ");
    rig.save(Spot::Title);
    assert!(matches!(
        rig.state(&Spot::Title),
        Some(FormState::Refused(_))
    ));
    rig.write(Spot::Title, "Mend the roof");
    rig.save(Spot::Title);
    let (act, _) = rig.sent();
    // More is typed while it is on its way.
    rig.write(Spot::Title, "Mend the roof today");
    rig.refuses(act, Code::Invalid, "That title is too long.");
    let refused = FormState::Refused("That title is too long.".into());
    assert_eq!(rig.state(&Spot::Title), Some(&refused));
    assert_eq!(rig.sheet().text(&Spot::Title), "Mend the roof today");
    let shown = rig.sheet().card().unwrap();
    assert_eq!(
        shown.summary.title, "Card c1",
        "the card says what is saved"
    );
    rig.call(|boards, now| boards.discard(&id("c1"), &Spot::Title, now));
    assert_eq!(rig.sheet().text(&Spot::Title), "Card c1");
}

#[test]
fn a_new_line_of_the_checklist_leaves_an_empty_field() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::NewItem, "Ladder ");
    rig.save(Spot::NewItem);
    let (act, sent) = rig.sent();
    let lines = updated(&sent).checklist.as_ref().unwrap();
    assert_eq!(lines[1].text, "Ladder");
    assert_eq!(rig.sheet().card().unwrap().checklist.len(), 2);
    rig.done(act, 2);
    assert_eq!(rig.sheet().text(&Spot::NewItem), "");
    // Somebody else removes a line that is being changed.
    rig.write(Spot::Item("rope".into()), "Long rope");
    let mut theirs = card();
    theirs.checklist.clear();
    theirs.summary.revision = 3;
    rig.event("card:c1", 2, "card", theirs);
    rig.save(Spot::Item("rope".into()));
    rig.sends_nothing();
    let state = rig.state(&Spot::Item("rope".into()));
    assert!(matches!(state, Some(FormState::Refused(_))), "{state:?}");
    assert_eq!(rig.sheet().text(&Spot::Item("rope".into())), "Long rope");
}

/// The app ends before the answer, and nobody knows whether the server has the line. If the device
/// was full by then, it has the text, but not that it was sent.
#[test]
fn a_line_that_was_sent_before_a_restart_is_there_once() {
    for (got_there, is_full) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut rig = Rig::ready();
        rig.open_card();
        rig.write(Spot::NewItem, "Ladder ");
        rig.waits(500);
        rig.broken = is_full;
        rig.save(Spot::NewItem);
        let (_, sent) = rig.sent();
        let lines = updated(&sent).checklist.clone().unwrap();
        rig.broken = false;
        rig.restart();
        rig.enter();
        rig.open();
        rig.hears_board(9, snapshot());
        rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
        if is_full {
            // The old copy of the card doesn't say whether the line got there.
            rig.save(Spot::NewItem);
            let mut wants = rig.wants.iter();
            assert!(!wants.any(|want| matches!(want, Want::Change { .. })));
        } else {
            assert_eq!(rig.state(&Spot::NewItem), Some(&FormState::Unsure));
        }
        let mut now = card();
        if got_there {
            now.checklist.clone_from(&lines);
            now.summary.revision = 2;
        }
        rig.arrives("card:c1", 9, whole(now));
        if got_there {
            assert_eq!(rig.state(&Spot::NewItem), None);
            assert_eq!(rig.sheet().text(&Spot::NewItem), "");
            continue;
        }
        // The same line, so also if the first one is only late.
        rig.save(Spot::NewItem);
        let (act, sent) = rig.sent();
        assert_eq!(updated(&sent).checklist.as_ref(), Some(&lines));
        rig.done(act, 2);
        rig.write(Spot::NewItem, "Ladder");
        rig.save(Spot::NewItem);
        let (_, sent) = rig.sent();
        let again = updated(&sent).checklist.as_ref().unwrap();
        assert_eq!(again.len(), 3);
        assert_ne!(again[1].id, again[2].id, "whoever wants two gets two");
    }
}

/// The app can end at any moment after the server has the line. If this device didn't have its ID by
/// then, a retry would make a second one.
#[test]
fn a_line_leaves_only_once_this_device_has_its_id() {
    let new = |wants: &[Want]| {
        let changes = wants.iter();
        changes
            .filter(|want| matches!(want, Want::Change { .. }))
            .count()
    };
    for (spot, breaks) in [
        (None, false),
        (None, true),
        (Some(BoardSpot::NewColumn), false),
        (Some(BoardSpot::NewLabel), true),
    ] {
        let mut rig = Rig::ready();
        rig.open_card();
        match &spot {
            None => rig.write(Spot::NewItem, "Ladder"),
            Some(spot) => {
                let text = "Later".to_owned();
                rig.call(|boards, now| boards.write_board(&id("b"), spot, text, now));
            }
        }
        // The text alone is there already, from a pause in typing.
        rig.waits(500);
        rig.broken = breaks;
        let now = rig.now();
        let out = match &spot {
            None => rig.boards.save(&id("c1"), &Spot::NewItem, now),
            Some(spot) => rig.boards.save_board(&id("b"), spot, now),
        };
        assert_eq!(new(&out.wants), 0, "{spot:?}");
        // The store has it, or says that it can't take it.
        rig.take(out);
        assert_eq!(new(&rig.wants), 1, "{spot:?}");
        rig.sent();
        // It isn't sent twice.
        rig.waits(600_000);
        assert_eq!(new(&rig.wants), 0, "{spot:?}");
    }
}

#[test]
fn two_windows_share_what_someone_writes() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    rig.call(|boards, now| boards.open(&id("b"), now));
    rig.write(Spot::Notes, "Bring tar");
    rig.call(|boards, now| boards.close_card(&id("c1"), now));
    assert_eq!(rig.sheet().text(&Spot::Notes), "Bring tar");
    rig.call(|boards, now| boards.close(&id("b"), now));
    rig.call(|boards, now| boards.close_card(&id("c1"), now));
    assert!(rig.boards.card(&id("c1")).is_none());
    assert!(rig.boards.board(&id("b")).is_some(), "one window has it");
}

#[test]
fn what_someone_wrote_is_there_after_a_restart() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Notes, "Bring tar");
    rig.write(Spot::Comment, "I have a ladder");
    let new_card = BoardSpot::NewCard("todo".into());
    rig.call(|boards, now| boards.write_board(&id("b"), &new_card, "Paint".into(), now));
    assert_eq!(rig.wake, Some(500));
    rig.waits(500);
    rig.restart();
    rig.open();
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    assert_eq!(rig.sheet().text(&Spot::Notes), "Bring tar");
    assert_eq!(rig.sheet().text(&Spot::Comment), "I have a ladder");
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(open.text(&new_card), "Paint");

    // Somebody else changed the description while this device was off.
    let mut theirs = card();
    theirs.notes = "Bring screws".into();
    theirs.summary.revision = 2;
    rig.arrives("card:c1", 9, whole(theirs));
    assert_eq!(rig.state(&Spot::Notes), Some(&FormState::Contested));
}

/// Handing words to the store isn't enough: it can be full or locked.
#[test]
fn words_count_as_kept_once_the_store_has_them() {
    let why = "This device can’t keep what you write. Save it before you close Aulora.";
    let kept = |rig: &Rig| has_unsaved(&rig.store).unwrap();
    let mut rig = Rig::ready();
    rig.open_card();
    rig.broken = true;
    rig.write(Spot::Notes, "Bring");
    rig.waits(500);
    rig.write(Spot::Notes, "Bring tar");
    rig.waits(500);
    assert_eq!(rig.told(), [why], "it is said once");
    assert!(rig.boards.is_busy() && !kept(&rig));
    // The store doesn't have them, so whoever comes back finds them here.
    rig.call(|boards, now| boards.close_card(&id("c1"), now));
    rig.call(|boards, now| boards.close(&id("b"), now));
    assert!(rig.boards.card(&id("c1")).is_none());
    rig.open();
    rig.call(|boards, now| boards.open_card(&id("c1"), Some(&id("b")), now));
    assert_eq!(rig.sheet().text(&Spot::Notes), "Bring tar");
    // It tries again by itself, less and less often.
    let next = rig.wake.unwrap();
    assert!((1..=2_000).contains(&next), "{next}");
    rig.broken = false;
    rig.waits(next);
    assert!(!rig.boards.is_busy() && kept(&rig));

    // What someone takes back is thrown away there too, and at the latest before the app ends.
    rig.broken = true;
    rig.quiet();
    rig.call(|boards, now| boards.discard(&id("c1"), &Spot::Notes, now));
    rig.waits(500);
    assert!(rig.told().is_empty(), "nobody misses it");
    assert!(kept(&rig));
    rig.broken = false;
    rig.call(Boards::pause);
    assert!(!kept(&rig));
    rig.restart();
    assert_eq!(rig.boards.has_unsaved(), Some(false));
}

/// After a long time without a connection the store hides everything until the server has
/// accepted the account again. The app starts before that, and somebody writes.
#[test]
fn words_that_could_not_be_read_are_not_written_over() {
    let mut rig = Rig::ready();
    rig.open_card();
    let new_card = BoardSpot::NewCard("todo".into());
    let title = |rig: &mut Rig, text: &str| {
        rig.call(|boards, now| boards.write_board(&id("b"), &new_card, text.into(), now));
    };
    rig.write(Spot::Notes, "Bring nails and tar");
    rig.write(Spot::Comment, "I have a ladder");
    title(&mut rig, "Paint");
    rig.waits(500);
    rig.time.0.fetch_add(15 * 24 * 60 * 60 * 1000, Relaxed);
    rig.restart();
    assert!(has_unsaved(&rig.store).is_err());
    assert_eq!(rig.boards.has_unsaved(), None, "nobody knows");
    rig.enter();
    rig.open();
    rig.hears_board(9, snapshot());
    rig.open_card();
    rig.write(Spot::Notes, "Bring nails and rope");
    title(&mut rig, "Oil");
    rig.waits(500);
    assert_eq!(rig.told(), [words::NOT_KEPT]);
    rig.waits(5_000);
    assert_eq!(rig.told(), [words::NOT_KEPT, words::UNREAD]);

    // It is read again by itself, and nothing of either is lost. What was to be written meanwhile
    // doesn't get in between.
    rig.store.authorize().unwrap();
    rig.waits(600_000);
    let there = |rig: &Rig| {
        // Both have changed the same line, so somebody has to choose.
        let notes = rig.sheet().form(&Spot::Notes).unwrap();
        assert_eq!(notes.state, FormState::Earlier);
        assert_eq!(notes.writing.text, "Bring nails and rope");
        assert_eq!(notes.earlier[0].text, "Bring nails and tar");
        assert_eq!(rig.sheet().text(&Spot::Comment), "I have a ladder");
        let open = rig.boards.board(&id("b")).unwrap();
        assert_eq!(open.text(&new_card), "Paint Oil");
        assert_eq!(rig.boards.has_unsaved(), Some(true));
    };
    there(&rig);
    rig.comes_back();
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    there(&rig);

    // Nothing leaves before that, and then only the one that was chosen.
    rig.enter();
    rig.hears_board(10, snapshot());
    rig.open_card();
    there(&rig);
    rig.save(Spot::Notes);
    rig.sends_nothing();
    rig.call(|boards, now| boards.discard(&id("c1"), &Spot::Notes, now));
    assert_eq!(rig.state(&Spot::Notes), Some(&FormState::Writing));
    rig.save(Spot::Notes);
    let (_, sent) = rig.sent();
    assert_eq!(updated(&sent).notes.as_deref(), Some("Bring nails and tar"));
}

/// The title and the name of a board are one line, so two changes of it are never one.
#[test]
fn two_drafts_of_a_title_never_become_a_third_one() {
    let mut rig = Rig::ready();
    rig.open_card();
    let name = |rig: &mut Rig, text: &str| {
        let text = text.to_owned();
        rig.call(|boards, now| boards.write_board(&id("b"), &BoardSpot::Name, text, now));
    };
    rig.write(Spot::Title, "Room 12");
    name(&mut rig, "House 12");
    rig.waits(500);
    rig.time.0.fetch_add(15 * 24 * 60 * 60 * 1000, Relaxed);
    rig.restart();
    rig.enter();
    rig.open();
    rig.hears_board(9, snapshot());
    rig.open_card();
    rig.write(Spot::Title, "Room 13");
    name(&mut rig, "House 13");
    rig.waits(500);
    rig.waits(5_000);
    rig.store.authorize().unwrap();
    rig.waits(600_000);
    rig.quiet();
    assert_eq!(rig.state(&Spot::Title), Some(&FormState::Earlier));
    rig.save(Spot::Title);
    rig.call(|boards, now| boards.save_board(&id("b"), &BoardSpot::Name, now));
    rig.sends_nothing();
    rig.call(|boards, now| boards.replace(&id("c1"), &Spot::Title, now));
    let (_, sent) = rig.sent();
    assert_eq!(updated(&sent).title.as_deref(), Some("Room 13"));
    rig.call(|boards, now| boards.replace_board(&id("b"), &BoardSpot::Name, now));
    let Act::UpdateBoard(sent) = rig.sent().1 else {
        panic!("no change of the board");
    };
    assert_eq!(sent.name.as_deref(), Some("House 13"));
}

/// The app ends before the answer to a save, and what was typed since is the text from before.
#[test]
fn a_change_undone_during_its_save_survives_the_end_of_the_app() {
    for got_there in [true, false] {
        let mut rig = Rig::ready();
        rig.open_card();
        rig.write(Spot::Notes, "Bring tar");
        rig.save(Spot::Notes);
        let (_, act) = rig.sent();
        assert!(matches!(act, Act::UpdateCard(_)));
        rig.write(Spot::Notes, "Bring nails");
        assert_eq!(rig.boards.has_unsaved(), Some(true));
        rig.waits(500);
        rig.restart();
        rig.open();
        rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
        // This device has the card from before the save, which decides nothing.
        rig.save(Spot::Notes);
        assert_eq!(rig.sheet().text(&Spot::Notes), "Bring nails");
        assert_eq!(rig.boards.has_unsaved(), Some(true));

        let mut now = card();
        if got_there {
            now.notes = "Bring tar".into();
            now.summary.revision = 2;
        }
        rig.arrives("card:c1", 9, whole(now));
        assert_eq!(rig.sheet().text(&Spot::Notes), "Bring nails");
        // What the store still has from before counts too, until it is written down anew.
        rig.waits(500);
        assert_eq!(rig.boards.has_unsaved(), Some(got_there));
        let state = got_there.then_some(&FormState::Writing);
        assert_eq!(rig.state(&Spot::Notes), state);
    }
}

#[test]
fn whoever_signs_out_loses_what_the_server_lacks() {
    let (boards, _) = Boards::new();
    assert_eq!(boards.has_unsaved(), None, "the store hasn't said it yet");
    let has = |rig: &Rig| rig.boards.has_unsaved().expect("the store has said it");
    let mut rig = Rig::ready();
    rig.open_card();
    assert!(!has(&rig));

    // On an open card, on a closed one, and after a restart.
    rig.write(Spot::Notes, "Bring tar");
    assert!(has(&rig));
    rig.call(|boards, now| boards.close_card(&id("c1"), now));
    rig.call(|boards, now| boards.close(&id("b"), now));
    assert!(rig.boards.card(&id("c1")).is_none());
    assert!(has(&rig));
    rig.restart();
    assert!(has(&rig));
    rig.open();
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    rig.call(|boards, now| boards.discard(&id("c1"), &Spot::Notes, now));
    rig.waits(500);
    assert!(!has(&rig));
    rig.restart();
    assert!(!has(&rig));

    // On the board itself.
    let mut rig = Rig::ready();
    let new_card = BoardSpot::NewCard("todo".into());
    rig.call(|boards, now| boards.write_board(&id("b"), &new_card, "Paint".into(), now));
    assert!(has(&rig));

    // A comment that waits in the outbox, until the server has it.
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Comment, "I have a ladder");
    rig.call(|boards, now| boards.comment(&id("c1"), vec![], now));
    rig.posts();
    rig.waits(500);
    assert!(has(&rig));
    rig.takes(None);
    assert!(!has(&rig));

    // A change without an answer, and a file on its way.
    rig.change(Change::Priority(Priority::High));
    assert!(has(&rig));
    let (act, _) = rig.sent();
    rig.done(act, 2);
    assert!(!has(&rig));
    rig.attach(false);
    assert!(has(&rig));
}

#[test]
fn a_change_without_a_connection_waits_and_says_so() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.cut();
    rig.quiet();
    rig.change(Change::Priority(Priority::High));
    assert!(rig.boards.is_busy(), "the app asks before it ends");
    let open = rig.boards.board(&id("b")).unwrap();
    assert!(open.is_waiting(&id("c1")));
    let (act, _) = rig.sent();
    rig.hear(News::Link(Link::Online));
    rig.done(act, 2);
    assert!(!rig.boards.is_busy());
}

// Comments.

#[test]
fn a_comment_leaves_its_field_at_once_and_is_never_lost() {
    let mut rig = Rig::ready();
    rig.open_card();
    let send = |rig: &mut Rig| {
        rig.call(|boards, now| boards.comment(&id("c1"), vec![id("noor")], now));
        rig.posts();
    };
    send(&mut rig);
    assert!(rig.outbox.is_empty(), "there is nothing to say");
    rig.write(Spot::Comment, "@Noor the long one");
    send(&mut rig);
    send(&mut rig);
    assert_eq!(rig.outbox.len(), 1);
    assert_eq!(rig.outbox[0].name, "board.add_comment");
    assert_eq!(rig.outbox[0].stream, "board:b");
    assert_eq!(rig.outbox[0].args["mentions"], json!(["noor"]));
    assert_eq!(rig.sheet().text(&Spot::Comment), "");
    assert_eq!(rig.sheet().coming()[0].text, "@Noor the long one");
    assert!(!rig.boards.is_busy(), "the app can end now");

    // It ends, and the comment is there again, with nothing left in the field.
    rig.waits(500);
    rig.restart();
    rig.tells();
    rig.enter();
    rig.open();
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    rig.arrives("card:c1", 2, whole(card()));
    assert_eq!(rig.sheet().coming().len(), 1);
    assert_eq!(rig.sheet().text(&Spot::Comment), "");
    rig.takes(Some("Slow down."));
    let refused = rig.sheet().coming()[0].clone();
    assert_eq!(refused.problem.as_deref(), Some("Slow down."));
    rig.call(|boards, now| boards.send_again(refused.number, now));
    rig.posts();
    assert_eq!(rig.sheet().coming().len(), 1);
    assert_eq!(rig.sheet().coming()[0].problem, None);
    rig.takes(None);
    assert!(rig.sheet().coming().is_empty());
}

#[test]
fn words_that_this_device_can_not_store_say_so() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Comment, "The long one");
    rig.call(|boards, now| boards.comment(&id("c1"), vec![], now));
    assert!(rig.boards.is_busy(), "nobody has it yet");
    let Some(Want::Post(Post::New(posting))) = rig.wants.pop() else {
        panic!("{:?}", rig.wants);
    };
    let why = Err("The disk is full.".to_owned());
    rig.call(|boards, now| boards.written(&posting.id, why, now));
    let one = rig.sheet().coming()[0].clone();
    assert_eq!(one.problem.as_deref(), Some("The disk is full."));
    rig.call(|boards, now| boards.give_up(one.number, now));
    assert!(rig.sheet().coming().is_empty());
}

#[test]
fn a_refusal_that_nobody_sees_is_told() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Comment, "The long one");
    rig.call(|boards, now| boards.comment(&id("c1"), vec![], now));
    rig.posts();
    rig.call(|boards, now| boards.close_card(&id("c1"), now));
    rig.quiet();
    rig.takes(Some("Slow down."));
    assert_eq!(
        rig.told(),
        ["Comment on “Card c1” wasn’t saved. Slow down."]
    );
    // It waits there for a decision.
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    assert_eq!(rig.sheet().coming().len(), 1);
}

#[test]
fn only_ones_own_comments_can_be_changed_and_older_ones_can_be_loaded() {
    let mut rig = Rig::ready();
    let me = person(&[Permission::ViewKanban, Permission::CommentKanban]);
    rig.call(|boards, now| boards.set_rights(Some(&me), now));
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    let mut found = whole(card());
    let own = comment("k2", "mira", "Mine");
    found.comments.comments.insert(0, own);
    let before = Cursor {
        at: 5,
        id: "k1".into(),
    };
    found.comments.next = Some(before.clone());
    rig.arrives("card:c1", 1, found);
    rig.quiet();
    rig.call(|boards, now| boards.delete_comment(&id("c1"), &id("k1"), 0, now));
    assert_eq!(rig.told(), ["Your roles don’t allow this."]);
    let spot = Spot::EditComment(id("k2"));
    rig.write(spot.clone(), "Mine, better");
    rig.save(spot.clone());
    let (act, sent) = rig.sent();
    assert_eq!(sent.name(), "board.edit_comment");
    rig.done(act, 1);
    assert_eq!(rig.state(&spot), None);

    assert!(rig.sheet().has_older());
    rig.quiet();
    rig.call(|boards, now| boards.load_older(&id("c1"), now));
    rig.call(|boards, now| boards.load_older(&id("c1"), now));
    let (ask, _) = rig.asked();
    rig.sends_nothing();
    let page = CommentPage {
        comments: vec![comment("k0", "tam", "First")],
        next: None,
    };
    rig.answers(ask, page);
    assert_eq!(rig.sheet().comments().len(), 3);
    assert!(!rig.sheet().has_older());
}

/// The old answer goes on where the comments ended then. By now others are here, and nobody would
/// see that some between them are missing.
#[test]
fn an_answer_about_older_comments_is_only_for_those_that_it_goes_on_from() {
    let at = |name: &str| Cursor {
        at: 5,
        id: id(name).to_string(),
    };
    let page = |names: &[&str], next: Option<&str>| CommentPage {
        comments: names.iter().map(|k| comment(k, "noor", k)).collect(),
        next: next.map(at),
    };
    let whole = |comments: CommentPage| CardSnapshot {
        comments,
        ..whole(card())
    };
    let names = |rig: &Rig| -> Vec<String> {
        let all = rig.sheet().comments().iter();
        all.map(|own| own.id.to_string()).collect()
    };
    for closes in [true, false] {
        let mut rig = Rig::ready();
        rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
        rig.arrives("card:c1", 1, whole(page(&["k3", "k2"], Some("k2"))));
        rig.quiet();
        rig.call(|boards, now| boards.load_older(&id("c1"), now));
        let (old, _) = rig.asked();
        assert!(rig.sheet().is_loading_older());
        // Somebody writes another one, and the card comes anew.
        if closes {
            rig.call(|boards, now| boards.close_card(&id("c1"), now));
            rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
        }
        rig.arrives("card:c1", 2, whole(page(&["k4", "k3"], Some("k3"))));
        assert!(!rig.sheet().is_loading_older());
        rig.quiet();
        rig.answers(old, page(&["k1"], None));
        assert_eq!(names(&rig), ["k4", "k3"]);
        assert!(rig.sheet().has_older(), "k2 isn't here");

        rig.call(|boards, now| boards.load_older(&id("c1"), now));
        let (ask, question) = rig.asked();
        let wanted = aulora_api::board::Comments {
            card: id("c1"),
            before: Some(at("k3")),
        };
        assert_eq!(question, Question::from(wanted));
        rig.answers(ask, page(&["k2", "k1"], None));
        assert_eq!(names(&rig), ["k4", "k3", "k2", "k1"]);
        assert!(!rig.sheet().has_older() && !rig.sheet().is_loading_older());
    }
}

/// The same person changes one comment on two devices.
#[test]
fn a_comment_that_was_changed_elsewhere_is_never_written_over_unseen() {
    let mut rig = Rig::ready();
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    let mut found = whole(card());
    found.comments.comments = vec![comment("k2", "mira", "Mine")];
    rig.arrives("card:c1", 1, found);
    rig.quiet();
    let spot = Spot::EditComment(id("k2"));
    let revision = |act: &Act| match act {
        Act::EditComment(edit) => edit.revision,
        other => panic!("{other:?}"),
    };
    // One edit after the other, before the first one's event is here.
    rig.write(spot.clone(), "Mine, better");
    rig.save(spot.clone());
    let (act, sent) = rig.sent();
    assert_eq!(revision(&sent), 0);
    rig.done(act, 1);
    assert_eq!(rig.state(&spot), None);
    assert_eq!(rig.sheet().text(&spot), "Mine, better");
    rig.write(spot.clone(), "Mine, best");
    rig.save(spot.clone());
    let (act, sent) = rig.sent();
    assert_eq!(revision(&sent), 1);
    // The other device was faster, and this one hasn't heard of it yet.
    rig.refuses(act, Code::Conflict, "It was changed meanwhile.");
    assert_eq!(rig.state(&spot), Some(&FormState::Contested));
    rig.call(|boards, now| boards.replace(&id("c1"), &spot, now));
    let (act, sent) = rig.sent();
    assert_eq!(revision(&sent), 1, "nobody can agree to what isn't here");
    rig.refuses(act, Code::Conflict, "It was changed meanwhile.");
    let mut theirs = comment("k2", "mira", "From the phone");
    theirs.revision = 2;
    let change = CommentChange {
        id: id("k2"),
        comment: Some(theirs),
    };
    rig.event("card:c1", 2, "comment", change);
    assert_eq!(rig.state(&spot), Some(&FormState::Contested));
    assert_eq!(rig.sheet().text(&spot), "Mine, best");
    assert_eq!(rig.sheet().saved(&spot), Some("From the phone"));
    rig.save(spot.clone());
    rig.sends_nothing();
    rig.call(|boards, now| boards.replace(&id("c1"), &spot, now));
    let (act, sent) = rig.sent();
    assert_eq!(revision(&sent), 2);
    rig.done(act, 3);
    assert_eq!(rig.state(&spot), None);
    assert_eq!(rig.sheet().saved(&spot), Some("Mine, best"));
}

/// The text of an older comment is only here once someone loads it.
#[test]
fn an_older_comment_is_never_written_over_unseen() {
    let spot = Spot::EditComment(id("k0"));
    let older = |body: &str, revision| {
        let mut own = comment("k0", "mira", body);
        (own.at, own.revision) = (1, revision);
        CommentPage {
            comments: vec![own],
            next: None,
        }
    };
    let begin = |rig: &mut Rig, head| {
        rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
        let mut found = whole(card());
        found.comments.next = Some(Cursor {
            at: 5,
            id: "k1".into(),
        });
        rig.arrives("card:c1", head, found);
        rig.quiet();
        rig.call(|boards, now| boards.load_older(&id("c1"), now));
        rig.asked().0
    };
    let mut rig = Rig::ready();
    let ask = begin(&mut rig, 1);
    rig.answers(ask, older("Mine", 0));
    rig.write(spot.clone(), "Mine, better");
    rig.waits(500);

    // The app starts again, and meanwhile the same person changed it on the phone.
    rig.restart();
    rig.enter();
    rig.open();
    let ask = begin(&mut rig, 2);
    rig.answers(ask, older("From the phone", 1));
    assert_eq!(rig.state(&spot), Some(&FormState::Contested));
    assert_eq!(rig.sheet().text(&spot), "Mine, better");
    rig.save(spot.clone());
    rig.sends_nothing();
    rig.call(|boards, now| boards.replace(&id("c1"), &spot, now));
    assert_eq!(rig.sent().1.name(), "board.edit_comment");
}

/// Whoever signs out is asked about it, wherever it is.
#[test]
fn what_someone_wrote_is_known_until_the_server_has_it() {
    let mark = |rig: &Rig| rig.boards.unsaved_mark();
    let kept = |rig: &Rig| has_unsaved(&rig.store).unwrap();
    let mut rig = Rig::ready();
    rig.open_card();
    assert_eq!((mark(&rig), kept(&rig)), (None, false));
    rig.write(Spot::Notes, "Bring tar");
    let first = mark(&rig);
    assert!(first.is_some());
    rig.waits(500);
    // The device has it now. That is no other text.
    assert_eq!((mark(&rig), kept(&rig)), (first, true));
    rig.write(Spot::Comment, "I have a ladder");
    let both = mark(&rig);
    assert!(both.is_some() && both != first);

    // Nobody looks at it any more, and then the app starts again.
    rig.call(|boards, now| boards.close_card(&id("c1"), now));
    rig.call(|boards, now| boards.close(&id("b"), now));
    assert!(rig.boards.card(&id("c1")).is_none());
    assert_eq!(mark(&rig), both);
    rig.restart();
    assert_eq!((mark(&rig), kept(&rig)), (both, true));
    rig.open();
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    assert_eq!(mark(&rig), both);
    for spot in [Spot::Notes, Spot::Comment] {
        rig.call(|boards, now| boards.discard(&id("c1"), &spot, now));
    }
    assert_eq!(mark(&rig), None);
    rig.waits(500);
    assert!(!kept(&rig));

    // A comment counts until the outbox has it, which names it from then on.
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Comment, "I have a ladder");
    rig.call(|boards, now| boards.comment(&id("c1"), vec![], now));
    assert!(mark(&rig).is_some());
    rig.posts();
    rig.waits(500);
    assert_eq!((mark(&rig), kept(&rig)), (None, false));

    // What was written on the board itself goes with the access to it.
    let new_card = BoardSpot::NewCard("todo".into());
    rig.call(|boards, now| boards.write_board(&id("b"), &new_card, "Paint".into(), now));
    rig.waits(500);
    assert!(mark(&rig).is_some() && kept(&rig));
    rig.closes("board:b");
    assert_eq!((mark(&rig), kept(&rig)), (None, false));

    // Nobody knows what is in a store that can't be read.
    let _ = rig.store.deny();
    assert!(has_unsaved(&rig.store).is_err());
}

// Access that ends.

#[test]
fn when_access_ends_everything_goes_and_the_words_come_back_once() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Comment, "I have a ladder");
    rig.waits(500);
    rig.change(Change::Priority(Priority::High));
    rig.call(|boards, now| boards.find_cards(1, wanted("c1"), now));
    let (ask, _) = rig.asked();
    let hits = vec![CardHit {
        board: id("b"),
        card: summary("c1", "todo"),
    }];
    rig.answers(ask, CardPage { hits, next: None });
    let (act, _) = rig.sent();
    rig.quiet();

    rig.closes("board:b");
    rig.closes("card:c1");
    let words = [("Comment on “Card c1”", "I have a ladder")];
    assert_eq!(rig.rescued(), words);
    let open = rig.boards.board(&id("b")).unwrap();
    assert!(open.fresh().is_gone() && open.board().is_none());
    assert!(rig.column("todo").is_empty());
    let sheet = rig.sheet();
    assert!(sheet.fresh().is_gone() && sheet.card().is_none());
    assert!(sheet.comments().is_empty());
    assert_eq!(sheet.text(&Spot::Comment), "");
    assert!(rig.boards.search(1).unwrap().hits.is_empty());
    // An answer that is still on its way is for nobody.
    rig.quiet();
    rig.refuses(act, Code::Denied, "Not here.");
    assert!(rig.told().is_empty());
    rig.write(Spot::Comment, "More");
    rig.waits(5000);

    rig.restart();
    rig.open();
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(*open.fresh(), Fresh::Loading, "nothing of it is left");
    rig.call(|boards, now| boards.open_card(&id("c1"), Some(&id("b")), now));
    assert_eq!(rig.sheet().text(&Spot::Comment), "");
    assert!(rig.sheet().card().is_none());
}

#[test]
fn words_on_a_card_that_is_closed_come_back_too() {
    let write = |rig: &mut Rig| {
        rig.open_card();
        rig.write(Spot::Notes, "Bring tar");
        rig.call(|boards, now| boards.close_card(&id("c1"), now));
    };
    let words = |what: &'static str| vec![(what, "Bring tar")];
    // The board closes while someone looks at it.
    let mut rig = Rig::ready();
    write(&mut rig);
    rig.write(Spot::Comment, "Nobody has it open, so this goes nowhere");
    // Something else can empty the store before this hears of it.
    let _ = rig.store.purge(&["board:b"]);
    rig.closes("board:b");
    assert_eq!(rig.rescued(), words("Description on “Card c1”"));
    rig.quiet();
    rig.closes("board:b");
    assert!(rig.rescued().is_empty(), "only once");

    // It goes while the device is off, and nobody opens it afterwards.
    let mut rig = Rig::ready();
    write(&mut rig);
    rig.restart();
    rig.hear(News::Link(Link::Online));
    rig.arrives("boards", 8, vec![listed("other")]);
    assert_eq!(rig.rescued(), words("Description on a card"));
    rig.restart();
    rig.closes("workspace");
    assert!(rig.rescued().is_empty());
}

/// The server was faster than the store, so somebody can write on the card before anybody knows
/// what is left there from before.
#[test]
fn a_card_that_closes_before_the_store_has_answered_keeps_its_words() {
    for (left, comes_back) in [(false, false), (true, false), (true, true)] {
        let mut rig = Rig::ready();
        if left {
            rig.open_card();
            rig.write(Spot::Notes, "Bring tar");
            rig.call(|boards, now| boards.close_card(&id("c1"), now));
            assert!(rig.boards.card(&id("c1")).is_none());
        }
        rig.held = Some(VecDeque::new());
        rig.open_card();
        rig.write(Spot::Comment, "Who has a ladder?");
        rig.call(|boards, now| boards.close_card(&id("c1"), now));
        rig.waits(5000);
        assert!(rig.boards.is_busy(), "nothing else has these words");
        if comes_back {
            rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
            assert_eq!(rig.sheet().text(&Spot::Comment), "Who has a ladder?");
        }
        rig.frees();
        assert_eq!(rig.boards.card(&id("c1")).is_some(), comes_back);
        rig.waits(5000);
        assert!(!rig.boards.is_busy());

        rig.restart();
        rig.open();
        rig.call(|boards, now| boards.open_card(&id("c1"), Some(&id("b")), now));
        assert_eq!(rig.sheet().text(&Spot::Comment), "Who has a ladder?");
        let notes = if left { "Bring tar" } else { "Bring nails" };
        assert_eq!(rig.sheet().text(&Spot::Notes), notes);
    }
}

/// The same, and somebody deletes the card meanwhile.
#[test]
fn words_on_a_card_that_goes_before_the_store_has_answered_stay_on_its_board() {
    let mut rig = Rig::ready();
    rig.held = Some(VecDeque::new());
    rig.open_card();
    rig.write(Spot::Comment, "Who has a ladder?");
    let gone = CardChange {
        id: id("c1"),
        card: None,
    };
    rig.event("board:b", 2, "card", gone);
    rig.closes("card:c1");
    let there = stray("Comment on a card", "Who has a ladder?");
    assert_eq!(rig.strays(), there);
    rig.frees();
    assert_eq!(rig.strays(), there);
    rig.comes_back();
    assert_eq!(rig.strays(), there);
}

#[test]
fn what_is_in_the_outbox_goes_with_the_access_and_its_words_come_back() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Comment, "The long one");
    rig.call(|boards, now| boards.comment(&id("c1"), vec![], now));
    rig.posts();
    rig.closes("board:b");
    assert_eq!(rig.rescued(), [("Comment on “Card c1”", "The long one")]);
    rig.posts();
    assert!(rig.outbox.is_empty());
}

// What didn't get in.

impl Rig {
    fn strays(&self) -> Vec<(String, String)> {
        let all = self.boards.strays(&id("b")).into_iter();
        all.map(|stray| (stray.what, stray.text)).collect()
    }

    fn key(&self) -> StrayKey {
        self.boards.strays(&id("b")).remove(0).key
    }

    /// Somebody throws it away as it is now.
    fn drops(&mut self, key: &StrayKey) {
        let all = self.boards.strays(&id("b")).into_iter();
        let text = all.filter(|own| own.key == *key).map(|own| own.text).next();
        let seen = Seen::of(&text.unwrap());
        self.call(|boards, now| boards.drop_stray(&id("b"), key, seen, now));
    }

    /// The app starts again, and somebody looks at the board, still without a connection.
    fn comes_back(&mut self) {
        self.restart();
        self.tells();
        self.open();
    }
}

fn stray(what: &str, text: &str) -> Vec<(String, String)> {
    vec![(what.to_owned(), text.to_owned())]
}

fn without_doing(revision: i64) -> Board {
    let mut own = board();
    own.columns.remove(1);
    own.revision = revision;
    own
}

#[test]
fn a_refused_card_without_a_column_waits_until_somebody_decides() {
    let write = || {
        let mut rig = Rig::ready();
        let spot = BoardSpot::NewCard("doing".into());
        rig.call(|boards, now| boards.write_board(&id("b"), &spot, "Paint".into(), now));
        rig.call(|boards, now| boards.save_board(&id("b"), &spot, now));
        rig.posts();
        assert_eq!(rig.column("doing"), ["c3", "Paint"]);
        rig.quiet();
        rig
    };
    let there = stray("New card on “Trail”", "Paint");
    for column_first in [true, false] {
        let mut rig = write();
        if column_first {
            rig.event("board:b", 2, "board", without_doing(2));
            assert!(rig.strays().is_empty(), "it can still arrive");
            rig.takes(Some("That column is gone."));
        } else {
            rig.takes(Some("That column is full."));
            assert!(rig.strays().is_empty(), "it stands there with its reason");
            assert_eq!(rig.column("doing"), ["c3", "Paint"]);
            rig.event("board:b", 2, "board", without_doing(2));
        }
        assert_eq!(rig.strays(), there);
        assert_eq!(rig.told().len(), 1, "{:?}", rig.told());
        // Nobody has looked, and the app ends.
        assert!(rig.rescued().is_empty());
        rig.posts();
        rig.comes_back();
        assert_eq!((rig.strays(), rig.outbox.len()), (there.clone(), 1));
        if column_first {
            // It goes into another column. The old one goes once the outbox has the new one.
            rig.enter();
            let key = rig.key();
            rig.call(|boards, now| boards.put_stray(&id("b"), &key, "todo", now));
            assert!(rig.strays().is_empty());
            rig.posts();
            assert_eq!(rig.column("todo"), ["c1", "c2", "Paint"]);
            rig.posts();
            assert_eq!(rig.outbox.len(), 1);
            assert_eq!(rig.outbox[0].args["column"], "todo");
        } else {
            let key = rig.key();
            rig.drops(&key);
            rig.posts();
            assert!(rig.outbox.is_empty());
        }
        rig.comes_back();
        assert!(rig.strays().is_empty());
    }
}

#[test]
fn a_draft_whose_place_is_gone_can_still_be_found() {
    let mut rig = Rig::ready();
    rig.open_card();
    let new_card = BoardSpot::NewCard("doing".into());
    rig.call(|boards, now| boards.write_board(&id("b"), &new_card, "Paint".into(), now));
    let line = Spot::Item("rope".into());
    rig.write(line.clone(), "Long rope");
    let comment = Spot::EditComment(id("k1"));
    rig.write(comment.clone(), "Which one?");
    assert!(rig.strays().is_empty());
    rig.event("board:b", 2, "board", without_doing(2));
    let mut theirs = card();
    theirs.checklist.clear();
    theirs.summary.revision = 2;
    rig.event("card:c1", 2, "card", theirs);
    let deleted = CommentChange {
        id: id("k1"),
        comment: None,
    };
    rig.event("card:c1", 3, "comment", deleted);
    let all = [
        stray("New card on “Trail”", "Paint"),
        stray("Edited comment on “Card c1”", "Which one?"),
        stray("Line of the checklist on “Card c1”", "Long rope"),
    ]
    .concat();
    assert_eq!(rig.strays(), all);

    rig.waits(5_000);
    rig.comes_back();
    assert_eq!(rig.strays(), stray("New card on “Trail”", "Paint"));
    rig.enter();
    let key = rig.key();
    rig.call(|boards, now| boards.put_stray(&id("b"), &key, "todo", now));
    rig.posts();
    assert_eq!(rig.column("todo"), ["c1", "c2", "Paint"]);
    // The card says the rest, once it is open.
    assert!(rig.strays().is_empty());
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    assert_eq!(rig.strays().len(), 2);
    for spot in [line, comment] {
        let key = StrayKey::Card(id("c1"), spot);
        rig.drops(&key);
    }
    assert!(rig.strays().is_empty());
    rig.waits(500);
    assert!(!has_unsaved(&rig.store).unwrap());
}

#[test]
fn what_someone_wrote_on_a_deleted_card_stays_until_they_have_seen_it() {
    let deleted = || CardChange {
        id: id("c1"),
        card: None,
    };
    for is_open in [true, false] {
        let mut rig = Rig::ready();
        rig.open_card();
        rig.write(Spot::Notes, "Bring tar");
        if is_open {
            // Not even half a second has passed.
            rig.closes("card:c1");
        } else {
            rig.call(|boards, now| boards.close_card(&id("c1"), now));
        }
        rig.event("board:b", 2, "card", deleted());
        assert_eq!(rig.column("todo"), ["c2"]);
        let there = stray("Description on a card", "Bring tar");
        assert_eq!(rig.strays(), there);
        assert!(rig.rescued().is_empty() && !rig.told().is_empty());
        rig.comes_back();
        assert_eq!(rig.strays(), there);
        if is_open {
            let key = rig.key();
            rig.drops(&key);
            assert!(rig.strays().is_empty() && !has_unsaved(&rig.store).unwrap());
        } else {
            // If the board goes too, nothing of it may stay here.
            rig.closes("board:b");
            assert_eq!(rig.rescued(), [("Description on a card", "Bring tar")]);
            assert!(!has_unsaved(&rig.store).unwrap());
        }
    }
    // It went while the app was closed.
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Notes, "Bring tar");
    rig.waits(500);
    rig.comes_back();
    assert!(rig.strays().is_empty());
    let mut without = snapshot();
    without.cards.remove(0);
    rig.hears_board(9, without);
    assert_eq!(rig.strays().len(), 1);
}

/// The outbox is full or the disk is, and the card is closed before anyone knows.
#[test]
fn a_comment_that_the_outbox_does_not_take_is_kept() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.write(Spot::Comment, "The long one");
    rig.call(|boards, now| boards.comment(&id("c1"), vec![], now));
    rig.call(|boards, now| boards.close_card(&id("c1"), now));
    let own = rig.wants.iter().find_map(|want| match want {
        Want::Post(Post::New(posting)) => Some(posting.id.clone()),
        _ => None,
    });
    let own = own.unwrap();
    rig.quiet();
    let why = Err("Too much is waiting.".to_owned());
    rig.call(|boards, now| boards.written(&own, why, now));
    let told = "Comment on “Card c1” wasn’t saved. Too much is waiting.";
    assert_eq!(rig.told(), [told]);
    let there = stray("Comment on “Card c1”", "The long one");
    assert_eq!(rig.strays(), there);
    rig.waits(500);
    assert!(has_unsaved(&rig.store).unwrap());
    rig.comes_back();
    assert_eq!(rig.strays(), there);
    let again = rig.boards.strays(&id("b"))[0].again.unwrap();
    rig.call(|boards, now| boards.send_again(again, now));
    rig.posts();
    assert_eq!(rig.outbox.len(), 1);
    assert!(rig.strays().is_empty() && !has_unsaved(&rig.store).unwrap());
    // It is there once, whatever the store said before.
    rig.comes_back();
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    assert_eq!(rig.sheet().coming().len(), 1);
}

#[test]
fn an_answer_on_its_way_brings_no_card_of_a_lost_board_back() {
    let mut rig = Rig::ready();
    rig.call(|boards, now| boards.find_cards(1, wanted("card"), now));
    let (ask, _) = rig.asked();
    rig.closes("board:b");
    let hit = |board: &str, name| CardHit {
        board: id(board),
        card: summary(name, "todo"),
    };
    let hits = vec![hit("b", "c1"), hit("other", "c9")];
    rig.answers(ask, CardPage { hits, next: None });
    let search = rig.boards.search(1).unwrap();
    let found: Vec<&str> = search.hits.iter().map(|hit| hit.board.as_str()).collect();
    assert_eq!((found, search.is_busy), (vec!["other"], false));
}

#[test]
fn a_board_that_comes_back_opens_again_by_itself() {
    let mut rig = Rig::ready();
    rig.closes("board:b");
    let gone = |board| BoardChange { id: id("b"), board };
    rig.event("boards", 2, "board", gone(None));
    assert_eq!(rig.boards.list().len(), 1);
    rig.quiet();
    rig.event("boards", 3, "board", gone(Some(listed("b"))));
    let follow = Want::Follow {
        stream: "board:b".into(),
        from: None,
    };
    assert_eq!(rig.wants, [follow]);
    rig.hears_board(9, snapshot());
    assert_eq!(rig.column("todo"), ["c1", "c2"]);
}

impl Rig {
    /// How often this stream was asked for from its beginning.
    fn asks_for(&self, wanted: &str) -> usize {
        let follow = Want::Follow {
            stream: wanted.into(),
            from: None,
        };
        self.wants.iter().filter(|want| **want == follow).count()
    }

    fn lists(&mut self, seq: i64, board: Option<BoardSummary>) {
        let change = BoardChange { id: id("b"), board };
        self.event("boards", seq, "board", change);
    }
}

#[test]
fn an_open_card_is_back_with_its_board() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.closes("board:b");
    rig.closes("card:c1");
    rig.lists(2, None);
    rig.waits(60_000);
    rig.quiet();
    rig.lists(3, Some(listed("b")));
    // Not before the server has sent it.
    let is_gone = |rig: &Rig| rig.boards.board(&id("b")).unwrap().fresh().is_gone();
    assert!(is_gone(&rig) && rig.sheet().fresh().is_gone());
    assert_eq!((rig.asks_for("board:b"), rig.asks_for("card:c1")), (1, 0));
    rig.hears_board(9, snapshot());
    assert!(!is_gone(&rig) && rig.sheet().fresh().is_gone());
    assert_eq!(rig.asks_for("card:c1"), 1);
    rig.arrives("card:c1", 9, whole(card()));
    assert_eq!(*rig.sheet().fresh(), Fresh::Now);
    assert_eq!(rig.sheet().card().unwrap().notes, "Bring nails");
    // Whatever someone writes now is kept like before.
    rig.write(Spot::Notes, "Bring tar");
    rig.waits(500);
    assert!(has_unsaved(&rig.store).unwrap());
    rig.comes_back();
    rig.call(|boards, now| boards.open_card(&id("c1"), None, now));
    assert_eq!(rig.sheet().text(&Spot::Notes), "Bring tar");
}

#[test]
fn an_end_that_comes_after_the_return_is_asked_about_again() {
    let mut rig = Rig::ready();
    rig.lists(2, None);
    rig.lists(3, Some(listed("b")));
    rig.quiet();
    rig.closes("board:b");
    rig.waits(4_999);
    assert_eq!(rig.asks_for("board:b"), 0);
    rig.waits(1);
    assert_eq!(rig.asks_for("board:b"), 1);
    // Refused again, it waits for longer.
    rig.closes("board:b");
    rig.waits(9_999);
    assert_eq!(rig.asks_for("board:b"), 1);
    rig.waits(1);
    assert_eq!(rig.asks_for("board:b"), 2);
    rig.hears_board(9, snapshot());
    assert_eq!(rig.column("todo"), ["c1", "c2"]);
    rig.waits(600_000);
    assert_eq!(rig.asks_for("board:b"), 2);

    // The same with the whole list, for whoever may see boards.
    rig.closes("boards");
    rig.quiet();
    rig.waits(5_000);
    assert_eq!(rig.asks_for("boards"), 1);
    assert!(rig.boards.fresh().is_gone());
    rig.arrives("boards", 20, vec![listed("b")]);
    assert_eq!((rig.boards.list().len(), rig.asks_for("board:b")), (1, 1));
    let nobody = person(&[]);
    rig.call(|boards, now| boards.set_rights(Some(&nobody), now));
    rig.closes("boards");
    rig.quiet();
    rig.waits(600_000);
    assert_eq!(rig.asks_for("boards"), 0);
}

#[test]
fn boards_that_went_while_the_device_was_off_leave_it_too() {
    let mut rig = Rig::ready();
    rig.call(|boards, now| boards.close(&id("b"), now));
    rig.restart();
    rig.hear(News::Link(Link::Online));
    rig.arrives("boards", 8, vec![listed("other")]);
    rig.cut();
    rig.open();
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(*open.fresh(), Fresh::Loading);
}

#[test]
fn whoever_leaves_the_workspace_keeps_nothing() {
    let mut rig = Rig::ready();
    rig.closes("workspace");
    rig.call(|boards, now| boards.set_rights(None, now));
    assert!(rig.boards.list().is_empty() && rig.boards.fresh().is_gone());
    assert!(rig.column("todo").is_empty());
    rig.restart();
    assert!(rig.boards.list().is_empty());
    assert_eq!(*rig.boards.fresh(), Fresh::Loading);
}

// New cards and settings.

#[test]
fn new_cards_can_be_typed_one_after_the_other() {
    let mut rig = Rig::ready();
    let spot = BoardSpot::NewCard("todo".into());
    let add = |rig: &mut Rig, title: &str| {
        let spot = BoardSpot::NewCard("todo".into());
        rig.call(|boards, now| boards.write_board(&id("b"), &spot, title.into(), now));
        rig.call(|boards, now| boards.save_board(&id("b"), &spot, now));
    };
    add(&mut rig, "Paint");
    add(&mut rig, "https://github.com/acme/app/issues/12");
    assert_eq!(rig.boards.board(&id("b")).unwrap().text(&spot), "");
    rig.posts();
    assert_eq!(rig.column("todo")[2..], ["Paint", "acme/app #12"]);
    let link = "https://github.com/acme/app/issues/12";
    assert_eq!(rig.outbox[1].args["githubLink"], link);
    // The app ends, and both are still there.
    rig.restart();
    rig.tells();
    rig.open();
    assert_eq!(rig.column("todo").len(), 4);
    rig.takes(Some("That column is full."));
    let open = rig.boards.board(&id("b")).unwrap();
    let rows = open.rows("todo", &Filter::default());
    let Key::New(number) = rows[2].key else {
        panic!("{rows:?}");
    };
    let problem = open.new_card(number).unwrap().problem.as_deref();
    assert_eq!(problem, Some("That column is full."));
    let Key::New(second) = rows[3].key else {
        panic!("{rows:?}");
    };
    let second = open.new_card(second).unwrap();
    assert_eq!((&*second.title, &*second.text), ("acme/app #12", link));
    rig.call(|boards, now| boards.give_up(number, now));
    rig.posts();
    assert_eq!(rig.column("todo"), ["c1", "c2", "acme/app #12"]);
    rig.takes(None);
    assert_eq!(rig.column("todo"), ["c1", "c2"]);
}

#[test]
fn a_setting_waits_for_the_board_that_was_newer() {
    let mut rig = Rig::ready();
    let limit = Setting::Limit {
        id: "doing".into(),
        limit: Some(5),
    };
    rig.call(|boards, now| boards.set(&id("b"), limit, now));
    let (act, _) = rig.sent();
    rig.refuses(act, Code::Conflict, "Someone else changed this board.");
    rig.sends_nothing();
    let mut theirs = board();
    theirs.name = "Long trail".into();
    theirs.revision = 2;
    rig.event("board:b", 2, "board", theirs);
    let (act, sent) = rig.sent();
    let Act::UpdateBoard(sent) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!((sent.revision, sent.name), (2, None));
    rig.done(act, 3);
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(open.board().unwrap().columns[1].wip_limit, Some(5));
    assert!(rig.told().is_empty());
}

#[test]
fn a_column_or_label_that_was_sent_before_a_restart_is_there_once() {
    // If the device is full when it is sent, it has the text, but not that it was sent.
    for (spot, got_there, is_full) in [
        (BoardSpot::NewColumn, true, false),
        (BoardSpot::NewColumn, false, true),
        (BoardSpot::NewColumn, true, true),
        (BoardSpot::NewLabel, true, true),
        (BoardSpot::NewLabel, false, false),
        (BoardSpot::NewLabel, false, true),
    ] {
        let mut rig = Rig::ready();
        let save = |rig: &mut Rig| {
            rig.call(|boards, now| boards.save_board(&id("b"), &spot, now));
            match rig.sent().1 {
                Act::UpdateBoard(sent) => (sent.columns, sent.labels),
                other => panic!("{other:?}"),
            }
        };
        rig.call(|boards, now| boards.write_board(&id("b"), &spot, "Later".into(), now));
        rig.waits(500);
        rig.broken = is_full;
        let sent = save(&mut rig);
        rig.broken = false;
        rig.restart();
        rig.enter();
        rig.open();
        let mut now = snapshot();
        if got_there {
            now.board.revision = 2;
            let (columns, labels) = sent.clone();
            now.board.columns = columns.unwrap_or(now.board.columns);
            now.board.labels = labels.unwrap_or(now.board.labels);
        }
        rig.hears_board(9, now);
        let form = rig.boards.board(&id("b")).unwrap().form(&spot).cloned();
        assert_eq!(form.is_none(), got_there, "{spot:?}: {form:?}");
        if !got_there {
            assert_eq!(save(&mut rig), sent, "the same ID");
        }
    }
}

#[test]
fn a_conflict_about_the_board_itself_is_told_after_a_moment() {
    let mut rig = Rig::ready();
    let color = Setting::ColorLabel {
        id: "wood".into(),
        color: "#1d4ed8".into(),
    };
    rig.call(|boards, now| boards.set(&id("b"), color, now));
    let (act, _) = rig.sent();
    rig.refuses(act, Code::Conflict, "That can’t be now.");
    assert!(rig.told().is_empty());
    let wake = rig.wake.unwrap();
    rig.waits(wake);
    assert_eq!(rig.told(), ["That can’t be now."]);
    assert!(!rig.boards.is_busy());
}

#[test]
fn a_column_with_cards_stays_and_says_why() {
    let mut rig = Rig::ready();
    let remove = Setting::RemoveColumn {
        id: "todo".into(),
        name: board().columns[0].name.clone(),
    };
    rig.call(|boards, now| boards.set(&id("b"), remove, now));
    rig.sends_nothing();
    assert!(rig.told()[0].contains("still has cards"));
}

#[test]
fn a_name_that_two_people_write_has_to_be_decided() {
    let mut rig = Rig::ready();
    let write = |rig: &mut Rig, text: &str| {
        let text = text.to_owned();
        rig.call(|boards, now| boards.write_board(&id("b"), &BoardSpot::Name, text, now));
    };
    write(&mut rig, " Short trail ");
    rig.call(|boards, now| boards.save_board(&id("b"), &BoardSpot::Name, now));
    let (act, _) = rig.sent();
    rig.done(act, 2);
    let open = rig.boards.board(&id("b")).unwrap();
    assert_eq!(open.form(&BoardSpot::Name), None);
    assert_eq!(open.board().unwrap().name, "Short trail");

    write(&mut rig, "Mine");
    let mut theirs = board();
    theirs.name = "Theirs".into();
    theirs.revision = 3;
    rig.event("board:b", 2, "board", theirs);
    let form = |rig: &Rig| {
        let open = rig.boards.board(&id("b")).unwrap();
        open.form(&BoardSpot::Name).map(|form| form.state.clone())
    };
    assert_eq!(form(&rig), Some(FormState::Contested));
    rig.call(|boards, now| boards.discard_board(&id("b"), &BoardSpot::Name, now));
    assert_eq!(form(&rig), None);
}

#[test]
fn a_new_board_opens_once_it_is_made() {
    let mut rig = Rig::ready();
    let make = |rig: &mut Rig| {
        rig.call(|boards, now| boards.create_board(" Huts ", true, vec![id("noor")], now));
    };
    make(&mut rig);
    make(&mut rig);
    let (act, sent) = rig.sent();
    rig.sends_nothing();
    let Act::CreateBoard(sent) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(sent.name, "Huts");
    rig.done(act, "b9");
    assert!(rig.says.contains(&Say::MadeBoard(id("b9"))));
}

// Searches.

fn wanted(text: &str) -> SearchCards {
    SearchCards {
        text: text.into(),
        board: None,
        assignees: vec![],
        unassigned: false,
        labels: vec![],
        priorities: vec![],
        archived: false,
        before: None,
    }
}

#[test]
fn a_search_goes_on_page_by_page_and_an_old_answer_does_not_count() {
    let mut rig = Rig::ready();
    rig.call(|boards, now| boards.find_cards(1, wanted("ro"), now));
    let (old, _) = rig.asked();
    rig.call(|boards, now| boards.find_cards(1, wanted("roof"), now));
    let (ask, _) = rig.asked();
    let hit = |card: &str| CardHit {
        board: id("b"),
        card: summary(card, "todo"),
    };
    let next = Cursor {
        at: 3,
        id: "c1".into(),
    };
    rig.answers(
        old,
        CardPage {
            hits: vec![hit("c2")],
            next: None,
        },
    );
    let search = rig.boards.search(1).unwrap();
    assert!(search.hits.is_empty() && search.is_busy);
    rig.answers(
        ask,
        CardPage {
            hits: vec![hit("c1")],
            next: Some(next.clone()),
        },
    );
    assert!(rig.boards.search(1).unwrap().has_more());
    rig.call(|boards, now| boards.find_more(1, now));
    rig.call(|boards, now| boards.find_more(1, now));
    let (ask, question) = rig.asked();
    rig.sends_nothing();
    let Question::SearchCards(question) = question else {
        panic!("{question:?}");
    };
    assert_eq!(
        (question.text.as_str(), question.before),
        ("roof", Some(next))
    );
    let why = failure(Code::Unavailable, "There is no connection.");
    rig.call(|boards, now| boards.answered(ask, Err(why), now));
    let search = rig.boards.search(1).unwrap();
    assert_eq!(search.hits.len(), 1, "what was found stays");
    assert!(search.problem.is_some() && search.has_more());
}

// Files.

fn picked(size: u64) -> Picked {
    Picked {
        source: "copy-1".into(),
        name: "plan.pdf".into(),
        mime: "application/pdf".into(),
        size,
        modified: None,
        dimensions: None,
        thumbnail_size: None,
    }
}

impl Rig {
    fn attach(&mut self, asks: bool) -> u64 {
        let mut file = None;
        self.call(|boards, now| {
            let (number, out) = boards.attach(&id("c1"), picked(4), asks, now);
            file = number;
            out
        });
        file.unwrap()
    }

    fn reads(&mut self) -> Read {
        let is_read = |want: &Want| matches!(want, Want::Read(_));
        let at = self.wants.iter().position(is_read);
        match self
            .wants
            .remove(at.unwrap_or_else(|| panic!("{:?}", self.wants)))
        {
            Want::Read(read) => read,
            _ => unreachable!(),
        }
    }

    fn put(&mut self) -> u64 {
        let mut puts = self.wants.iter().filter_map(|want| match want {
            Want::Put { put, .. } => Some(*put),
            _ => None,
        });
        puts.next_back().unwrap()
    }

    fn going(&self) -> Going {
        self.boards.uploads(&id("c1"))[0].going.clone()
    }
}

fn started() -> Started {
    Started {
        id: id("u1"),
        part_size: 10,
        parts: 1,
    }
}

#[test]
fn a_card_takes_no_more_files_than_the_server_does() {
    let mut rig = Rig::ready();
    rig.open_card();
    let card = id("c1");
    assert_eq!(rig.boards.file_places(&card), aulora_api::board::MAX_FILES);
    for _ in 0..aulora_api::board::MAX_FILES {
        rig.attach(false);
    }
    assert_eq!(rig.boards.file_places(&card), 0);
    // Several can have been chosen before anybody knew. The copy goes, and somebody hears why.
    let mut last = Some(0);
    rig.call(|boards, now| {
        let (number, out) = boards.attach(&card, picked(4), false, now);
        last = number;
        assert!(
            out.says.contains(&Say::Tell(too_many_files())),
            "{:?}",
            out.says
        );
        out
    });
    assert_eq!(last, None);
    assert_eq!(
        rig.boards.uploads(&card).len(),
        aulora_api::board::MAX_FILES
    );
}

#[test]
fn a_file_goes_up_and_then_onto_the_card() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.attach(false);
    let (act, sent) = rig.sent();
    let Act::Start(sent) = sent else {
        panic!("{sent:?}");
    };
    let place = aulora_api::attachments::Place::Board(id("b"));
    assert_eq!((sent.place, sent.size), (place, 4));
    rig.done(act, started());
    let read = rig.reads();
    assert_eq!((read.source.as_str(), read.bytes.clone()), ("copy-1", 0..4));
    rig.call(|boards, now| boards.read(read, Some(Bytes(vec![0; 4])), now));
    let put = rig.put();
    rig.call(|boards, now| boards.arrived(put, Ok(()), now));
    let (act, sent) = rig.sent();
    assert_eq!(sent.name(), "attachments.finish");
    assert!(rig.boards.is_busy());
    rig.done(act, "u1");
    let (act, sent) = rig.sent();
    let Act::AttachFile(sent) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!((sent.card, sent.file), (id("c1"), id("u1")));
    rig.done(act, Value::Null);
    assert!(rig.boards.uploads(&id("c1")).is_empty());
    assert!(rig.wants.contains(&Want::Free("copy-1".into())));

    // The card has it now, and its name is asked for.
    let mut now = card();
    now.files = vec![id("u1")];
    rig.quiet();
    rig.event("card:c1", 2, "card", now);
    let (ask, question) = rig.asked();
    assert_eq!(question.name(), "attachments.get");
    let about = json!([{
        "id": "u1", "uploader": "mira", "size": 4, "name": "plan.pdf",
        "mime": "application/pdf", "dimensions": null, "blurhash": null,
        "createdAt": 1, "url": "/v2/attachments/content?t=x", "thumbnailUrl": null,
    }]);
    rig.answers(ask, about);
    let file = rig.sheet().file(&id("u1")).unwrap().unwrap();
    assert_eq!(file.name.as_deref(), Some("plan.pdf"));
}

/// Nothing else happens on the card, and nobody closes it.
#[test]
fn what_a_file_is_is_asked_for_until_it_is_known() {
    let mut rig = Rig::ready();
    rig.open_card();
    let mut now = card();
    now.files = vec![id("u1")];
    rig.event("card:c1", 2, "card", now);
    let fails = |rig: &mut Rig| {
        let (ask, question) = rig.asked();
        assert_eq!(question.name(), "attachments.get");
        let why = Err(failure(Code::Unavailable, "Not now."));
        rig.call(|boards, now| boards.answered(ask, why, now));
        assert_eq!(rig.sheet().file(&id("u1")), None);
        assert_eq!(rig.sheet().file_problem(), Some("Not now."));
        rig.sends_nothing();
    };
    fails(&mut rig);
    rig.waits(5_000);
    fails(&mut rig);
    // It takes longer each time, but not for whoever asks for it, or with a new connection.
    rig.waits(5_000);
    rig.sends_nothing();
    rig.call(|boards, now| boards.look_again(&id("c1"), now));
    fails(&mut rig);
    rig.cut();
    rig.waits(60_000);
    rig.sends_nothing();
    rig.hear(News::Link(Link::Online));
    let (ask, _) = rig.asked();
    rig.answers(ask, json!([]));
    assert_eq!(rig.sheet().file(&id("u1")), Some(None));
    assert_eq!(rig.sheet().file_problem(), None);
}

#[test]
fn nothing_of_a_file_leaves_before_someone_has_agreed() {
    let mut rig = Rig::ready();
    rig.open_card();
    let file = rig.attach(true);
    // Neither time nor another connection answers for them.
    rig.waits(60_000);
    rig.cut();
    rig.hear(News::Link(Link::Online));
    rig.call(|boards, now| boards.retry(file, now));
    rig.sends_nothing();
    assert_eq!(rig.going(), Going::Asks);
    rig.call(|boards, now| boards.send_anyway(file, now));
    assert_eq!(rig.sent().1.name(), "attachments.start");

    let mut rig = Rig::ready();
    rig.open_card();
    let file = rig.attach(true);
    rig.call(|boards, now| boards.stop(file, now));
    rig.sends_nothing();
    assert!(rig.boards.uploads(&id("c1")).is_empty());
    assert!(rig.wants.contains(&Want::Free("copy-1".into())));
}

#[test]
fn a_file_waits_for_the_connection_and_goes_on() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.cut();
    let file = rig.attach(false);
    rig.sends_nothing();
    let waiting = Going::Sending {
        done: 0,
        all: 4,
        waits: true,
    };
    assert_eq!(rig.going(), waiting);
    rig.hear(News::Link(Link::Online));
    let (act, _) = rig.sent();
    rig.done(act, started());
    let read = rig.reads();
    // The part breaks off, and is read again.
    rig.call(|boards, now| boards.read(read, Some(Bytes(vec![0; 4])), now));
    let put = rig.put();
    let why = failure(Code::Unavailable, "Later.");
    rig.call(|boards, now| boards.arrived(put, Err(why), now));
    assert!(matches!(rig.going(), Going::Sending { waits: true, .. }));
    rig.waits(1000);
    let read = rig.reads();
    // Someone changed the file on the device meanwhile.
    rig.call(|boards, now| boards.read(read, Some(Bytes(vec![0; 3])), now));
    assert!(matches!(rig.going(), Going::Failed(_)));
    assert!(!rig.boards.is_busy());
    let (_, sent) = rig.sent();
    assert_eq!(sent.name(), "attachments.discard");
    rig.call(|boards, now| boards.stop(file, now));
    assert!(rig.boards.uploads(&id("c1")).is_empty());
}

#[test]
fn a_change_of_the_notes_by_a_click_is_a_change_like_any_other() {
    let mut rig = Rig::ready();
    rig.open_card();
    rig.change(Change::Notes(Writing {
        base: "Bring nails".into(),
        text: "Bring nails, done".into(),
    }));
    let mut theirs = card();
    theirs.notes = "Bring screws".into();
    theirs.summary.revision = 2;
    let (act, _) = rig.sent();
    rig.refuses(act, Code::Conflict, "Too old.");
    let (ask, _) = rig.asked();
    rig.answers(ask, theirs);
    assert_eq!(rig.told().len(), 1, "theirs stays, and that is said");
    assert_eq!(rig.sheet().card().unwrap().notes, "Bring screws");
}

/// Only a finished look that found nothing says that something isn't on this device.
#[test]
fn the_device_says_when_it_has_looked() {
    let (boards, first) = Boards::new();
    assert!(boards.is_reading() && first.wants.len() == 1);

    let mut rig = Rig::new();
    assert!(!rig.boards.is_reading());
    let now = rig.now();
    let out = rig.boards.open(&id("b"), now);
    assert!(rig.boards.board(&id("b")).unwrap().is_reading());
    rig.quiet();
    rig.take(out);
    let open = rig.boards.board(&id("b")).unwrap();
    assert!(!open.is_reading() && *open.fresh() == Fresh::Loading);
    assert!(rig.says.contains(&Say::Board(id("b"))));

    // Nobody knows its board, and there is none to look at.
    rig.call(|boards, now| boards.open_card(&id("c9"), None, now));
    assert!(!rig.boards.card(&id("c9")).unwrap().is_reading());

    // There are boards, and none of them has it.
    let mut rig = Rig::new();
    rig.enter();
    rig.cut();
    let now = rig.now();
    let out = rig.boards.open_card(&id("c9"), None, now);
    assert!(rig.boards.card(&id("c9")).unwrap().is_reading());
    rig.quiet();
    rig.take(out);
    assert!(!rig.boards.card(&id("c9")).unwrap().is_reading());
    assert!(rig.says.contains(&Say::Card(id("c9"))));

    // The board is known, and the device doesn't have the card.
    let mut rig = Rig::ready();
    rig.cut();
    let now = rig.now();
    let out = rig.boards.open_card(&id("c2"), None, now);
    assert!(rig.boards.card(&id("c2")).unwrap().is_reading());
    rig.take(out);
    assert!(!rig.boards.card(&id("c2")).unwrap().is_reading());
}
