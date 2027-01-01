//! The files of one account, with a real store in memory and a server that says what the test
//! wants it to.

use aulora_account::{Bytes, Chance};
use aulora_api::{
    Code, Failure, Id,
    attachments::PART,
    documents::{
        Block, CellContent, Content, Edits, Grid, GridEdit, Paragraph, SheetEdit, SlideEdit, Text,
        TextEdit, TextKind, Word, WordEdit, Workbook,
    },
    files::{FilePlace, Format, Shelf},
};
use aulora_api_client::{Link, News};
use aulora_client_files::{
    session::{State, Stop},
    steps::Go,
    viewer::{Can, Pdf},
};
use aulora_storage::{
    Account, DataKey, DraftSave, KeyError, KeyProvider, MemoryBackend, Options, Store,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering::Relaxed},
};

use crate::{keeper::Work, *};

const START: i64 = 1_800_000_000_000;

pub(crate) fn id(text: &str) -> Id {
    Id::new(text).unwrap()
}

/// Never the same twice.
fn chance() -> Chance {
    static LAST: AtomicU64 = AtomicU64::new(1);
    Chance {
        unit: || 1.,
        bytes: || {
            let mut bytes = [0; 64];
            bytes[..8].copy_from_slice(&LAST.fetch_add(1, Relaxed).to_be_bytes());
            Some(bytes)
        },
    }
}

struct NoKeys;

impl KeyProvider for NoKeys {
    fn wrap(&self, _: &Account, _: &DataKey) -> Result<Vec<u8>, KeyError> {
        Err(KeyError::Unavailable("a test has none".into()))
    }
    fn unwrap(&self, _: &Account, _: &[u8]) -> Result<DataKey, KeyError> {
        Err(KeyError::Missing)
    }
    fn destroy(&self, _: &Account) -> Result<(), KeyError> {
        Ok(())
    }
}

pub(crate) fn store() -> Store {
    let owner = Account::new("https://chat.example.org", "mira").unwrap();
    let store = Store::open(MemoryBackend::default(), NoKeys, owner, Options::default());
    let mut store = store.unwrap();
    store.authorize().unwrap();
    store
}

/// A text file of Mira's.
pub(crate) fn file(name: &str, revision: i64) -> Value {
    json!({
        "id": name, "name": format!("{name}.txt"), "format": "text",
        "place": {"kind": "private"}, "owner": "mira", "people": [],
        "revision": revision, "size": 3, "savedBy": "mira", "savedAt": 100 + revision,
        "createdAt": 1, "canEdit": true, "canManage": true, "conflicts": 0, "lost": false,
        "deletedAt": null,
    })
}

pub(crate) fn opened(file: Value) -> Value {
    json!({"file": file, "way": "edit_original", "reason": null, "url": "/v2/files/content/a",
        "links": []})
}

pub(crate) fn part(revision: i64, parts: usize, text: &str) -> Value {
    let content = Content::Text(Text {
        kind: TextKind::Text,
        text: vec![text.into()],
    });
    json!({"revision": revision, "parts": parts, "content": content})
}

fn typed_word(new: &str) -> Edits {
    Edits::Text(vec![TextEdit {
        start: 0,
        end: 0,
        seen: String::new(),
        new: new.into(),
    }])
}

fn no(code: Code) -> Result<Value, Failure> {
    Err(Failure {
        code,
        message: "No.".into(),
        retry_after_ms: None,
    })
}

struct App {
    drive: Drive,
    keeper: Keeper,
    store: Store,
    ticks: u64,
    /// The time at which it wants to be woken.
    wake: Option<u64>,
    /// Everything that the app was asked to do and that isn't done yet, but for the store's.
    wants: Vec<Want>,
    says: Vec<Say>,
    /// The store takes its time, and these wait for it.
    slow: bool,
    jobs: std::collections::VecDeque<Job>,
    /// The store is at work.
    works: bool,
    /// The disk refuses everything.
    full: bool,
    /// It can't be read, and takes what it gets.
    blind: bool,
}

impl App {
    fn new() -> Self {
        Self::on(store())
    }

    fn on(store: Store) -> Self {
        let mut this = Self::beginning(store);
        this.slow = false;
        this.catch_up();
        this
    }

    /// The store hasn't said anything yet, and doesn't before [`catch_up`](Self::catch_up).
    fn beginning(store: Store) -> Self {
        let can = Can {
            edit: true,
            pdf: Pdf::Server,
        };
        let (drive, first) = Drive::new(id("mira"), can, chance());
        let mut this = Self {
            drive,
            keeper: Keeper::default(),
            store,
            ticks: 0,
            wake: None,
            wants: vec![],
            says: vec![],
            slow: true,
            jobs: std::collections::VecDeque::new(),
            works: false,
            full: false,
            blind: false,
        };
        this.take(first);
        this
    }

    fn online() -> Self {
        let mut this = Self::new();
        this.welcome(1);
        this
    }

    /// The app ends and starts again on the same device, without a connection.
    fn restart(self) -> Self {
        Self::on(self.store)
    }

    fn now(&self) -> Now {
        Now {
            ticks: self.ticks,
            server: START + self.ticks as i64,
        }
    }

    fn take(&mut self, out: Out) {
        self.says.extend(out.says);
        self.wake = out.wake.map(|after| self.ticks + after);
        for want in out.wants {
            match want {
                Want::Store(job) => self.jobs.push_back(job),
                want => self.wants.push(want),
            }
        }
        if !self.slow && !self.works {
            self.catch_up();
        }
    }

    fn store(&mut self, job: Job) {
        let reads = matches!(job.0, Work::Load(_) | Work::Scan);
        let back = if self.full || self.blind && reads {
            job.lost()
        } else {
            self.keeper.run(&mut self.store, job)
        };
        if let Some(back) = back {
            let now = self.now();
            let out = self.drive.back(back, now);
            self.take(out);
        }
    }

    /// The store does all that has waited.
    fn catch_up(&mut self) {
        self.works = true;
        while let Some(job) = self.jobs.pop_front() {
            self.store(job);
        }
        self.works = false;
    }

    /// The first of these is taken away.
    fn next(&mut self, is_it: impl Fn(&Want) -> bool) -> Want {
        let at = self.wants.iter().position(is_it);
        let at = at.unwrap_or_else(|| panic!("not in {:?}", self.wants));
        self.wants.remove(at)
    }

    fn call(&mut self, call: impl FnOnce(&mut Drive, Now) -> Out) {
        let now = self.now();
        let out = call(&mut self.drive, now);
        self.take(out);
    }

    /// The same for one that gives something else too.
    fn with<R>(&mut self, call: impl FnOnce(&mut Drive, Now) -> (R, Out)) -> R {
        let now = self.now();
        let (result, out) = call(&mut self.drive, now);
        self.take(out);
        result
    }

    fn hear(&mut self, news: News) {
        self.call(|drive, now| drive.hear(&news, now));
    }

    fn welcome(&mut self, epoch: i64) {
        let user = id("mira");
        self.hear(News::Welcome { epoch, user });
    }

    fn cut(&mut self) {
        self.hear(News::Link(Link::Offline));
        // Nobody answers what was asked before.
        let asks: Vec<u64> = self.wants.iter().filter_map(ask_of).collect();
        self.wants.retain(|want| ask_of(want).is_none());
        for ask in asks {
            let failure = no(Code::Unavailable).map(|_| String::new());
            self.call(|drive, now| drive.answered(ask, failure, now));
        }
    }

    fn snapshot(&mut self, stream: &str, data: Value) {
        self.hear(News::Snapshot {
            stream: stream.into(),
            head: 1,
            data,
        });
    }

    fn event(&mut self, stream: &str, kind: &str, data: Value) {
        self.hear(News::Event {
            stream: stream.into(),
            seq: 2,
            kind: kind.into(),
            data: Some(data),
        });
    }

    fn close_stream(&mut self, stream: &str) {
        self.hear(News::Closed {
            stream: stream.into(),
            error: no(Code::NotFound).unwrap_err(),
        });
    }

    fn passes(&mut self, ms: u64) {
        let end = self.ticks + ms;
        while let Some(at) = self.wake.filter(|at| *at <= end) {
            self.ticks = at.max(self.ticks + 1);
            self.call(Drive::tick);
        }
        self.ticks = self.ticks.max(end);
    }

    /// Takes the first request of this kind away, by its number.
    fn asked(&mut self, kind: &str) -> u64 {
        let at = self.wants.iter().position(|want| kind_of(want) == kind);
        let at = at.unwrap_or_else(|| panic!("no {kind} in {:?}", self.wants));
        match self.wants.remove(at) {
            Want::Ask { ask, .. } | Want::Send { ask, .. } => ask,
            Want::Change { act, .. } => act,
            other => panic!("{other:?}"),
        }
    }

    fn has(&self, kind: &str) -> usize {
        self.wants
            .iter()
            .filter(|want| kind_of(want) == kind)
            .count()
    }

    fn answer(&mut self, kind: &str, answer: Result<Value, Failure>) {
        let ask = self.asked(kind);
        let answer = answer.map(|value| value.to_string());
        self.call(|drive, now| drive.answered(ask, answer, now));
    }

    fn done(&mut self, kind: &str, result: Result<Value, Failure>) {
        let act = self.asked(kind);
        self.call(|drive, now| drive.done(act, result, now));
    }

    /// Opens a file whose only version holds this text.
    fn open(&mut self, name: &str, revision: i64, text: &str) {
        self.call(|drive, now| drive.open_file(&id(name), now));
        self.answer("Open", Ok(opened(file(name, revision))));
        self.answer("Conflicts", Ok(json!([])));
        self.answer("View", Ok(part(revision, 1, text)));
    }

    fn sheet(&self, name: &str) -> &Sheet {
        self.drive.file(&id(name)).unwrap()
    }

    fn text(&self, name: &str) -> String {
        match self.sheet(name).content() {
            Some((_, Content::Text(text))) => text.text.concat(),
            other => panic!("{other:?}"),
        }
    }

    fn names(&self, shelf: &Shelf) -> Vec<String> {
        let files = self.drive.list(shelf).unwrap().files();
        files.iter().map(|file| file.id.to_string()).collect()
    }

    fn rescued(&self) -> Vec<String> {
        let texts = self.says.iter().filter_map(|say| match say {
            Say::Rescue(all) => Some(all.iter().map(|it| it.text.clone())),
            _ => None,
        });
        texts.flatten().collect()
    }
}

fn ask_of(want: &Want) -> Option<u64> {
    match want {
        Want::Ask { ask, .. }
        | Want::Send { ask, .. }
        | Want::Put { ask, .. }
        | Want::Fetch { ask, .. } => Some(*ask),
        _ => None,
    }
}

fn kind_of(want: &Want) -> String {
    match want {
        Want::Ask { question, .. } => format!("{question:?}"),
        Want::Send { order, .. } => format!("{order:?}"),
        Want::Change { act_on, .. } => format!("{act_on:?}"),
        Want::Follow(stream) => format!("follow {stream}"),
        Want::Leave(stream) => format!("leave {stream}"),
        Want::Put { .. } => "put".into(),
        Want::Fetch { .. } => "fetch".into(),
        Want::Read(_) => "read".into(),
        Want::Write(_) => "write".into(),
        Want::Reserve { .. } => "reserve".into(),
        Want::Look { .. } => "look".into(),
        Want::Free(_) => "free".into(),
        Want::Drop { .. } => "drop".into(),
        Want::Store(_) => "store".into(),
    }
}

fn source(name: &str, size: u64) -> Source {
    Source {
        source: format!("/home/mira/{name}"),
        name: name.into(),
        mime: String::new(),
        size,
        modified: Some(5),
    }
}

#[test]
fn a_list_follows_its_stream_and_two_views_share_it() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    assert_eq!(app.has("follow files:user:mira"), 1);
    assert_eq!(
        *app.drive.list(&Shelf::Mine).unwrap().fresh(),
        Fresh::Loading
    );
    let page = json!({"files": [file("a", 1), file("b", 2)], "next": null});
    app.snapshot("files:user:mira", page);
    // Those that were saved last come first.
    assert_eq!(app.names(&Shelf::Mine), ["b", "a"]);
    assert_eq!(*app.drive.list(&Shelf::Mine).unwrap().fresh(), Fresh::Now);
    // Somebody else changes one, and another is gone.
    app.event("files:user:mira", "file", json!({"file": "a"}));
    app.answer("Open", Ok(opened(file("a", 9))));
    assert_eq!(app.names(&Shelf::Mine), ["a", "b"]);
    app.event("files:user:mira", "file", json!({"file": "b"}));
    app.answer("Open", no(Code::NotFound));
    assert_eq!(app.names(&Shelf::Mine), ["a"]);
    // The second view still has it.
    app.call(|drive, now| drive.close_list(&Shelf::Mine, now));
    assert_eq!(app.names(&Shelf::Mine), ["a"]);
    app.call(|drive, now| drive.close_list(&Shelf::Mine, now));
    assert_eq!(app.has("leave files:user:mira"), 1);
}

#[test]
fn it_knows_which_files_others_can_read() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    let mut shared = file("shared", 1);
    shared["people"] = json!([{"user": "theo", "edit": false}]);
    let mut open = file("open", 1);
    open["place"] = json!({"kind": "channel", "id": "trail"});
    let mut theirs = file("theirs", 1);
    theirs["owner"] = json!("theo");
    let page = json!({"files": [file("own", 1), shared, open, theirs], "next": null});
    app.snapshot("files:user:mira", page);
    assert!(!app.drive.others_read(&id("own")));
    // Also one that nobody knows here.
    for name in ["shared", "open", "theirs", "elsewhere"] {
        assert!(app.drive.others_read(&id(name)), "{name}");
    }
}

#[test]
fn a_list_says_how_old_it_is_after_a_restart_and_goes_with_the_access() {
    let shelf = Shelf::Channel(id("trail"));
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&shelf, now));
    app.snapshot(
        "files:channel:trail",
        json!({"files": [file("a", 1)], "next": null}),
    );
    app.passes(5_000);
    let mut app = app.restart();
    app.call(|drive, now| drive.open_list(&shelf, now));
    assert_eq!(app.names(&shelf), ["a"]);
    let fresh = app.drive.list(&shelf).unwrap().fresh().clone();
    assert!(matches!(fresh, Fresh::Old(at) if at >= START), "{fresh:?}");
    // Only a real end of access takes it away, and then at once and for good.
    app.welcome(2);
    app.close_stream("files:channel:trail");
    assert!(app.names(&shelf).is_empty());
    assert!(app.drive.list(&shelf).unwrap().fresh().is_gone());
    let mut app = app.restart();
    app.call(|drive, now| drive.open_list(&shelf, now));
    assert!(app.names(&shelf).is_empty());
}

#[test]
fn the_list_of_a_channel_goes_with_it_and_so_does_that_of_the_last_one() {
    let shelf = Shelf::Channel(id("trail"));
    let trail = aulora_account::fixtures::channel("trail", "text", 0);
    let trail: aulora_api::access::Channel = serde_json::from_value(trail).unwrap();
    // It was lost while the app was closed, and the app knows that before its own store or after.
    for early in [false, true] {
        let mut app = App::online();
        app.call(|drive, now| drive.open_list(&shelf, now));
        app.snapshot(
            "files:channel:trail",
            json!({"files": [file("a", 1)], "next": null}),
        );
        app.passes(5_000);
        for (there, names) in [(vec![trail.clone()], vec!["a"]), (vec![], vec![])] {
            let mut next = App::beginning(app.store);
            if early {
                next.call(|drive, now| drive.channels(&there, now));
            }
            next.slow = false;
            next.catch_up();
            if !early {
                next.call(|drive, now| drive.channels(&there, now));
            }
            next.passes(5_000);
            app = next.restart();
            app.call(|drive, now| drive.open_list(&shelf, now));
            assert_eq!(app.names(&shelf), names, "{early}");
        }
    }
}

#[test]
fn a_change_says_that_it_is_on_its_way_and_what_came_of_it() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    app.snapshot(
        "files:user:mira",
        json!({"files": [file("a", 1)], "next": null}),
    );
    let name = Change::Rename(" Plan.txt ".into());
    let act = app.with(|drive, now| drive.change(&id("a"), name, now));
    let going: Vec<Change> = app.drive.changing(&id("a")).cloned().collect();
    assert_eq!(going, [Change::Rename("Plan.txt".into())]);
    app.done("Rename", no(Code::Conflict));
    let result = Err("No.".to_owned());
    assert!(app.says.contains(&Say::Acted { act, result }));
    assert_eq!(app.drive.changing(&id("a")).count(), 0);
    // Without a name, or without a connection, nothing is sent.
    app.with(|drive, now| drive.change(&id("a"), Change::Rename("  ".into()), now));
    app.cut();
    app.with(|drive, now| drive.change(&id("a"), Change::Delete, now));
    assert_eq!(app.has("Rename") + app.has("Delete"), 0);
    let refused = |say: &&Say| matches!(say, Say::Acted { result: Err(_), .. });
    assert_eq!(app.says.iter().filter(refused).count(), 3);
}

#[test]
fn a_moment_of_connection_is_enough_to_forget_files_that_nobody_may_read_any_more() {
    let mut app = App::online();
    for name in ["a", "b"] {
        app.open(name, 1, "tiles");
        app.call(|drive, now| drive.close_file(&id(name), now));
    }
    app.passes(5_000);
    let kept = |app: &App| ["a", "b"].map(|name| app.drive.kept(&id(name)));
    assert_eq!(kept(&app), [Some(false); 2]);
    // Only a real answer takes anything away: not a server that is too busy or too old for the
    // question, nor something else in its place.
    let others = [
        no(Code::Unavailable),
        no(Code::Invalid),
        no(Code::NotFound),
        Ok(json!({"files": []})),
        Ok(Value::Null),
    ];
    for other in others {
        app.cut();
        app.welcome(2);
        app.answer("Readable", other);
        assert_eq!(kept(&app), [Some(false); 2]);
    }
    // And none at all before the connection is gone again.
    app.cut();
    app.welcome(2);
    app.cut();
    assert_eq!(kept(&app), [Some(false); 2]);
    // A few seconds after the last look, and with one question for all of them.
    app.cut();
    app.welcome(3);
    assert_eq!((app.has("Readable"), app.has("Open")), (1, 0));
    app.answer("Readable", Ok(json!(["b"])));
    app.cut();
    assert_eq!(kept(&app), [None, Some(false)]);
    let mut app = app.restart();
    for (name, there) in [("a", false), ("b", true)] {
        app.call(|drive, now| drive.open_file(&id(name), now));
        assert_eq!(app.sheet(name).content().is_some(), there, "{name}");
    }
}

#[test]
fn what_nobody_has_saved_is_offered_before_a_file_is_forgotten() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    app.cut();
    edit_a(&mut app, "my words");
    app.passes(5_000);
    let mut app = App {
        slow: true,
        ..App::on(app.store)
    };
    // The server answers before the device has read what was typed.
    let can = Can {
        edit: true,
        pdf: Pdf::Server,
    };
    let (drive, first) = Drive::new(id("mira"), can, chance());
    app.drive = drive;
    app.take(first);
    app.welcome(2);
    while app.has("Readable") == 0 {
        let job = app.jobs.pop_front().expect("the list of kept files");
        app.store(job);
    }
    assert!(app.drive.file(&id("a")).unwrap().unsaved().is_none());
    app.answer("Readable", Ok(json!([])));
    assert_eq!(app.drive.kept(&id("a")), Some(false), "not yet");
    app.catch_up();
    let rescued = app.drive.rescued().iter().map(|it| it.text.as_str());
    assert_eq!(rescued.collect::<Vec<_>>(), ["my words"]);
    assert_eq!(app.drive.kept(&id("a")), None);

    // Whoever has only taken something out has no words to copy, and is told all the same.
    let mut app = App::online();
    app.open("a", 1, "tiles");
    app.cut();
    let less = Edits::Text(vec![TextEdit {
        start: 0,
        end: 5,
        seen: "tiles".into(),
        new: String::new(),
    }]);
    app.with(|drive, now| drive.edit(&id("a"), less, now))
        .unwrap();
    app.welcome(2);
    app.says.clear();
    app.answer("Readable", Ok(json!([])));
    assert!(app.drive.rescued().is_empty());
    let told = |say: &Say| matches!(say, Say::Tell(why) if why.contains("is lost"));
    assert!(app.says.iter().any(told), "{:?}", app.says);
}

#[test]
fn whoever_only_reads_a_file_is_not_offered_to_change_it() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    let mut theirs = file("a", 1);
    (theirs["owner"], theirs["canManage"]) = (json!("theo"), json!(false));
    theirs["people"] = json!([{"user": "mira", "edit": false}]);
    app.snapshot("files:user:mira", json!({"files": [theirs], "next": null}));
    app.with(|drive, now| drive.change(&id("a"), Change::Delete, now));
    assert_eq!(app.has("Delete"), 0);
}

#[test]
fn a_file_comes_in_parts_and_can_be_read_offline_later() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_file(&id("a"), now));
    app.answer("Open", Ok(opened(file("a", 1))));
    app.answer("View", Ok(part(1, 2, "Hel")));
    // What is there can be read already.
    assert_eq!(app.text("a"), "Hel");
    app.answer("View", Ok(part(1, 2, "lo")));
    assert_eq!(app.text("a"), "Hello");
    assert_eq!(app.drive.kept(&id("a")), Some(false));
    app.passes(5_000);
    let mut app = app.restart();
    app.call(|drive, now| drive.open_file(&id("a"), now));
    assert_eq!(app.text("a"), "Hello");
    assert!(matches!(app.sheet("a").fresh(), Fresh::Old(_)));
    // Once there is a connection, a file that is gone is gone here too.
    app.welcome(2);
    app.answer("Open", no(Code::NotFound));
    assert!(app.sheet("a").content().is_none());
    assert!(app.sheet("a").fresh().is_gone());
    assert_eq!(app.drive.kept(&id("a")), None);
    let mut app = app.restart();
    app.call(|drive, now| drive.open_file(&id("a"), now));
    assert!(app.sheet("a").content().is_none());
}

/// The server can be faster than the disk to say which version there is, and slower with what is
/// in it.
#[test]
fn a_file_that_the_device_has_found_first_is_not_read_twice() {
    let mut app = App::online();
    app.open("a", 1, "Hello");
    app.passes(5_000);
    let mut app = app.restart();
    app.welcome(2);
    // It looks by itself whether what it keeps is still there.
    app.answer("Open", Ok(opened(file("a", 1))));
    app.slow = true;
    app.call(|drive, now| drive.open_file(&id("a"), now));
    app.answer("Open", Ok(opened(file("a", 1))));
    // The disk hasn't said anything yet, so the content is asked for.
    assert_eq!(app.has("View"), 1);
    assert!(app.sheet("a").content().is_none());
    app.slow = false;
    app.catch_up();
    assert_eq!(app.text("a"), "Hello");
    app.answer("View", Ok(part(1, 1, "Hello")));
    assert_eq!(app.text("a"), "Hello");
    assert_eq!(app.sheet("a").problem(1), None);
}

/// The store is slow, and gives the file and its text before what was typed there.
#[test]
fn nobody_types_over_a_draft_that_is_still_being_read() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    // Long enough for the device to keep what it has read.
    app.passes(5_000);
    app.cut();
    edit_a(&mut app, "blue ");
    let mut app = App::beginning(app.store);
    app.call(|drive, now| drive.open_file(&id("a"), now));
    let new = |app: &mut App, words: &str| {
        app.with(|drive, now| drive.edit(&id("a"), typed_word(words), now))
    };
    let (mut has_text, mut tries) = (false, 0);
    while let Some(job) = app.jobs.pop_front() {
        app.store(job);
        if !app.sheet("a").is_unread() {
            break;
        }
        has_text |= app.sheet("a").content().is_some();
        // The text can be there already, and is only to be read.
        assert!(app.sheet("a").shown().is_none_or(|shown| !shown.edit));
        assert!(
            new(&mut app, "new ")
                .unwrap_err()
                .contains("still being read")
        );
        tries += 1;
    }
    assert!(has_text && tries > 1, "the text came first");
    app.slow = false;
    app.catch_up();
    // A view takes it over now, although the version is still the same.
    assert_eq!(typed(&app.sheet("a").unsaved().unwrap()), "blue ");
    assert!(app.sheet("a").shown().unwrap().edit);
    new(&mut app, "dark ").unwrap();
    let words = typed(&app.sheet("a").unsaved().unwrap());
    assert!(
        words.contains("blue ") && words.contains("dark "),
        "{words}"
    );
    // The same after the next restart.
    let app = app.restart();
    let kept = typed(&app.sheet("a").unsaved().unwrap());
    assert_eq!(kept, words);
}

/// The store can't say what is there, such as while its disk is gone.
#[test]
fn a_draft_that_cannot_be_read_is_not_taken_for_none() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    app.open_doc("tiles");
    app.cut();
    edit_a(&mut app, "blue ");
    app.type_into_doc("tiles", "red ");
    // Once the disk is back it is asked again after a while, or as soon as there is a connection.
    let mut store = app.store;
    for waits in [true, false] {
        let mut app = App::beginning(store);
        (app.full, app.slow) = (true, false);
        app.catch_up();
        app.call(|drive, now| drive.open_file(&id("a"), now));
        app.call(|drive, now| drive.open_doc(&id("plan"), now));
        assert!(app.sheet("a").is_unknown() && app.doc().is_unknown());
        assert!(!app.drive.is_ready() && app.drive.is_unkept());
        let typed_now = app.with(|drive, now| drive.edit(&id("a"), typed_word("new "), now));
        assert_eq!(typed_now.unwrap_err(), UNREADABLE);
        app.passes(3_000);
        assert!(app.sheet("a").is_unknown() && app.sheet("a").unsaved().is_none());

        app.full = false;
        if waits {
            app.passes(60_000);
        } else {
            app.welcome(2);
        }
        assert!(app.drive.is_ready() && !app.drive.is_unkept());
        assert!(!app.sheet("a").is_unknown() && !app.doc().is_unknown());
        assert_eq!(typed(&app.sheet("a").unsaved().unwrap()), "blue ");
        assert_eq!(typed(&app.doc().unsaved().unwrap()), "red ");
        store = app.store;
    }
}

/// How often somebody was told that words may be lost.
fn fears(app: &App) -> usize {
    let lost = Say::Tell(crate::file::PERHAPS_LOST.into());
    app.says.iter().filter(|say| **say == lost).count()
}

/// What somebody typed into a file and into a Google document, as the store has it.
fn typed_into_both() -> Store {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    edit_a(&mut app, "blue ");
    app.open_doc("tiles");
    app.type_into_doc("tiles", "red ");
    app.passes(5_000);
    app.store
}

/// The disk doesn't answer just when access ends, and does a moment later.
#[test]
fn words_are_still_read_for_a_while_after_access_has_ended() {
    for failed_before in [true, false] {
        let mut app = App::beginning(typed_into_both());
        app.blind = true;
        app.slow = !failed_before;
        app.welcome(2);
        app.call(|drive, now| drive.open_file(&id("a"), now));
        app.call(|drive, now| drive.open_doc(&id("plan"), now));
        if failed_before {
            app.catch_up();
            assert!(app.sheet("a").is_unknown() && app.doc().is_unknown());
        }
        app.answer("Open", no(Code::NotFound));
        app.answer("OpenGoogle", no(Code::NotFound));
        app.slow = false;
        app.catch_up();
        // Nothing of it is on screen, and nothing is erased.
        assert!(app.sheet("a").fresh().is_gone() && app.doc().fresh().is_gone());
        app.passes(2_000);
        assert!(
            app.rescued().is_empty() && fears(&app) == 0,
            "{failed_before}"
        );
        app.blind = false;
        app.passes(10_000);
        let mut words = app.rescued();
        words.sort();
        assert_eq!(words, ["blue ", "red "], "{failed_before}");
        assert_eq!(fears(&app), 0);
        let mut app = app.restart();
        app.welcome(3);
        app.passes(5_000);
        assert!(app.rescued().is_empty() && app.drive.unsaved_mark().is_none());
    }
}

#[test]
fn a_draft_that_stays_unreadable_goes_in_the_end_and_that_is_said() {
    const SLOTS: [&str; 2] = ["file:a", "google:plan"];
    let mut store = typed_into_both();
    for stream in SLOTS {
        let old = store.draft(stream, "drive/edits").unwrap().revision;
        let saved = store.save_draft(stream, "drive/edits", old, "{later");
        assert!(matches!(saved, Ok(DraftSave::Saved(_))));
    }
    let mut app = App::on(store);
    app.welcome(2);
    app.call(|drive, now| drive.open_file(&id("a"), now));
    app.call(|drive, now| drive.open_doc(&id("plan"), now));
    app.answer("Open", no(Code::NotFound));
    app.answer("OpenGoogle", no(Code::NotFound));
    let kept = |app: &App| {
        SLOTS.map(|stream| {
            let draft = app.store.draft(stream, "drive/edits");
            draft.is_ok_and(|draft| !draft.text.is_empty())
        })
    };
    app.passes(14_000);
    assert_eq!((fears(&app), kept(&app)), (0, [true; 2]));
    app.passes(2_000);
    assert_eq!((fears(&app), kept(&app)), (2, [false; 2]));
    assert!(app.rescued().is_empty());
    // That was the last time.
    app.passes(100_000);
    assert_eq!(fears(&app), 2);
}

/// The file is also one of those that the device keeps for reading, which all go then.
#[test]
fn whoever_leaves_the_workspace_gets_words_that_are_read_a_moment_later() {
    let mut app = App::beginning(typed_into_both());
    while !app.drive.is_ready() {
        let job = app.jobs.pop_front().unwrap();
        app.store(job);
    }
    assert!(app.drive.kept(&id("a")).is_some());
    (app.blind, app.slow) = (true, false);
    app.catch_up();
    app.call(Drive::leave);
    app.passes(2_000);
    assert!(app.rescued().is_empty() && fears(&app) == 0);
    app.blind = false;
    app.passes(10_000);
    let mut words = app.rescued();
    words.sort();
    assert_eq!(words, ["blue ", "red "]);
    assert!(app.drive.kept(&id("a")).is_none() && fears(&app) == 0);
}

#[test]
fn nothing_of_a_workspace_stays_on_screen_until_the_disk_answers() {
    let mut app = App::beginning(typed_into_both());
    (app.blind, app.slow) = (true, false);
    app.catch_up();
    app.welcome(2);
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    let page = json!({"files": [file("b", 1)], "next": null});
    app.snapshot("files:user:mira", page);
    app.open("b", 1, "secret");
    assert_eq!(app.names(&Shelf::Mine), ["b"]);
    app.close_stream("workspace");
    assert!(!app.drive.is_ready() && app.names(&Shelf::Mine).is_empty());
    assert!(app.sheet("b").fresh().is_gone() && app.sheet("b").content().is_none());
    app.blind = false;
    app.passes(60_000);
    let mut words = app.rescued();
    words.sort();
    assert_eq!(words, ["blue ", "red "]);
}

/// Long without a connection, the store gives nothing out until the server has spoken.
#[test]
fn words_from_before_a_long_time_offline_are_still_there_after_it() {
    #[derive(Clone)]
    struct Wall(Arc<AtomicU64>);
    impl aulora_storage::Clock for Wall {
        fn unix_ms(&self) -> u64 {
            self.0.load(Relaxed)
        }
        fn monotonic(&self) -> std::time::Duration {
            std::time::Duration::ZERO
        }
    }
    let wall = Wall(Arc::new(AtomicU64::new(START as u64)));
    let owner = Account::new("https://chat.example.org", "mira").unwrap();
    let (cells, options) = (MemoryBackend::default(), Options::default());
    let store = Store::open_with_clock(cells, NoKeys, owner, options, wall.clone());
    let mut store = store.unwrap();
    store.authorize().unwrap();
    let mut app = App::on(store);
    app.welcome(1);
    app.open("a", 1, "tiles");
    app.cut();
    edit_a(&mut app, "blue ");

    wall.0.fetch_add(20 * 24 * 60 * 60 * 1_000, Relaxed);
    let mut app = app.restart();
    app.passes(10_000);
    app.welcome(2);
    app.open("a", 1, "tiles");
    let new = |app: &mut App| app.with(|drive, now| drive.edit(&id("a"), typed_word("dark "), now));
    assert_eq!(new(&mut app).unwrap_err(), UNREADABLE);
    app.passes(5_000);
    assert!(app.sheet("a").is_unknown() && app.has("Edit") == 0);
    app.store.authorize().unwrap();
    app.passes(70_000);
    assert_eq!(typed(&app.sheet("a").unsaved().unwrap()), "blue ");
    new(&mut app).unwrap();
    let app = app.restart();
    let words = typed(&app.sheet("a").unsaved().unwrap());
    assert!(
        words.contains("blue ") && words.contains("dark "),
        "{words}"
    );
}

/// Which files have words is written in a list, and this version doesn't understand it.
#[test]
fn a_list_that_nobody_understands_is_not_taken_for_an_empty_one() {
    let mut store = typed_into_both();
    let old = store.draft("user:mira", "drive/waiting").unwrap();
    assert!(old.text.contains("plan"));
    let saved = store.save_draft("user:mira", "drive/waiting", old.revision, "{later");
    assert!(matches!(saved, Ok(DraftSave::Saved(_))));
    let app = App::on(store);
    let told = |say: &Say| matches!(say, Say::Tell(words) if words.contains("was on its way"));
    assert!(app.says.iter().any(told));
}

#[test]
fn only_somebody_who_chooses_it_starts_without_the_earlier_draft() {
    const SLOT: (&str, &str) = ("file:a", "drive/edits");
    let mut app = App::online();
    app.open("a", 1, "tiles");
    app.passes(5_000);
    // Something that this version doesn't understand isn't nothing either.
    let old = app.store.draft(SLOT.0, SLOT.1).unwrap().revision;
    let saved = app.store.save_draft(SLOT.0, SLOT.1, old, "{later");
    assert!(matches!(saved, Ok(DraftSave::Saved(_))));
    let mut app = app.restart();
    app.call(|drive, now| drive.open_file(&id("a"), now));
    assert_eq!(app.text("a"), "tiles", "it can be read all the same");
    let new = |app: &mut App| app.with(|drive, now| drive.edit(&id("a"), typed_word("new "), now));
    assert_eq!(new(&mut app).unwrap_err(), UNREADABLE);
    assert!(!app.sheet("a").shown().unwrap().edit);
    app.passes(60_000);
    app.call(|drive, now| drive.close_file(&id("a"), now));
    app.call(|drive, now| drive.open_file(&id("a"), now));
    assert!(app.sheet("a").is_unknown());
    let kept = |app: &App| app.store.draft(SLOT.0, SLOT.1).unwrap().text;
    assert_eq!(kept(&app), "{later", "nothing has replaced it");

    app.says.clear();
    app.call(|drive, now| drive.start_without_draft(&id("a"), now));
    assert!(app.says.contains(&Say::File(id("a"))));
    assert!(!app.sheet("a").is_unknown() && app.sheet("a").shown().unwrap().edit);
    assert_eq!(kept(&app), "");
    new(&mut app).unwrap();
    assert!(kept(&app).contains("new "));
    assert!(!app.drive.is_unkept());
}

#[test]
fn nobody_types_over_the_draft_of_a_google_document_either() {
    let mut app = App::online();
    app.open_doc("tiles");
    app.type_into_doc("tiles", "blue ");
    let mut app = App::beginning(app.store);
    app.welcome(2);
    // Google is faster than this disk.
    app.open_doc("tiles");
    assert!(!app.doc().can_edit());
    let edits = Edits::Word(vec![WordEdit::Type {
        paragraph: 0,
        seen: "tiles".into(),
        start: 0,
        end: 0,
        new: "new ".into(),
    }]);
    let tried = app.with(|drive, now| drive.edit_doc(&id("plan"), "r1", Some("t1"), edits, now));
    assert!(tried.unwrap_err().contains("still being read"));
    app.says.clear();
    app.slow = false;
    app.catch_up();
    assert!(app.says.contains(&Say::Doc(id("plan"))));
    assert!(app.doc().can_edit());
    assert_eq!(typed(&app.doc().unsaved().unwrap()), "blue ");
}

#[test]
fn what_is_typed_is_saved_after_a_pause_and_once_only() {
    let mut app = App::online();
    app.open("a", 1, "x");
    app.with(|drive, now| drive.edit(&id("a"), typed_word("One "), now))
        .unwrap();
    assert_eq!(app.sheet("a").saving(), State::Unsaved);
    assert_eq!(app.has("Edit"), 0);
    app.passes(1_000);
    assert_eq!(app.sheet("a").saving(), State::Saving);
    // The app ends before the answer. It sends the same change again, under the same ID.
    let sent = |app: &App| {
        let edits = app.wants.iter().filter_map(|want| match want {
            Want::Send { order, .. } => match &**order {
                Order::Edit(edit) => Some(edit.once.save.clone()),
                _ => None,
            },
            _ => None,
        });
        edits.collect::<Vec<_>>()
    };
    let first = sent(&app);
    let mut app = app.restart();
    app.welcome(2);
    app.passes(1_000);
    assert_eq!((sent(&app), first.len()), (first, 1));
    let saved = json!({"revision": 2, "head": 2, "conflict": null, "fork": null});
    let saved = json!({"is": "saved", "saved": saved, "merged": false, "staleCharts": false});
    app.answer("Edit", Ok(saved));
    // Nobody looks at it, and nothing is left to do.
    assert!(app.drive.file(&id("a")).is_none());
    let mut app = app.restart();
    app.welcome(3);
    app.passes(5_000);
    assert_eq!(app.has("Edit"), 0);
}

#[test]
fn others_who_were_faster_are_shown_before_anything_is_saved() {
    let mut app = App::online();
    app.open("a", 1, "x");
    app.with(|drive, now| drive.edit(&id("a"), typed_word("mine"), now))
        .unwrap();
    app.passes(1_000);
    let moved = json!({"is": "moved", "head": 2, "why": "Theo has changed the same line."});
    app.answer("Edit", Ok(moved));
    assert!(matches!(app.sheet("a").stop(), Some(Stop::Moved { .. })));
    app.answer("Open", Ok(opened(file("a", 2))));
    app.answer("View", Ok(part(2, 1, "theirs")));
    // Both are there: how it is now, and what was typed.
    assert_eq!(app.text("a"), "theirs");
    assert_eq!(app.sheet("a").unsaved(), Some(typed_word("mine")));
    app.passes(60_000);
    assert_eq!(
        app.has("Edit"),
        0,
        "nothing leaves before somebody has looked"
    );
    app.call(|drive, now| drive.go_on(&id("a"), Some(typed_word("mine")), now));
    app.passes(1_000);
    assert_eq!(app.has("Edit"), 1);
}

/// The edit that waits for its answer.
fn sent(app: &App) -> aulora_api::files::Edit {
    let mut edits = app.wants.iter().filter_map(|want| match want {
        Want::Send { order, .. } => match &**order {
            Order::Edit(edit) => Some(edit.clone()),
            _ => None,
        },
        _ => None,
    });
    let edit = edits.next().expect("something is saved");
    assert!(edits.next().is_none(), "one at a time");
    edit
}

/// What this person has made of a text.
fn made(text: &str, edits: &Edits) -> String {
    aulora_client_edit::look::with_steps(text, edits).expect("each step fits")
}

/// This person has made `blue` of `red`, and somebody else `green` before them.
fn too_late() -> App {
    let mut app = App::online();
    app.open("a", 1, "red");
    let edits = Edits::Text(vec![TextEdit {
        start: 0,
        end: 3,
        seen: "red".into(),
        new: "blue".into(),
    }]);
    app.with(|drive, now| drive.edit(&id("a"), edits, now))
        .unwrap();
    app.passes(1_000);
    assert_eq!(made("red", &sent(&app).edits), "blue");
    let moved = json!({"is": "moved", "head": 2, "why": "Theo has changed the same line."});
    app.answer("Edit", Ok(moved));
    // Their version isn't here yet, so nobody can put anything over it.
    assert!(app.sheet("a").put_over().is_none() && !app.sheet("a").is_apart());
    assert_eq!(app.sheet("a").own_text(), Some("blue"));
    app.answer("Open", Ok(opened(file("a", 2))));
    app.answer("View", Ok(part(2, 1, "green")));
    app
}

fn saved(revision: i64, head: i64, conflict: Option<i64>) -> Value {
    let saved = json!({"revision": revision, "head": head, "conflict": conflict, "fork": null});
    json!({"is": "saved", "saved": saved, "merged": false, "staleCharts": false})
}

#[test]
fn a_whole_text_is_put_over_the_other_one_at_once_and_after_a_restart() {
    for restarts in [false, true] {
        let mut app = too_late();
        if restarts {
            app = app.restart();
            app.welcome(2);
            app.call(|drive, now| drive.open_file(&id("a"), now));
            app.answer("Open", Ok(opened(file("a", 2))));
            if app.has("View") > 0 {
                app.answer("View", Ok(part(2, 1, "green")));
            }
        }
        // Theirs is on screen, and what was typed stands beside it until somebody decides.
        assert_eq!(app.text("a"), "green");
        let sheet = app.sheet("a");
        assert!(sheet.is_apart(), "{restarts}");
        assert_eq!(offered(&app), over(2, How::Replace));
        assert!(sheet.own_text().is_none() && !sheet.shown().unwrap().edit);
        // Its places aren't those of the other text, so nothing more is typed meanwhile.
        let more = app.with(|drive, now| drive.edit(&id("a"), typed_word("new "), now));
        assert!(more.unwrap_err().contains("Decide first"));

        assert!(puts(&mut app));
        assert_eq!(app.sheet("a").own_text(), Some("blue"));
        assert!(app.sheet("a").shown().unwrap().edit);
        app.passes(1_000);
        let edit = sent(&app);
        assert_eq!((edit.base, edit.beside), (2, false));
        assert_eq!(made("green", &edit.edits), "blue");
        app.answer("Edit", Ok(saved(3, 3, None)));
        assert!(app.sheet("a").stop().is_none() && app.sheet("a").unsaved().is_none());
        // It goes on from there.
        edit_a(&mut app, "dark ");
        assert_eq!(app.sheet("a").own_text(), Some("dark blue"));
    }
}

#[test]
fn what_cannot_be_put_over_it_is_not_given_up() {
    let mut app = App::online();
    app.open("a", 1, "red");
    edit_a(&mut app, "dark ");
    app.passes(1_000);
    app.answer("Edit", no(Code::Invalid));
    assert!(matches!(app.sheet("a").stop(), Some(Stop::Refused(_))));
    // Nobody else has changed it, so the same is tried once more.
    assert_eq!(offered(&app), over(1, How::Again));
    assert!(puts(&mut app));
    app.passes(1_000);
    assert_eq!(made("red", &sent(&app).edits), "dark red");
    let moved = json!({"is": "moved", "head": 2, "why": "Theo has changed the same line."});
    app.answer("Edit", Ok(moved));
    // Until the other version is here.
    let same = PutOver {
        revision: 1,
        how: How::Again,
    };
    assert_eq!(offered(&app), None);
    assert!(!app.with(|drive, now| drive.put_over(&id("a"), same, now)));
    assert_eq!(app.sheet("a").own_text(), Some("dark red"));
    assert_eq!(app.sheet("a").unsaved(), Some(typed_word("dark ")));
}

/// Somebody else's words are in it already, and stay there.
#[test]
fn a_text_that_others_have_changed_elsewhere_gets_the_rest_of_mine() {
    // Two places of mine, with one of theirs between them.
    let mut app = the_rest_waits("ONE\ntwo\nTHREE\nfour");
    assert_eq!(offered(&app), over(3, How::Add));
    assert!(puts(&mut app));
    let all = "ONE\nXtwo\nTHREE\nfourY";
    assert_eq!(app.sheet("a").own_text(), Some(all));
    app.passes(1_000);
    let edit = sent(&app);
    assert_eq!(edit.base, 3);
    assert_eq!(made("ONE\ntwo\nTHREE\nfour", &edit.edits), all);
}

#[test]
fn nobody_guesses_what_stands_in_a_line_that_both_have_changed() {
    let mut app = the_rest_waits("ONE\n2\nthree\nfour");
    let sheet = app.sheet("a");
    let waits = sheet.unsaved();
    assert_eq!(offered(&app), over(3, How::Replace));
    app.passes(60_000);
    assert_eq!((app.has("Edit"), app.sheet("a").unsaved()), (0, waits));
    // Whoever wants their own text all the same says so.
    assert!(puts(&mut app));
    app.passes(1_000);
    let mine = made("ONE\n2\nthree\nfour", &sent(&app).edits);
    assert_eq!(mine, "ONE\nXtwo\nthree\nfourY");
}

fn offered(app: &App) -> Option<PutOver> {
    app.sheet("a").put_over()
}

fn over(revision: i64, how: How) -> Option<PutOver> {
    Some(PutOver { revision, how })
}

/// Takes what is offered now.
fn puts(app: &mut App) -> bool {
    let now = offered(app).expect("something is offered");
    app.with(|drive, at| drive.put_over(&id("a"), now, at))
}

/// Somebody has pressed the button, and another version is there before they let it go.
#[test]
fn what_was_offered_for_an_older_version_does_not_count_any_more() {
    let mut app = the_rest_waits("ONE\ntwo\nTHREE\nfour");
    let shown = offered(&app).unwrap();
    let newer = |app: &mut App, revision: i64, text: &str| {
        app.event("file:a", "head", json!({"revision": revision}));
        app.passes(1_000);
        app.answer("Open", Ok(opened(file("a", revision))));
        app.answer("View", Ok(part(revision, 1, text)));
    };
    // The same change is possible there too, but nobody has seen that version yet.
    newer(&mut app, 4, "ONE\ntwo\nTHREE\nfour\nfive");
    assert_eq!(offered(&app), over(4, How::Add));
    let put = |app: &mut App, what| app.with(|drive, now| drive.put_over(&id("a"), what, now));
    assert!(!put(&mut app, shown));
    // Here it would take the place of what somebody else wrote.
    newer(&mut app, 5, "ONE\n2\nTHREE\nfour\nfive");
    assert_eq!(offered(&app), over(5, How::Replace));
    for how in [How::Add, How::Again] {
        assert!(!put(&mut app, PutOver { revision: 5, how }));
    }
    app.passes(60_000);
    assert!(app.has("Edit") == 0 && app.sheet("a").unsaved().is_some());
    assert!(puts(&mut app));
}

/// Two kinds of ends in one file. The next letter counts bytes in what the server has by then.
#[test]
fn a_text_with_two_kinds_of_ends_of_lines_is_the_same_here_and_there() {
    let now = "ONE\ntwo\nTHREE\r\nfour";
    let mut app = the_rest_waits(now);
    assert!(puts(&mut app));
    app.passes(1_000);
    let steps = sent(&app).edits;
    // Two steps, and none of them touches the line between them.
    assert!(matches!(&steps, Edits::Text(all) if all.len() == 2));
    let there = made(now, &steps);
    assert_eq!(there, "ONE\nXtwo\nTHREE\r\nfourY");
    assert_eq!(app.sheet("a").own_text(), Some(&*there));
}

/// The first change of this person is saved together with somebody else's, and that is the text
/// `now`. Two more changes were typed meanwhile.
fn the_rest_waits(now: &str) -> App {
    let step = |start: usize, seen: &str, new: &str| {
        Edits::Text(vec![TextEdit {
            start,
            end: start + seen.len(),
            seen: seen.into(),
            new: new.into(),
        }])
    };
    let mut app = App::online();
    app.open("a", 1, "one\ntwo\nthree\nfour");
    let first = step(0, "one", "ONE");
    app.with(|drive, now| drive.edit(&id("a"), first, now))
        .unwrap();
    app.passes(1_000);
    for next in [step(4, "", "X"), step(19, "", "Y")] {
        app.with(|drive, now| drive.edit(&id("a"), next, now))
            .unwrap();
    }
    assert_eq!(app.sheet("a").own_text(), Some("ONE\nXtwo\nthree\nfourY"));
    let mut merged = saved(3, 3, None);
    merged["merged"] = json!(true);
    app.answer("Edit", Ok(merged));
    app.answer("Open", Ok(opened(file("a", 3))));
    app.answer("View", Ok(part(3, 1, now)));
    assert!(app.sheet("a").is_apart());
    app
}

/// Whoever typed it had it on screen, so nobody has read it.
#[test]
fn a_text_that_was_just_saved_can_be_read_for_a_view_that_lost_it() {
    let mut app = App::online();
    app.open("a", 1, "red");
    edit_a(&mut app, "dark ");
    app.passes(1_000);
    app.answer("Edit", Ok(saved(2, 2, None)));
    assert!(app.sheet("a").content().is_none());
    for _ in 0..2 {
        app.call(|drive, now| drive.read_current(&id("a"), now));
    }
    assert_eq!(app.has("View"), 1);
    app.answer("View", Ok(part(2, 1, "dark red")));
    assert_eq!(app.text("a"), "dark red");
    app.call(|drive, now| drive.read_current(&id("a"), now));
    assert_eq!(app.has("View"), 0);
}

#[test]
fn what_is_typed_during_a_save_beside_goes_into_that_version_too() {
    let mut app = too_late();
    assert!(app.with(|drive, now| drive.save_beside(&id("a"), now)));
    // Their own text is on screen again, so that they can go on with it.
    assert_eq!(app.sheet("a").own_text(), Some("blue"));
    app.passes(1_000);
    let first = sent(&app);
    assert_eq!((first.base, first.beside), (1, true));
    edit_a(&mut app, "sky ");
    app.answer("Edit", Ok(saved(3, 2, Some(7))));
    // Nobody is asked before all of it is there.
    assert!(app.sheet("a").stop().is_none());
    assert_eq!(app.sheet("a").unsaved(), Some(typed_word("sky ")));
    app.passes(1_000);
    let rest = sent(&app);
    assert_eq!((rest.base, rest.beside), (3, true));
    assert_eq!(rest.edits, typed_word("sky "));
    app.answer("Edit", Ok(saved(4, 2, Some(7))));
    assert_eq!(app.sheet("a").stop(), Some(&Stop::Conflict(7)));
    assert!(app.sheet("a").unsaved().is_none());
    // Also what comes a moment later.
    edit_a(&mut app, "light ");
    app.passes(1_000);
    let last = sent(&app);
    assert_eq!((last.base, last.beside), (4, true));
    app.answer("Edit", Ok(saved(5, 2, Some(7))));
    assert_eq!(app.sheet("a").own_text(), Some("light sky blue"));
    // Only now there is nothing left to lose.
    app.call(|drive, now| drive.go_on(&id("a"), None, now));
    assert_eq!(app.text("a"), "green");
    assert!(app.sheet("a").own_text().is_none() && app.sheet("a").stop().is_none());
}

/// The server says it as the answer to the question of a view, before the device has said what was
/// typed there.
#[test]
fn words_that_are_read_late_are_offered_after_the_file_is_gone() {
    for (is_deleted, closes) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut app = App::online();
        app.open("a", 1, "tiles");
        app.cut();
        edit_a(&mut app, "blue ");
        let mut app = App::beginning(app.store);
        app.welcome(2);
        app.call(|drive, now| drive.open_file(&id("a"), now));
        if closes {
            app.call(|drive, now| drive.close_file(&id("a"), now));
        }
        let mut deleted = file("a", 1);
        deleted["deletedAt"] = json!(5);
        let answer = if is_deleted {
            Ok(opened(deleted))
        } else {
            no(Code::NotFound)
        };
        app.answer("Open", answer);
        // It disappears at once, and nothing is erased yet.
        assert!(app.sheet("a").fresh().is_gone() && app.rescued().is_empty());
        app.slow = false;
        app.catch_up();
        assert_eq!(app.rescued(), ["blue "], "{is_deleted} {closes}");
        assert_eq!(app.drive.file(&id("a")).is_none(), closes);
        // The device has nothing of it any more.
        let mut app = app.restart();
        app.welcome(3);
        app.passes(5_000);
        assert!(app.rescued().is_empty() && app.has("Edit") == 0);
        app.cut();
        app.call(|drive, now| drive.open_file(&id("a"), now));
        assert!(app.sheet("a").content().is_none());
    }
}

#[test]
fn an_edit_counts_from_the_version_that_was_on_screen() {
    let mut app = App::online();
    app.open("a", 1, "x");
    let base = |app: &mut App| {
        let edits = app.wants.iter().find_map(|want| match want {
            Want::Send { order, .. } => match &**order {
                Order::Edit(edit) => Some(edit.base),
                _ => None,
            },
            _ => None,
        });
        edits.expect("something is saved")
    };
    let edit = |app: &mut App, seen| {
        let word = typed_word("mine ");
        app.with(|drive, now| drive.edit_seen(&id("a"), seen, word, now))
            .unwrap();
        app.passes(1_000);
    };
    edit(&mut app, 1);
    assert_eq!(base(&mut app), 1);
    let saved = json!({"revision": 2, "head": 2, "conflict": null, "fork": null});
    let saved = json!({"is": "saved", "saved": saved, "merged": false, "staleCharts": false});
    app.answer("Edit", Ok(saved));
    // The screen still has the first version, with this person's own words in it. That is the
    // second one.
    edit(&mut app, 1);
    assert_eq!(base(&mut app), 2);
    let saved = json!({"revision": 3, "head": 3, "conflict": null, "fork": null});
    let saved = json!({"is": "saved", "saved": saved, "merged": false, "staleCharts": false});
    app.answer("Edit", Ok(saved));
    // Theo saves the fourth one. Whoever still has the third on screen didn't see it, so the
    // server has to know that.
    app.event("file:a", "head", json!({"revision": 4}));
    app.passes(1_000);
    app.answer("Open", Ok(opened(file("a", 4))));
    app.answer("Conflicts", Ok(json!([])));
    app.answer("View", Ok(part(4, 1, "theirs")));
    assert_eq!(app.sheet("a").file().unwrap().revision, 4);
    edit(&mut app, 3);
    assert_eq!(base(&mut app), 3);
}

#[test]
fn a_new_row_goes_alone_and_nobody_types_into_the_wrong_one() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_file(&id("a"), now));
    let mut table = file("a", 1);
    table["name"] = json!("a.csv");
    app.answer("Open", Ok(opened(table)));
    app.answer("Conflicts", Ok(json!([])));
    let rows = Content::Grid(Grid {
        rows: vec![vec!["one".into()], vec!["two".into()]],
    });
    app.answer(
        "View",
        Ok(json!({"revision": 1, "parts": 1, "content": rows})),
    );
    let edit = |app: &mut App, edit| {
        let edits = Edits::Grid(vec![edit]);
        app.with(|drive, now| drive.edit_seen(&id("a"), 1, edits, now))
    };
    let first = GridEdit::InsertRow {
        row: 0,
        values: vec![String::new()],
    };
    let second = || GridEdit::Set {
        row: 1,
        column: 0,
        seen: "two".into(),
        value: "three".into(),
    };
    edit(&mut app, first).unwrap();
    // The second row is the third one by now, and this screen doesn't show it yet.
    assert!(edit(&mut app, second()).is_err());
    app.passes(1_000);
    let saved = json!({"revision": 2, "head": 2, "conflict": null, "fork": null});
    let saved = json!({"is": "saved", "saved": saved, "merged": false, "staleCharts": false});
    app.answer("Edit", Ok(saved));
    // Another window still has the first version. Its places are named as those of that one,
    // so that the server can find them.
    edit(&mut app, second()).unwrap();
    app.passes(1_000);
    let base = app.wants.iter().find_map(|want| match want {
        Want::Send { order, .. } => match &**order {
            Order::Edit(edit) => Some(edit.base),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(base, Some(1));
}

#[test]
fn words_that_nobody_received_are_offered_when_access_ends() {
    let mut app = App::online();
    app.open("a", 1, "secret");
    app.with(|drive, now| drive.edit(&id("a"), typed_word("my words"), now))
        .unwrap();
    app.close_stream("file:a");
    assert_eq!(app.rescued(), ["my words"]);
    assert!(app.sheet("a").content().is_none());
    app.passes(5_000);
    assert_eq!(app.has("Edit"), 0);
    let mut app = app.restart();
    app.welcome(2);
    app.passes(5_000);
    assert_eq!(app.has("Edit"), 0);
}

#[test]
fn whoever_leaves_the_workspace_keeps_nothing_of_it() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    app.snapshot(
        "files:user:mira",
        json!({"files": [file("a", 1)], "next": null}),
    );
    app.open("a", 1, "secret");
    let place = FilePlace::Private;
    let files = vec![(source("b.txt", 3), String::new())];
    app.with(|drive, now| drive.upload(None, files, &place, &[], now));
    app.passes(5_000);
    app.close_stream("workspace");
    assert!(app.names(&Shelf::Mine).is_empty());
    assert!(app.sheet("a").content().is_none());
    assert!(app.drive.uploads().is_empty());
    let mut app = app.restart();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    app.call(|drive, now| drive.open_file(&id("a"), now));
    assert!(app.names(&Shelf::Mine).is_empty() && app.sheet("a").content().is_none());
    assert_eq!(app.drive.kept(&id("a")), None);
}

#[test]
fn whoever_was_removed_while_the_app_was_closed_gets_their_words_and_nothing_else() {
    for early in [true, false] {
        let mut app = App::online();
        app.open("a", 1, "secret");
        edit_a(&mut app, "my words");
        app.open_doc("tiles");
        app.type_into_doc("tiles", "blue ");
        let mut app = App::beginning(app.store);
        // The device can say at any moment what was unfinished, and what that was comes later.
        while !early && !app.drive.is_ready() {
            let job = app.jobs.pop_front().unwrap();
            app.store(job);
        }
        assert!(!app.jobs.is_empty() && app.rescued().is_empty());
        app.call(Drive::leave);
        app.slow = false;
        app.catch_up();
        let mut words = app.rescued();
        words.sort();
        assert_eq!(words, ["blue ", "my words"], "{early}");
        app.passes(5_000);

        let mut app = app.restart();
        app.welcome(2);
        app.passes(5_000);
        assert!(app.rescued().is_empty());
        assert_eq!((app.has("Edit"), app.has("EditGoogle")), (0, 0));
        assert_eq!(app.drive.unsaved_mark(), None);
        app.call(|drive, now| drive.open_file(&id("a"), now));
        assert!(app.sheet("a").content().is_none());
    }
}

/// Answers a request for bytes of a chosen file, and the server's for the part.
fn send_part(app: &mut App) -> u32 {
    let at = app
        .wants
        .iter()
        .position(|want| matches!(want, Want::Read(_)));
    let Want::Read(read) = app.wants.remove(at.unwrap()) else {
        unreachable!()
    };
    let bytes = Bytes(vec![7; (read.bytes.end - read.bytes.start) as usize]);
    app.call(|drive, now| drive.read(&read, Some(bytes), now));
    let at = app
        .wants
        .iter()
        .position(|want| matches!(want, Want::Put { .. }));
    let Want::Put { ask, path, .. } = app.wants.remove(at.unwrap()) else {
        unreachable!()
    };
    assert!(
        path.ends_with(&format!("/original/{}", read.index)),
        "{path}"
    );
    app.call(|drive, now| drive.answered(ask, Ok(String::new()), now));
    read.index
}

/// The disk gives these bytes for every part that is read once more. Says how many those were.
fn read_again(app: &mut App, byte: u8) -> usize {
    let mut parts = 0;
    while app.has("read") > 0 {
        let Want::Read(read) = app.next(|want| matches!(want, Want::Read(_))) else {
            unreachable!()
        };
        let bytes = Bytes(vec![byte; (read.bytes.end - read.bytes.start) as usize]);
        app.call(|drive, now| drive.read(&read, Some(bytes), now));
        parts += 1;
    }
    parts
}

#[test]
fn a_large_upload_goes_on_after_a_restart_and_becomes_one_file() {
    let mut app = App::online();
    let files = vec![(source("walk.txt", 2 * PART + 5), String::new())];
    let place = FilePlace::Channel(id("trail"));
    app.with(|drive, now| drive.upload(None, files, &place, &[], now));
    app.done(
        "Start",
        Ok(json!({"id": "u1", "partSize": PART, "parts": 3})),
    );
    let first = send_part(&mut app);
    assert_eq!(app.drive.uploads()[0].sent, PART);
    app.passes(2_000);
    let mut app = app.restart();
    assert_eq!(app.drive.uploads()[0].stage, Stage::Waiting);
    app.welcome(2);
    // The server says what it has, and only the others are sent.
    let there = json!({"finished": false, "original": [first], "thumbnail": []});
    app.answer("GetProgress", Ok(there));
    let mut rest = [send_part(&mut app), send_part(&mut app)];
    rest.sort_unstable();
    assert_eq!(rest, [1, 2]);
    app.done("Finish", Ok(Value::Null));
    // Before it becomes a file, it is read once more.
    assert_eq!(app.has("Create"), 0);
    assert_eq!(read_again(&mut app, 7), 3);
    assert_eq!(app.drive.uploads()[0].stage, Stage::Saving);
    // Even a restart now doesn't make two files of it.
    let save = |app: &App| {
        let found = app.wants.iter().find_map(|want| match want {
            Want::Send { order, .. } => match &**order {
                Order::Create(it) => Some((it.once.save.clone(), it.file.clone())),
                _ => None,
            },
            _ => None,
        });
        found.unwrap()
    };
    let before = save(&app);
    let mut app = app.restart();
    app.welcome(3);
    assert_eq!(save(&app), before);
    let saved = json!({"revision": 1, "head": 1, "conflict": null, "fork": null});
    app.answer("Create", Ok(saved));
    assert_eq!(app.drive.uploads()[0].stage, Stage::Done(before.1));
    assert_eq!(app.has("free"), 1);
}

#[test]
fn a_file_that_changed_on_the_device_is_not_sent_half() {
    let mut app = App::online();
    let files = vec![(source("walk.txt", 10), String::new())];
    app.with(|drive, now| drive.upload(None, files, &FilePlace::Private, &[], now));
    app.done(
        "Start",
        Ok(json!({"id": "u1", "partSize": PART, "parts": 1})),
    );
    let at = app
        .wants
        .iter()
        .position(|want| matches!(want, Want::Read(_)));
    let Want::Read(read) = app.wants.remove(at.unwrap()) else {
        unreachable!()
    };
    app.call(|drive, now| drive.read(&read, None, now));
    let going = app.drive.uploads().remove(0);
    assert!(matches!(going.stage, Stage::Failed(_)), "{going:?}");
    assert_eq!(app.has("Discard"), 1);
    // They choose it again, and it begins again.
    let other = source("walk.txt", 12);
    app.call(|drive, now| drive.upload_again(going.number, Some(other), now));
    assert_eq!(app.has("Start"), 1);
}

#[test]
fn a_folder_is_one_batch_with_names_of_their_own() {
    let mut app = App::online();
    let files = [
        ("Plan.txt", "Trip"),
        ("Plan.txt", "Summer"),
        ("film.mp4", "Trip"),
    ];
    let files = files.map(|(name, folder)| (source(name, 3), folder.to_owned()));
    let folder = Some("Trip".to_owned());
    let place = FilePlace::Private;
    let batch = app.with(|drive, now| drive.upload(folder, files.into(), &place, &[], now));
    let going = app.drive.uploads();
    let names: Vec<&str> = going.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names, ["Plan.txt", "Plan (Summer).txt", "film.mp4"]);
    // None is turned away for its kind.
    let all = app.drive.batches().remove(0);
    assert_eq!((all.number, all.files, all.failed), (batch, 3, 0));
    app.call(|drive, now| drive.pause(batch, true, now));
    let paused = |it: &&Going| it.stage == Stage::Paused;
    assert_eq!(app.drive.uploads().iter().filter(paused).count(), 3);
    app.call(|drive, now| drive.cancel(batch, now));
    assert!(app.drive.uploads().is_empty());
}

fn write(app: &mut App) -> Part {
    let at = app
        .wants
        .iter()
        .position(|want| matches!(want, Want::Write(_)));
    let Want::Write(part) = app.wants.remove(at.unwrap()) else {
        unreachable!()
    };
    // A sum of all until there, as the disk of an app makes one.
    let sum = Ok(format!("{}+", part.sum));
    app.call(|drive, now| drive.wrote_part(part.load, sum, now));
    part
}

fn fetch(app: &mut App) -> std::ops::Range<u64> {
    let at = app
        .wants
        .iter()
        .position(|want| matches!(want, Want::Fetch { .. }));
    let Want::Fetch { ask, range, .. } = app.wants.remove(at.unwrap()) else {
        unreachable!()
    };
    let bytes = Bytes(vec![1; (range.end - range.start) as usize]);
    app.call(|drive, now| drive.fetched(ask, Ok(bytes), now));
    range
}

/// The disk makes a file for the next download, with this place.
fn reserve(app: &mut App, place: &str) -> u64 {
    let Want::Reserve { load, .. } = app.next(|want| matches!(want, Want::Reserve { .. })) else {
        unreachable!()
    };
    app.call(|drive, now| drive.reserved(load, Ok(place.into()), now));
    load
}

#[test]
fn a_download_goes_on_where_it_was() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    let mut large = file("a", 1);
    large["size"] = json!(PART + 5);
    app.snapshot("files:user:mira", json!({"files": [large], "next": null}));
    let to = To::File("/home/mira/a.txt".into());
    app.with(|drive, now| drive.load(&[id("a")], None, &to, now))
        .unwrap();
    assert_eq!(app.has("Content"), 0, "it has no place yet");
    reserve(&mut app, "a.txt.aulora-part");
    app.answer("Content", Ok(json!("/v2/files/content/t")));
    assert_eq!(fetch(&mut app), 0..PART);
    let part = write(&mut app);
    assert!(!part.is_last);
    assert_eq!(part.place.as_deref(), Some("a.txt.aulora-part"));
    app.passes(2_000);
    let mut app = app.restart();
    app.welcome(2);
    // First the disk says how much of it is there.
    assert_eq!(app.has("Content"), 0);
    let (load, there) = look(&mut app);
    assert_eq!(there.place, "a.txt.aulora-part");
    assert_eq!((there.got, there.sum.as_str()), (PART, "+"));
    app.call(|drive, now| drive.there(load, Some(PART), now));
    app.answer("Content", Ok(json!("/v2/files/content/t")));
    assert_eq!(fetch(&mut app), PART..PART + 5);
    let last = write(&mut app);
    assert!(last.is_last && last.sum == "+");
    assert!(app.drive.loads()[0].done);
}

/// What the app asks the disk about after a restart.
fn look(app: &mut App) -> (u64, Unfinished) {
    match app.next(|want| matches!(want, Want::Look { .. })) {
        Want::Look { load, there } => (load, there),
        _ => unreachable!(),
    }
}

/// The disk can't say for sure that what is there is this download's, or its bytes are others.
#[test]
fn a_download_begins_again_unless_what_is_there_is_surely_its_own() {
    for (there, is_own) in [(None, false), (Some(0), true)] {
        let mut app = App::online();
        app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
        let mut large = file("a", 1);
        large["size"] = json!(PART + 5);
        app.snapshot("files:user:mira", json!({"files": [large], "next": null}));
        let to = To::File("/home/mira/a.txt".into());
        app.with(|drive, now| drive.load(&[id("a")], None, &to, now))
            .unwrap();
        reserve(&mut app, "one");
        app.answer("Content", Ok(json!("/v2/files/content/t")));
        fetch(&mut app);
        write(&mut app);
        app.passes(2_000);
        let mut app = app.restart();
        app.welcome(2);
        let (load, _) = look(&mut app);
        app.call(|drive, now| drive.there(load, there, now));
        if !is_own {
            // Whatever it is, it stays, and nobody writes into it.
            assert_eq!(app.has("Content"), 0);
            reserve(&mut app, "two");
        }
        assert_eq!((app.has("reserve"), app.has("drop")), (0, 0));
        app.answer("Content", Ok(json!("/v2/files/content/t")));
        assert_eq!(fetch(&mut app), 0..PART);
        let first = write(&mut app);
        let place = if is_own { "one" } else { "two" };
        assert_eq!((first.place.as_deref(), first.from), (Some(place), 0));
        assert_eq!(first.sum, "");
    }
}

#[test]
fn an_older_version_is_loaded_with_its_own_size() {
    let version = |size: i64, kept: bool| {
        json!([{"revision": 1, "parents": [], "author": "mira", "at": 1, "size": size,
            "kept": kept, "lost": false},
            {"revision": 2, "parents": [1], "author": "mira", "at": 2, "size": 5,
            "kept": true, "lost": false}])
    };
    let mut app = App::online();
    app.open("a", 2, "tiles");
    let load = |app: &mut App, view| {
        let to = To::View(view);
        app.with(|drive, now| drive.load(&[id("a")], Some(1), &to, now))
            .unwrap();
        // The current one is another version, so its size says nothing.
        assert_eq!(app.has("Content"), 0);
    };
    load(&mut app, 7);
    app.answer("History", Ok(version(9, true)));
    app.answer("Content", Ok(json!("/v2/files/content/t")));
    assert_eq!(fetch(&mut app), 0..9);
    let part = write(&mut app);
    assert_eq!((part.to, part.is_last), (To::View(7), true));

    // Retention has taken it away.
    load(&mut app, 8);
    app.answer("History", Ok(version(9, false)));
    assert_eq!(app.has("Content"), 0);
    let failed = app.drive.loads().into_iter().find_map(|it| it.failed);
    assert_eq!(failed.as_deref(), Some("This version is no longer kept."));
}

#[test]
fn a_whole_list_is_saved_also_what_is_not_on_screen() {
    let mut app = App::online();
    let folder = "/home/mira/Trail".to_owned();
    app.with(|drive, now| drive.load_list(&Shelf::Mine, folder, now));
    app.answer("List", Ok(json!({"files": [file("a", 1)], "next": "p2"})));
    assert!(app.drive.is_listing());
    let mut other = file("b", 1);
    other["name"] = json!("A.TXT");
    app.answer("List", Ok(json!({"files": [other], "next": null})));
    let names: Vec<String> = app.drive.loads().into_iter().map(|it| it.name).collect();
    // Some disks don't tell large letters from small ones.
    assert_eq!(names, ["a.txt", "A (2).TXT"]);
}

#[test]
fn a_search_goes_on_through_empty_pages_and_works_offline() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    app.snapshot(
        "files:user:mira",
        json!({"files": [file("Trail-map", 1)], "next": null}),
    );
    app.call(|drive, now| drive.search(1, " trail ", now));
    app.answer("Search", Ok(json!({"files": [], "next": "p2"})));
    app.answer("Search", Ok(json!({"files": [file("x", 1)], "next": null})));
    assert_eq!(app.drive.found(1).unwrap().files().len(), 1);
    assert!(!app.drive.found(1).unwrap().is_offline());
    app.cut();
    app.call(|drive, now| drive.search(1, "MAP trail", now));
    let found = app.drive.found(1).unwrap();
    assert!(found.is_offline() && found.files().len() == 1);
}

#[test]
fn an_answer_to_an_older_search_does_not_count() {
    let mut app = App::online();
    app.call(|drive, now| drive.search(1, "a", now));
    app.call(|drive, now| drive.search(1, "ab", now));
    app.answer(
        "Search",
        Ok(json!({"files": [file("old", 1)], "next": null})),
    );
    assert!(app.drive.found(1).unwrap().files().is_empty());
    app.answer(
        "Search",
        Ok(json!({"files": [file("new", 1)], "next": null})),
    );
    assert_eq!(app.drive.found(1).unwrap().files().len(), 1);
}

#[test]
fn recent_files_are_read_again_each_minute_while_they_are_open() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Recent, now));
    app.answer("List", Ok(json!({"files": [file("a", 1)], "next": null})));
    app.passes(59_000);
    assert_eq!(app.has("List"), 0);
    app.passes(2_000);
    assert_eq!(app.has("List"), 1);
    app.answer("List", Ok(json!({"files": [], "next": null})));
    assert!(app.names(&Shelf::Recent).is_empty());
    app.call(|drive, now| drive.close_list(&Shelf::Recent, now));
    app.passes(300_000);
    assert_eq!(app.has("List"), 0);
}

#[test]
fn a_conflict_is_decided_for_what_was_seen() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_file(&id("a"), now));
    app.answer("Open", Ok(opened(file("a", 3))));
    let conflict = json!([{"id": 7, "base": 1, "tip": 2, "fromDrive": false}]);
    app.answer("Conflicts", Ok(conflict));
    let compared = app.sheet("a").compare(7).unwrap();
    let keep = aulora_api::files::Decision::Keep {
        side: aulora_api::files::Side::Other,
    };
    let act = app.with(|drive, now| drive.decide(&compared, keep, now));
    assert!(app.drive.is_saving(&id("a")));
    app.answer("Resolve", no(Code::Conflict));
    assert!(!app.drive.is_saving(&id("a")));
    let result = Err("No.".to_owned());
    assert!(app.says.contains(&Say::Acted { act, result }));
    // It is looked at again, since somebody was faster.
    assert!(app.has("Conflicts") >= 1);
}

/// Its record has no room on the disk, so it would wait there for ever.
#[test]
fn a_decision_that_is_too_large_is_refused_at_once() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_file(&id("a"), now));
    app.answer("Open", Ok(opened(file("a", 3))));
    let conflict = json!([{"id": 7, "base": 1, "tip": 2, "fromDrive": false}]);
    app.answer("Conflicts", Ok(conflict));
    let compared = app.sheet("a").compare(7).unwrap();
    let decide = |app: &mut App, bytes: usize| {
        let decision = aulora_api::files::Decision::Edited {
            side: aulora_api::files::Side::Current,
            edits: typed_word(&"a".repeat(bytes)),
        };
        app.with(|drive, now| drive.decide(&compared, decision, now))
    };
    let act = decide(&mut app, aulora_storage::MAX_DRAFT);
    let is_refused = |say: &Say| matches!(say, Say::Acted { act: own, result: Err(why) } if *own == act && why.contains("too large"));
    assert!(app.says.iter().any(is_refused));
    assert!(!app.drive.is_saving(&id("a")) && !app.drive.is_unkept());
    assert_eq!(app.has("Resolve"), 0);
    // One that somebody may offer arrives.
    decide(&mut app, MOST_DECIDED - 1_000);
    assert!(app.drive.is_saving(&id("a")) && !app.drive.is_unkept());
    assert_eq!(app.has("Resolve"), 1);
}

/// The version that is being brought back, and over which one.
fn brought_back(app: &App) -> Option<(i64, i64)> {
    app.wants.iter().find_map(|want| match want {
        Want::Send { order, .. } => match &**order {
            Order::Restore(it) => Some((it.revision, it.base)),
            _ => None,
        },
        _ => None,
    })
}

/// The file is another version now. After one's own change the lists ask for it as well.
fn learn(app: &mut App, revision: i64) {
    app.passes(1_000);
    for _ in 0..app.has("Open") {
        app.answer("Open", Ok(opened(file("a", revision))));
    }
    app.answer("Conflicts", Ok(json!([])));
    app.answer("View", Ok(part(revision, 1, "x")));
}

#[test]
fn a_change_is_taken_back_and_made_again_and_theirs_stays() {
    let mut app = App::online();
    app.open("a", 1, "x");
    let way = |app: &App, go| app.sheet("a").way(go);
    let go = |app: &mut App, go, beside| {
        app.with(|drive, now| match drive.step(&id("a"), go, beside, now) {
            Some((_, out)) => (true, out),
            None => (false, drive.tick(now)),
        })
    };
    assert_eq!(way(&app, Go::Back), None);
    app.with(|drive, now| drive.edit(&id("a"), typed_word("One "), now))
        .unwrap();
    // Not before the change is saved.
    assert_eq!(way(&app, Go::Back), None);
    app.passes(1_000);
    let saved = |revision: i64| json!({"revision": revision, "head": revision, "conflict": null, "fork": null});
    let edited = json!({"is": "saved", "saved": saved(2), "merged": false, "staleCharts": false});
    app.answer("Edit", Ok(edited));
    assert!(go(&mut app, Go::Back, false));
    assert_eq!(brought_back(&app), Some((1, 2)));
    // One at a time.
    assert_eq!(way(&app, Go::Back), None);
    app.answer("Restore", Ok(saved(3)));
    learn(&mut app, 3);
    assert_eq!(way(&app, Go::Back), None);
    assert!(go(&mut app, Go::Forth, false));
    assert_eq!(brought_back(&app), Some((2, 3)));
    app.answer("Restore", Ok(saved(4)));
    learn(&mut app, 4);

    // Theo has written since. Without a question nothing is done, and after it the old version
    // goes beside his.
    app.event("file:a", "head", json!({"revision": 5}));
    learn(&mut app, 5);
    assert!(way(&app, Go::Back).unwrap().beside);
    assert_eq!(way(&app, Go::Forth), None);
    assert!(!go(&mut app, Go::Back, false));
    assert_eq!(brought_back(&app), None);
    assert!(go(&mut app, Go::Back, true));
    assert_eq!(brought_back(&app), Some((1, 2)));
    let beside = json!({"revision": 6, "head": 5, "conflict": 9, "fork": null});
    app.answer("Restore", Ok(beside));
    assert_eq!(way(&app, Go::Back), None);
}

#[test]
fn an_answer_that_never_came_does_not_make_a_file_twice() {
    let mut app = App::online();
    let place = FilePlace::Private;
    app.with(|drive, now| drive.new_file("Notes.txt", Format::Text, &place, &[], now));
    let of = |app: &App| {
        let found = app.wants.iter().find_map(|want| match want {
            Want::Send { order, .. } => match &**order {
                Order::New(it) => Some((it.once.save.clone(), it.file.clone(), it.once.epoch)),
                _ => None,
            },
            _ => None,
        });
        found.unwrap()
    };
    let first = of(&app);
    app.answer("New", no(Code::Unavailable));
    app.passes(5_000);
    assert_eq!(of(&app), first);
    let saved = json!({"revision": 1, "head": 1, "conflict": null, "fork": null});
    app.answer("New", Ok(saved));
    let made = |say: &Say| matches!(say, Say::Saved { file, .. } if *file == first.1);
    assert!(app.says.iter().any(made));
}

#[test]
fn a_file_is_linked_only_after_the_terms_were_read() {
    let mut app = App::online();
    let pick: aulora_api::files::Picked = serde_json::from_value(json!({
        "connection": "c", "driveFile": "d", "until": 1, "linked": null,
        "seen": {"name": "Plan.docx", "can": "link", "why": null},
    }))
    .unwrap();
    let place = FilePlace::Private;
    app.with(|drive, now| drive.link_pick(&pick, &place, &[], now));
    assert_eq!(app.has("Link"), 0);
    app.call(|drive, now| drive.ask_terms(&pick, now));
    let terms = json!({"text": ["Both stay the same."], "id": "t1"});
    app.answer("GetTerms", Ok(terms.clone()));
    // Nor before the numbers of Drive's history were there, for this very file.
    app.with(|drive, now| drive.link_pick(&pick, &place, &[], now));
    app.answer("GetDriveHistory", no(Code::Unavailable));
    assert_eq!(app.drive.google().history("d"), Some(Err("No.")));
    app.with(|drive, now| drive.link_pick(&pick, &place, &[], now));
    assert_eq!(app.has("Link"), 0);
    app.call(|drive, now| drive.ask_terms(&pick, now));
    assert_eq!(app.drive.google().history("d"), None);
    app.answer("GetTerms", Ok(terms));
    let numbers = json!({"versions": 3, "pinned": 1, "unpinned": 2, "headroom": 179,
        "earlyPurge": false});
    app.answer("GetDriveHistory", Ok(numbers));
    let mut other = pick.clone();
    other.drive_file = "e".into();
    app.with(|drive, now| drive.link_pick(&other, &place, &[], now));
    assert_eq!(app.has("Link"), 0);
    app.with(|drive, now| drive.link_pick(&pick, &place, &[], now));
    assert_eq!(app.has("Link"), 1);
    // The same goes for disconnecting: first the links that stop.
    app.with(Drive::disconnect);
    assert_eq!(app.has("Disconnect"), 0);
    app.call(Drive::preview_disconnect);
    let link = json!([{"link": "l1", "file": "a", "unsent": true, "uncertain": false,
        "copy": false}]);
    app.answer("PreviewDisconnect", Ok(link));
    app.with(Drive::disconnect);
    assert_eq!(app.has("Disconnect"), 1);
}

#[test]
fn words_in_steps_are_only_those_that_were_typed() {
    let mut edits = typed_word("Hello ");
    if let Edits::Text(all) = &mut edits {
        all.push(TextEdit {
            start: 6,
            end: 9,
            seen: "old".into(),
            new: "there".into(),
        });
    }
    assert_eq!(typed(&edits), "Hello there");
}

// Pictures that are here already, before others can read them.

/// A photo of Mira's in their own files.
fn photo(revision: i64) -> Value {
    let mut file = file("boat", revision);
    (file["name"], file["format"]) = (json!("boat.jpg"), json!("jpeg"));
    file
}

fn told(revision: i64, current: &str, older: &str) -> Value {
    let finding = |says: &str| match says {
        "" => json!({}),
        says => json!({says: true}),
    };
    // One of them lies beside the others.
    let (versions, current, older) = (revision + 1, finding(current), finding(older));
    json!({"revision": revision, "versions": versions, "current": current, "older": older})
}

/// Nobody had the file by name before.
fn share(people: Vec<aulora_api::files::Person>) -> Change {
    let seen = vec![];
    Change::Share { seen, people }
}

fn open_channel() -> Change {
    Change::Move(FilePlace::Channel(id("open")))
}

impl App {
    fn with_photo() -> Self {
        let mut app = Self::online();
        app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
        let page = json!({"files": [photo(3), file("words", 1)], "next": null});
        app.snapshot("files:user:mira", page);
        app
    }

    fn change(&mut self, name: &str, change: Change) -> u64 {
        self.with(|drive, now| drive.change(&id(name), change, now))
    }

    fn decide(&mut self, act: u64, take: Take) {
        self.call(|drive, now| drive.answer(act, take, now));
    }

    /// What each move says about the look before it.
    fn looked(&self) -> Vec<Option<i64>> {
        let moves = self.wants.iter().filter_map(|want| match want {
            Want::Change {
                act_on: Act::Move(own),
                ..
            } => Some(own.looked),
            _ => None,
        });
        moves.collect()
    }

    fn copies(&self) -> Vec<aulora_api::files::CopyClean> {
        let sent = self.wants.iter().filter_map(|want| match want {
            Want::Send { order, .. } => match &**order {
                Order::CopyClean(copy) => Some(copy.clone()),
                _ => None,
            },
            _ => None,
        });
        sent.collect()
    }
}

#[test]
fn nobody_gets_to_read_a_picture_before_it_was_looked_at() {
    let mut app = App::with_photo();
    let act = app.change("boat", open_channel());
    assert!(app.drive.is_looking(act) && app.drive.has_changes());
    assert_eq!((app.has("GetTells"), app.has("Move")), (1, 0));
    app.answer("GetTells", Ok(told(3, "place", "")));
    // Nothing goes before the answer, and whoever closes the app is asked.
    assert!(app.says.contains(&Say::Asks(act)) && app.drive.has_changes());
    assert_eq!(app.has("Move"), 0);
    let ask = app.drive.asks(act).unwrap();
    assert!(ask.text.starts_with("This picture says where"), "{ask:?}");
    // Somebody else's answer changes nothing here.
    app.decide(act + 100, Take::AsItIs);
    assert_eq!(app.has("Move"), 0);
    app.decide(act, Take::AsItIs);
    assert_eq!(app.has("Move"), 1);
    // The server lets nobody read a version that came after its look.
    assert_eq!(app.looked(), [Some(4)]);
    app.done("Move", Ok(Value::Null));
    // It is the same number from the beginning to the end.
    let result = Ok(());
    assert!(app.says.contains(&Say::Acted { act, result }));
    assert!(!app.drive.has_changes());
}

#[test]
fn a_film_and_whatever_nothing_shows_are_looked_at_too() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    let files = [("lake", "film"), ("shore", "other")].map(|(name, format)| {
        let mut file = file(name, 1);
        file["format"] = json!(format);
        file
    });
    app.snapshot("files:user:mira", json!({"files": files, "next": null}));
    for (name, beginning) in [
        ("lake", "This film says where it was taken."),
        ("shore", "This picture says where it was taken."),
    ] {
        let act = app.change(name, open_channel());
        assert_eq!((app.has("GetTells"), app.has("Move")), (1, 0));
        app.answer("GetTells", Ok(told(1, "place", "")));
        let ask = app.drive.asks(act).unwrap();
        assert!(ask.text.starts_with(beginning), "{ask:?}");
        app.decide(act, Take::Leave);
        assert_eq!(app.has("Move"), 0);
    }
}

#[test]
fn what_says_nothing_or_goes_to_nobody_new_is_not_asked_about() {
    let mut app = App::with_photo();
    app.change("words", open_channel());
    app.change("boat", Change::Rename("lake.jpg".into()));
    app.change("boat", share(vec![]));
    assert_eq!(app.has("GetTells"), 0);
    assert_eq!(
        (app.has("Move"), app.has("Rename"), app.has("Share")),
        (1, 1, 1)
    );
    let act = app.change("boat", open_channel());
    app.answer("GetTells", Ok(told(3, "", "")));
    assert!(!app.says.contains(&Say::Asks(act)));
    assert_eq!(app.has("Move"), 2);
    // A text needs no look, and a picture that says nothing had one.
    assert_eq!(app.looked(), [None, Some(4)]);
}

#[test]
fn others_get_a_copy_and_the_picture_stays_where_it_is() {
    let mut app = App::with_photo();
    let act = app.change("boat", open_channel());
    app.answer("GetTells", Ok(told(3, "", "place")));
    app.decide(act, Take::Clean);
    let copy = app.copies().remove(0);
    assert_eq!((copy.file, copy.revision), (id("boat"), 3));
    assert_eq!(copy.place, FilePlace::Channel(id("open")));
    assert_eq!(copy.name, "boat.jpg");
    assert_eq!(app.has("Move"), 0);
    let saved = json!({"revision": 1, "head": 1, "conflict": null, "fork": null});
    app.answer("CopyClean", Ok(saved));
    let made = |say: &Say| matches!(say, Say::Saved { act: own, file, .. } if *own == act && *file == copy.copy);
    assert!(app.says.iter().any(made));

    // For somebody by name it lies beside the first one, and only they get to read it.
    let theo = aulora_api::files::Person {
        user: id("theo"),
        edit: false,
    };
    let act = app.change("boat", share(vec![theo.clone()]));
    app.answer("GetTells", Ok(told(3, "camera", "")));
    app.decide(act, Take::Clean);
    let copy = app.copies().remove(0);
    assert!(copy.seen.is_empty(), "nobody had the original");
    assert_eq!((copy.place, copy.people), (FilePlace::Private, vec![theo]));
    assert_eq!(copy.name, "boat (copy).jpg");
    assert_eq!(app.has("Share"), 0);
}

#[test]
fn a_copy_that_got_no_answer_is_not_made_twice() {
    let mut app = App::with_photo();
    let act = app.change("boat", open_channel());
    app.answer("GetTells", Ok(told(3, "place", "")));
    app.decide(act, Take::Clean);
    let first = app.copies().remove(0);
    app.cut();
    let mut app = app.restart();
    app.welcome(2);
    let again = app.copies().remove(0);
    assert_eq!((again.copy, again.once.save), (first.copy, first.once.save));
}

#[test]
fn a_picture_that_nobody_could_look_at_stays_where_it_is() {
    let mut app = App::with_photo();
    let act = app.change("boat", open_channel());
    app.answer("GetTells", no(Code::RateLimited));
    let why = "Nothing was shared, because nobody could look at this file. No.";
    let result = Err(why.to_owned());
    assert!(app.says.contains(&Say::Acted { act, result }));
    assert_eq!(app.has("Move"), 0);
    // One that can't be cleaned goes as it is, or not at all.
    let act = app.change("boat", open_channel());
    app.answer("GetTells", Ok(told(3, "unsure", "")));
    app.decide(act, Take::Clean);
    assert!(app.copies().is_empty() && app.drive.asks(act).is_some());
    app.decide(act, Take::Leave);
    assert!(app.drive.asks(act).is_none() && !app.drive.has_changes());
    assert_eq!(app.has("Move"), 0);
}

#[test]
fn an_answer_does_not_count_for_a_version_that_came_after_the_question() {
    let mut app = App::with_photo();
    let act = app.change("boat", open_channel());
    app.answer("GetTells", Ok(told(3, "camera", "")));
    let page = json!({"files": [photo(4)], "next": null});
    app.snapshot("files:user:mira", page);
    app.decide(act, Take::AsItIs);
    assert_eq!((app.has("Move"), app.has("GetTells")), (0, 1));
    assert!(app.drive.is_looking(act));
    app.answer("GetTells", Ok(told(4, "place", "camera")));
    assert!(app.drive.asks(act).unwrap().text.contains("says where"));
    // Without a connection the question waits, and nothing is lost.
    app.cut();
    app.decide(act, Take::AsItIs);
    assert!(app.drive.asks(act).is_some());
    app.welcome(2);
    app.decide(act, Take::AsItIs);
    assert_eq!(app.has("Move"), 1);
}

#[test]
fn a_question_goes_when_the_access_does() {
    let mut app = App::with_photo();
    let act = app.change("boat", open_channel());
    app.answer("GetTells", Ok(told(3, "place", "")));
    app.close_stream("files:user:mira");
    assert!(app.drive.asks(act).is_none());
    app.decide(act, Take::AsItIs);
    assert_eq!(app.has("Move"), 0);
}

#[test]
fn a_card_can_say_what_the_file_is_called_that_it_leads_to() {
    let mut app = App::online();
    let both = [id("a"), id("b")];
    app.call(|drive, now| drive.need(&both, now));
    app.call(|drive, now| drive.need(&both, now));
    assert_eq!(app.has("Open"), 2, "once for each");
    assert_eq!(app.drive.referred(&both[0]), Some(&Referred::Loading));
    app.answer("Open", Ok(opened(file("a", 1))));
    app.answer("Open", no(Code::NotFound));
    let name = |app: &App| match app.drive.referred(&both[0]) {
        Some(Referred::Here(file)) => file.name.clone().unwrap(),
        other => panic!("{other:?}"),
    };
    assert_eq!(name(&app), "a.txt");
    assert_eq!(app.drive.referred(&both[1]), Some(&Referred::Gone));
    // Without a connection it is still called that. With the next one, it is looked at again.
    app.cut();
    assert_eq!(name(&app), "a.txt");
    app.says.clear();
    app.welcome(2);
    assert!(app.says.contains(&Say::Referred(both[0].clone())));
    assert_eq!(app.has("Open"), 0);
    app.call(|drive, now| drive.need(&both[..1], now));
    app.answer("Open", no(Code::Denied));
    assert_eq!(app.drive.referred(&both[0]), Some(&Referred::Gone));
}

#[test]
fn what_the_sync_tells_somebody_changes_an_open_file() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    assert_eq!(app.has("Open"), 0);
    let other = json!({"id": "n1", "file": "b"});
    app.event("user:mira", "file_notice", other);
    assert_eq!(app.has("Open"), 0);
    let news = json!({"id": "n2", "file": "a"});
    app.event("user:mira", "file_notice", news);
    // Its links are asked for with the answer.
    assert_eq!(app.has("Open"), 1);
    let mut linked = opened(file("a", 1));
    linked["links"] = json!(["l1"]);
    app.answer("Open", Ok(linked));
    assert_eq!(app.has("GetLink"), 1);
}

#[test]
fn a_link_is_looked_at_again_before_it_ends_and_then_it_is_gone() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    let changed = |app: &mut App, links: Value| {
        app.event("user:mira", "file_notice", json!({"id": "n1", "file": "a"}));
        let mut answer = opened(file("a", 1));
        answer["links"] = links;
        app.answer("Open", Ok(answer));
    };
    changed(&mut app, json!(["l1"]));
    let link = |unsent: bool| {
        json!({"state": "active", "reasons": [], "notices": [], "audience": null, "revision": 1,
            "gaps": [], "copy": null, "ending": {"unsent": unsent}})
    };
    app.answer("GetLink", Ok(link(false)));
    let unsent = |app: &App| {
        let (_, link) = app.sheet("a").links().next().unwrap();
        link.unwrap().ending.unwrap().unsent
    };
    assert!(!unsent(&app));
    app.call(|drive, now| drive.look_at_link(&id("a"), &id("l1"), now));
    app.answer("GetLink", Ok(link(true)));
    assert!(unsent(&app));
    changed(&mut app, json!([]));
    assert_eq!(app.sheet("a").links().count(), 0);
}

// Google documents.

fn opened_google(kind: &str, modified: i64) -> Value {
    json!({
        "file": {"id": "plan", "name": "Plan", "kind": kind, "modifiedAt": modified, "addedAt": 1,
            "connected": true},
        "trashed": false, "formats": ["pdf"], "copies": [],
    })
}

/// A part of a tab, as Google has it at this revision.
fn read_google(revision: &str, tab: &Value, content: &Content) -> Value {
    json!({"revision": revision, "canEdit": true, "tabs": [tab], "tab": tab["id"], "parts": 1,
        "content": content})
}

fn page(text: &str) -> Content {
    Content::Word(Word {
        styles: vec![],
        blocks: vec![Block::Paragraph(Paragraph {
            index: 0,
            text: text.into(),
            locked: vec![],
            runs: vec![],
            links: vec![],
            style: None,
            align: None,
            list: None,
        })],
    })
}

fn saved_google(revision: &str) -> Value {
    json!({"is": "saved", "revision": revision, "merged": false, "checked": true, "review": []})
}

impl App {
    fn doc(&self) -> &Doc {
        self.drive.doc(&id("plan")).unwrap()
    }

    /// Opens a Google Doc with one line.
    fn open_doc(&mut self, text: &str) {
        self.call(|drive, now| drive.open_doc(&id("plan"), now));
        self.answer("OpenGoogle", Ok(opened_google("document", 1)));
        assert!(!self.doc().is_whole());
        let tab = json!({"id": "t1", "title": "Tab 1", "level": 0});
        self.answer("ReadGoogle", Ok(read_google("r1", &tab, &page(text))));
        assert!(self.doc().is_whole());
    }

    fn type_into_doc(&mut self, seen: &str, new: &str) {
        let edits = Edits::Word(vec![WordEdit::Type {
            paragraph: 0,
            seen: seen.into(),
            start: 0,
            end: 0,
            new: new.into(),
        }]);
        let typed =
            self.with(|drive, now| drive.edit_doc(&id("plan"), "r1", Some("t1"), edits, now));
        typed.unwrap();
        self.passes(2_000);
    }

    /// The cells that the next request asks for.
    fn wanted_cells(&self) -> String {
        let range = self.wants.iter().find_map(|want| match want {
            Want::Send { order, .. } => match &**order {
                Order::ReadGoogle(read) => read.range.clone(),
                _ => None,
            },
            _ => None,
        });
        range.expect("cells are asked for")
    }
}

#[test]
fn a_google_document_stays_on_screen_while_it_is_read_again() {
    let mut app = App::online();
    app.open_doc("tiles");
    app.type_into_doc("tiles", "blue ");
    app.answer("EditGoogle", Ok(saved_google("r2")));
    assert_eq!(app.doc().saving(), State::Saved);
    // It is asked for once more, and until then the old one can still be read and changed.
    assert!(app.doc().is_whole() && app.doc().can_edit());
    app.says.clear();
    let tab = json!({"id": "t1", "title": "Tab 1", "level": 0});
    let new = page("blue tiles");
    app.answer("ReadGoogle", Ok(read_google("r2", &tab, &new)));
    assert_eq!(app.doc().content(), Some(&new));
    assert_eq!(app.doc().revision(), Some("r2"));
    assert!(app.says.contains(&Say::Reread(id("plan"))));
}

#[test]
fn whoever_looks_at_the_end_of_a_google_sheet_stays_there() {
    let mut app = App::online();
    let tab = json!({"id": "Costs", "title": "Costs", "level": 0, "size": [1_000, 5]});
    let nothing = Content::Workbook(Workbook::default());
    let read = |revision| Ok(read_google(revision, &tab, &nothing));
    app.call(|drive, now| drive.open_doc(&id("plan"), now));
    app.answer("OpenGoogle", Ok(opened_google("spreadsheet", 1)));
    assert_eq!(app.wanted_cells(), "A1:Z200");
    app.answer("ReadGoogle", read("r1"));
    let last = Cells {
        at: (900, 0),
        count: (200, 26),
    };
    app.call(|drive, now| drive.show_cells(&id("plan"), last.at, last.count, now));
    assert_eq!(app.wanted_cells(), "A901:E1000");
    // The screen says which cells it shows, and not which it waits for.
    assert_eq!(app.doc().cells().unwrap().0.at, (0, 0));
    app.answer("ReadGoogle", read("r1"));
    assert_eq!(app.doc().cells(), Some((last, (1_000, 5))));
    let edits = Edits::Workbook(vec![SheetEdit::Set {
        sheet: "Costs".into(),
        cell: "A901".into(),
        seen: CellContent::Empty,
        content: CellContent::Number(7.),
        number: None,
    }]);
    let typed = app.with(|drive, now| drive.edit_doc(&id("plan"), "r1", None, edits, now));
    typed.unwrap();
    app.passes(2_000);
    app.answer("EditGoogle", Ok(saved_google("r2")));
    assert_eq!(app.wanted_cells(), "A901:E1000");
}

/// The cells of a sheet with this many rows, as Google has them at this revision. What begins with
/// `=` is a formula.
fn costs(revision: &str, tab: &str, rows: u32, cells: &[(&str, &str)]) -> Value {
    let tab_of =
        |id: &str| json!({"id": id, "sheet": 7, "title": id, "level": 0, "size": [rows, 5]});
    let cells: Vec<Value> = cells
        .iter()
        .map(|(at, text)| json!({"at": at, "holds": holds(text)}))
        .collect();
    json!({"revision": revision, "canEdit": true, "tabs": [tab_of("Costs"), tab_of("Plan")],
        "tab": tab, "parts": 1, "content": {"kind": "workbook", "holds": {
            "sheets": [{"name": tab, "hidden": false, "cells": true, "columns": [], "rows": [],
                "merged": [], "frozen": [0, 0]}],
            "formats": [], "cells": [{"sheet": 0, "cells": cells}]}}})
}

fn holds(text: &str) -> CellContent {
    match text.strip_prefix('=') {
        Some(formula) => CellContent::Formula(formula.into()),
        None => CellContent::Text(text.into()),
    }
}

const RENT: (&str, &str) = ("A1", "Rent");

impl App {
    /// Opens a Google Sheet with one word in it.
    fn open_costs() -> Self {
        let mut app = Self::online();
        app.call(|drive, now| drive.open_doc(&id("plan"), now));
        app.answer("OpenGoogle", Ok(opened_google("spreadsheet", 1)));
        app.answer("ReadGoogle", Ok(costs("r1", "Costs", 100, &[RENT])));
        app
    }

    /// Types into an empty cell of a sheet that was read at this revision.
    fn sets(&mut self, seen: &str, sheet: &str, cell: &str, text: &str) {
        let edits = Edits::Workbook(vec![SheetEdit::Set {
            sheet: sheet.into(),
            cell: cell.into(),
            seen: CellContent::Empty,
            content: holds(text),
            number: None,
        }]);
        let typed = self.with(|drive, now| drive.edit_doc(&id("plan"), seen, None, edits, now));
        typed.unwrap();
    }

    /// The version and the cells of the only save that is on its way.
    fn saves_cells(&self) -> (String, Vec<String>) {
        assert_eq!(self.has("EditGoogle"), 1);
        let sent = self.wants.iter().find_map(|want| match want {
            Want::Send { order, .. } => match &**order {
                Order::EditGoogle(edit) => Some(serde_json::to_value(edit).unwrap()),
                _ => None,
            },
            _ => None,
        });
        let sent = sent.unwrap();
        let steps = sent["change"]["edits"]["steps"].as_array().unwrap().iter();
        let cells = steps.map(|step| step["cell"].as_str().unwrap().to_owned());
        (sent["revision"].as_str().unwrap().into(), cells.collect())
    }

    /// The cells that wait, and nobody is asked about them.
    fn waits_quietly(&self) -> usize {
        assert!(self.doc().stop().is_none(), "{:?}", self.doc().stop());
        assert_eq!(self.has("EditGoogle"), 0);
        self.unsaved_cells()
    }

    fn unsaved_cells(&self) -> usize {
        match self.doc().unsaved() {
            Some(Edits::Workbook(steps)) => steps.len(),
            None => 0,
            other => panic!("{other:?}"),
        }
    }
}

/// Three formulas, one right after the other. The first one is on its way while the others are typed.
fn three_formulas() -> App {
    let mut app = App::open_costs();
    app.sets("r1", "Costs", "B1", "=A1");
    app.passes(2_000);
    assert_eq!(app.saves_cells(), ("r1".into(), vec!["B1".into()]));
    app.sets("r1", "Costs", "B2", "=A2");
    app.sets("r1", "Costs", "B3", "=A3");
    app.answer("EditGoogle", Ok(saved_google("r2+")));
    app.passes(2_000);
    // Nobody has read that version yet.
    assert_eq!(app.waits_quietly(), 2);
    assert_eq!(app.doc().saving(), State::Unsaved);
    assert_eq!(app.wanted_cells(), "A1:E100");
    app
}

#[test]
fn formulas_that_somebody_types_quickly_are_saved_without_a_question() {
    let mut app = three_formulas();
    let now = costs("r2", "Costs", 100, &[RENT, ("B1", "=A1")]);
    app.answer("ReadGoogle", Ok(now));
    app.passes(1_000);
    let both = vec!["B2".into(), "B3".into()];
    assert_eq!(app.saves_cells(), ("r2".into(), both));
    app.answer("EditGoogle", Ok(saved_google("r3+")));
    assert_eq!((app.waits_quietly(), app.doc().saving()), (0, State::Saved));
    // The view gets what is there now.
    assert_eq!(app.wanted_cells(), "A1:E100");
}

#[test]
fn a_formula_waits_for_somebody_if_there_is_a_new_row() {
    let mut app = three_formulas();
    let now = costs(
        "r2",
        "Costs",
        101,
        &[("A1", "New"), ("A2", "Rent"), ("B2", "=A2")],
    );
    app.answer("ReadGoogle", Ok(now));
    // One question about both of them, beside how it is now.
    assert!(matches!(app.doc().stop(), Some(Stop::Moved { .. })));
    assert!(app.doc().is_beside());
    app.passes(10_000);
    assert_eq!((app.has("EditGoogle"), app.unsaved_cells()), (0, 2));
}

/// What was saved is there at first, and then somebody else writes over it. Or they put another sheet
/// in the place of this one, with the same name.
#[test]
fn a_formula_waits_for_somebody_if_what_it_reads_is_another() {
    let same = || costs("r2", "Costs", 100, &[RENT, ("B1", "=A1")]);
    let mut sheet = same();
    sheet["tabs"][0]["sheet"] = json!(8);
    let written = costs("r2", "Costs", 100, &[RENT, ("B1", "90")]);
    let removed = costs("r2", "Costs", 100, &[RENT]);
    for (now, asks) in [
        (same(), false),
        (sheet, true),
        (written, true),
        (removed, true),
    ] {
        let mut app = three_formulas();
        app.answer("ReadGoogle", Ok(now.clone()));
        app.passes(1_000);
        assert_eq!(app.doc().stop().is_some(), asks, "{now}");
        assert_eq!(app.has("EditGoogle"), usize::from(!asks), "{now}");
        assert_eq!(app.unsaved_cells(), 2);
    }
}

/// The server refuses to take a column away if somebody has written into it where Mira hasn't looked.
/// What she has seen of it is still the same, and says nothing about that.
#[test]
fn a_column_is_never_removed_by_a_second_try_of_the_app() {
    let mut app = App::open_costs();
    let edits = Edits::Workbook(vec![SheetEdit::RemoveColumns {
        sheet: "Costs".into(),
        columns: "B:B".into(),
    }]);
    app.with(|drive, now| drive.edit_doc(&id("plan"), "r1", None, edits, now))
        .unwrap();
    app.passes(2_000);
    let moved = json!({"is": "moved", "revision": null, "why": "Somebody was faster."});
    app.answer("EditGoogle", Ok(moved));
    assert!(app.doc().stop().is_some());
    app.answer("ReadGoogle", Ok(costs("r2", "Costs", 100, &[RENT])));
    app.passes(10_000);
    assert_eq!((app.has("EditGoogle"), app.unsaved_cells()), (0, 1));
    assert!(app.doc().stop().is_some());
}

#[test]
fn what_is_saved_does_not_pile_up_while_a_document_is_open() {
    let mut app = App::open_costs();
    let cell = |at: usize| format!("B{}", at % 90 + 1);
    let saved = |at: usize| Ok(saved_google(&format!("s{at}+")));
    // Somebody types all the time, so that there is never a moment to read it again.
    app.sets("r1", "Costs", &cell(0), "x");
    app.passes(2_000);
    for at in 1..200 {
        app.sets("r1", "Costs", &cell(at), "x");
        app.answer("EditGoogle", saved(at));
        assert!(app.doc().landed() <= 64);
        app.passes(2_000);
    }
    app.answer("EditGoogle", saved(200));
    // Now there is one, and what it has in it isn't needed any more.
    for at in 201..204 {
        let now = costs(&format!("r{at}"), "Costs", 100, &[RENT]);
        app.answer("ReadGoogle", Ok(now));
        app.sets(&format!("r{at}"), "Costs", &cell(at), "x");
        app.passes(2_000);
        app.answer("EditGoogle", saved(at));
    }
    assert!(app.doc().landed() <= 3, "{}", app.doc().landed());
    assert!(app.doc().stop().is_none());
}

#[test]
fn a_formula_that_waits_can_read_another_sheet() {
    for other in ["Rent", "Food"] {
        let mut app = App::open_costs();
        app.call(|drive, now| drive.show_tab(&id("plan"), "Plan".into(), now));
        app.answer("ReadGoogle", Ok(costs("r1", "Plan", 100, &[])));
        app.sets("r1", "Plan", "A1", "=Costs!A1");
        app.passes(2_000);
        app.sets("r1", "Plan", "A2", "=Costs!A1");
        app.answer("EditGoogle", Ok(saved_google("r2+")));
        app.passes(2_000);
        // First what is on screen, and then what they have seen of the other sheet.
        let plan = costs("r2", "Plan", 100, &[("A1", "=Costs!A1")]);
        app.answer("ReadGoogle", Ok(plan));
        assert_eq!(app.waits_quietly(), 1);
        app.answer(
            "ReadGoogle",
            Ok(costs("r2", "Costs", 100, &[("A1", other)])),
        );
        app.passes(1_000);
        let is_same = other == "Rent";
        assert_eq!(app.has("EditGoogle"), usize::from(is_same), "{other}");
        assert_eq!(app.doc().stop().is_none(), is_same, "{other}");
        assert_eq!(app.unsaved_cells(), 1);
    }
}

/// The cell was open while the sheet was read again, so it belongs to the version from before.
#[test]
fn an_open_cell_goes_on_only_if_nobody_else_was_there() {
    for (rows, cells) in [
        (100, [RENT, ("B1", "=A1")]),
        (101, [("A2", "Rent"), ("B2", "=A2")]),
    ] {
        let mut app = App::open_costs();
        app.sets("r1", "Costs", "B1", "=A1");
        app.passes(2_000);
        app.answer("EditGoogle", Ok(saved_google("r2+")));
        let now = || Ok(costs("r2", "Costs", rows, &cells));
        app.answer("ReadGoogle", now());
        app.sets("r1", "Costs", "B2", "=A2");
        app.passes(2_000);
        assert_eq!(app.waits_quietly(), 1);
        app.answer("ReadGoogle", now());
        app.passes(1_000);
        if rows == 100 {
            assert_eq!(app.saves_cells(), ("r2".into(), vec!["B2".into()]));
        } else {
            assert_eq!((app.has("EditGoogle"), app.unsaved_cells()), (0, 1));
            assert!(app.doc().stop().is_some() && app.doc().is_beside());
        }
    }
}

/// A sheet of a spreadsheet with several, each with this many rows and five columns.
fn part_of(revision: &str, tabs: &[&str], tab: &str, rows: u32, cells: &[(&str, &str)]) -> Value {
    let mut read = costs(revision, tab, rows, cells);
    let tabs = tabs.iter().enumerate();
    let tabs = tabs.map(
        |(at, own)| json!({"id": own, "sheet": at, "title": own, "level": 0, "size": [rows, 5]}),
    );
    read["tabs"] = tabs.collect();
    read
}

fn moved_google() -> Value {
    let why = "That doesn't fit any more: the document has changed since you opened it.";
    json!({"is": "moved", "revision": null, "why": why})
}

impl App {
    /// Opens a spreadsheet and looks at each of these sheets, all at the first revision.
    fn looks_at(tabs: &[&str], rows: u32, cells: &[(&str, &str)]) -> Self {
        let mut app = Self::online();
        app.call(|drive, now| drive.open_doc(&id("plan"), now));
        app.answer("OpenGoogle", Ok(opened_google("spreadsheet", 1)));
        for (at, tab) in tabs.iter().enumerate() {
            if at > 0 {
                let tab = (*tab).to_owned();
                app.call(|drive, now| drive.show_tab(&id("plan"), tab, now));
            }
            app.answer("ReadGoogle", Ok(part_of("r1", tabs, tab, rows, cells)));
        }
        app
    }

    /// The sheet and the cells that are read next.
    fn wanted_part(&self) -> Option<(String, String)> {
        self.wants.iter().find_map(|want| match want {
            Want::Send { order, .. } => match &**order {
                Order::ReadGoogle(read) => Some((read.tab.clone()?, read.range.clone()?)),
                _ => None,
            },
            _ => None,
        })
    }

    /// Answers each reading of a sheet with what it holds now, until nothing more is asked for.
    fn reads_parts(&mut self, now: impl Fn(&str) -> Value) -> Vec<String> {
        let mut read = vec![];
        while let Some((tab, _)) = self.wanted_part() {
            assert!(read.len() < 20, "it reads for ever");
            self.answer("ReadGoogle", Ok(now(&tab)));
            read.push(tab);
        }
        read
    }
}

/// Council 9, 502 of seat 4 and 504 of seat 5. Mira has seen 900 in Costs, looks at other sheets, and
/// multiplies it on the last one. Bob has sorted Costs since. The server refuses the formula for its old
/// version, and the app reads again what Mira had seen before it tries once more.
#[test]
fn a_sheet_that_somebody_has_looked_at_is_never_left_out() {
    let tabs = ["Costs", "May", "June", "July", "August", "Plan"];
    for (value, is_same) in [("900", true), ("90", false)] {
        let mut app = App::looks_at(&tabs, 100, &[("B7", "900")]);
        app.sets("r1", "Plan", "A1", "=Costs!B7*5");
        app.passes(2_000);
        app.answer("EditGoogle", Ok(moved_google()));
        assert_eq!(app.waits_quietly(), 1);
        let read = app.reads_parts(|tab| {
            let value = if tab == "Costs" { value } else { "900" };
            part_of("r2", &tabs, tab, 100, &[("B7", value)])
        });
        // Only what counts for it, and Costs among that.
        assert!(
            read.starts_with(&["Plan".into(), "Costs".into()]),
            "{read:?}"
        );
        app.passes(1_000);
        assert_eq!(app.has("EditGoogle"), usize::from(is_same), "{value}");
        assert_eq!(app.doc().stop().is_none(), is_same, "{value}");
        assert_eq!(app.unsaved_cells(), 1);
    }
}

/// Bob has sorted Costs, and nothing of that is on the sheet that Mira looks at. It was read again since, so
/// her formula is for the newest version, and the server has no reason to refuse it.
#[test]
fn a_sheet_that_was_seen_in_an_older_version_is_looked_at_again() {
    let tabs = ["Costs", "Plan"];
    for (value, is_same) in [("900", true), ("90", false)] {
        let mut app = App::looks_at(&tabs, 100, &[("B7", "900")]);
        let now = |tab: &str| {
            let value = if tab == "Costs" { value } else { "900" };
            part_of("r2", &tabs, tab, 100, &[("B7", value)])
        };
        app.passes(60_000);
        app.answer("OpenGoogle", Ok(opened_google("spreadsheet", 2)));
        assert_eq!(app.reads_parts(now), ["Plan"]);
        // What is on this sheet needs nothing more.
        app.sets("r2", "Plan", "A1", "=B7*5");
        app.passes(2_000);
        assert_eq!(app.saves_cells().0, "r2");
        let mut app = App::looks_at(&tabs, 100, &[("B7", "900")]);
        app.passes(60_000);
        app.answer("OpenGoogle", Ok(opened_google("spreadsheet", 2)));
        app.reads_parts(now);
        app.sets("r2", "Plan", "A1", "=Costs!B7*5");
        app.passes(2_000);
        assert_eq!(app.waits_quietly(), 1);
        assert_eq!(app.reads_parts(now), ["Plan", "Costs"]);
        app.passes(1_000);
        assert_eq!(app.has("EditGoogle"), usize::from(is_same), "{value}");
        assert_eq!(app.doc().stop().is_none(), is_same, "{value}");
    }
}

/// The same behind another save, where the app itself looks before the formula leaves. It says which sheet
/// is another one, since Mira looks at another by now.
#[test]
fn what_waits_says_which_sheet_is_another_one() {
    let tabs = ["Costs", "May", "June", "July", "August", "Plan"];
    let now = |tab: &str| {
        let value = if tab == "Costs" { "90" } else { "900" };
        part_of("r2", &tabs, tab, 100, &[("B7", value), ("A1", "x")])
    };
    let mut app = App::looks_at(&tabs, 100, &[("B7", "900")]);
    app.sets("r1", "Plan", "A1", "x");
    app.passes(2_000);
    app.sets("r1", "Plan", "A2", "=Costs!B7*5");
    app.answer("EditGoogle", Ok(saved_google("r2+")));
    app.passes(2_000);
    app.reads_parts(now);
    app.passes(2_000);
    assert_eq!(app.has("EditGoogle"), 0);
    match app.doc().stop() {
        Some(Stop::Moved { why, .. }) => assert!(why.contains("“Costs”"), "{why}"),
        other => panic!("{other:?}"),
    }
}

/// A formula that doesn't say what it reads can mean any of the sheets, and so many aren't read again.
#[test]
fn somebody_is_asked_if_not_all_that_counts_can_be_compared() {
    let tabs = ["Costs", "May", "June", "July", "Plan"];
    for (formula, count, goes) in [
        ("=rent*5", 4, true),
        ("=rent*5", 5, false),
        ("=INDIRECT(B1)", 5, false),
        ("=SUM(B1:B9)", 5, true),
    ] {
        let tabs = &tabs[5 - count..];
        let mut app = App::looks_at(tabs, 100, &[RENT]);
        app.sets("r1", "Plan", "C1", formula);
        app.passes(2_000);
        app.answer("EditGoogle", Ok(moved_google()));
        app.reads_parts(|tab| part_of("r2", tabs, tab, 100, &[RENT]));
        app.passes(1_000);
        assert_eq!(
            app.has("EditGoogle"),
            usize::from(goes),
            "{formula} {count}"
        );
        assert_eq!(app.doc().stop().is_none(), goes, "{formula} {count}");
    }
}

/// Mira adds a row of her own, and what the app knew of the other sheets before that is gone. She has seen
/// them all the same.
#[test]
fn what_the_app_has_let_go_of_still_counts_as_seen() {
    let tabs = ["Costs", "Plan"];
    for looks_again in [false, true] {
        let mut app = App::looks_at(&tabs, 100, &[RENT]);
        let row = Edits::Workbook(vec![SheetEdit::InsertRows {
            sheet: "Plan".into(),
            rows: "50:50".into(),
        }]);
        app.with(|drive, now| drive.edit_doc(&id("plan"), "r1", None, row, now))
            .unwrap();
        app.passes(2_000);
        app.answer("EditGoogle", Ok(saved_google("r2+")));
        app.reads_parts(|tab| part_of("r2", &tabs, tab, 101, &[RENT]));
        if looks_again {
            for tab in tabs {
                app.call(|drive, now| drive.show_tab(&id("plan"), tab.into(), now));
                app.answer("ReadGoogle", Ok(part_of("r2", &tabs, tab, 101, &[RENT])));
            }
        }
        app.sets("r2", "Plan", "C1", "=Costs!A1");
        app.passes(2_000);
        app.answer("EditGoogle", Ok(moved_google()));
        app.reads_parts(|tab| part_of("r3", &tabs, tab, 101, &[RENT]));
        app.passes(1_000);
        assert_eq!(app.has("EditGoogle"), usize::from(looks_again));
        assert_eq!(app.doc().stop().is_none(), looks_again);
    }
}

/// Council 9, 501 and 505 of seat 4, and 502 of seat 5. The cells hold the same as before. A filter has
/// hidden one of them, or a formula gives something else because of a cell that isn't on screen.
#[test]
fn a_formula_waits_if_what_is_in_sight_or_what_it_shows_is_another() {
    let read = |revision: &str, gives: f64, is_hidden: bool| {
        let mut read = costs(revision, "Costs", 1_000, &[("A1", "=A800"), ("A2", "x")]);
        let holds = &mut read["content"]["holds"];
        holds["cells"][0]["cells"][0]["result"] =
            json!({"is": "known", "value": CellContent::Number(gives)});
        holds["sheets"][0]["rows"] = match is_hidden {
            true => json!([{"row": 2, "height": null, "hidden": true}]),
            // Somebody's letters can have made it higher, which says nothing.
            false => json!([{"row": 2, "height": 40., "hidden": false}]),
        };
        read
    };
    for (gives, is_hidden, goes) in [
        (900., false, true),
        (90., false, false),
        (900., true, false),
    ] {
        // Once it is refused at first, and once it waits behind another save.
        for waits in [false, true] {
            let mut app = App::online();
            app.call(|drive, now| drive.open_doc(&id("plan"), now));
            app.answer("OpenGoogle", Ok(opened_google("spreadsheet", 1)));
            app.answer("ReadGoogle", Ok(read("r1", 900., false)));
            let mut now = read("r2", gives, is_hidden);
            if waits {
                app.sets("r1", "Costs", "C1", "y");
                app.passes(2_000);
                let cells = now["content"]["holds"]["cells"][0]["cells"].as_array_mut();
                cells
                    .unwrap()
                    .push(json!({"at": "C1", "holds": holds("y")}));
            }
            app.sets("r1", "Costs", "B1", "=A1*5+SUBTOTAL(109,A1:A2)");
            app.passes(2_000);
            let answer = if waits {
                saved_google("r2+")
            } else {
                moved_google()
            };
            app.answer("EditGoogle", Ok(answer));
            app.passes(2_000);
            assert_eq!(app.waits_quietly(), 1);
            app.reads_parts(|_| now.clone());
            app.passes(1_000);
            let what = format!("{gives} {is_hidden} {waits}");
            assert_eq!(app.has("EditGoogle"), usize::from(goes), "{what}");
            assert_eq!(app.doc().stop().is_none(), goes, "{what}");
        }
    }
}

/// Council 9, 508 of seat 5. Mira types far down, where the name of the column isn't on screen. It comes
/// along with those cells, so the app sees that somebody has made minutes of the hours.
#[test]
fn a_formula_far_down_waits_if_its_column_is_called_something_else() {
    for (name, goes) in [("Hours", true), ("Minutes", false)] {
        let mut app = App::online();
        app.call(|drive, now| drive.open_doc(&id("plan"), now));
        app.answer("OpenGoogle", Ok(opened_google("spreadsheet", 1)));
        app.answer(
            "ReadGoogle",
            Ok(costs("r1", "Costs", 1_000, &[("B1", "Hours")])),
        );
        app.call(|drive, now| drive.show_cells(&id("plan"), (800, 0), (200, 5), now));
        let far = |revision: &str, name: &str| {
            let mut read = costs(revision, "Costs", 1_000, &[("A899", "June")]);
            let heads = json!({"sheet": 0, "cells": [{"at": "B1", "holds": holds(name)}]});
            let cells = read["content"]["holds"]["cells"].as_array_mut();
            cells.unwrap().push(heads);
            read
        };
        // Somebody has changed something else before that, so what was read first is an older version.
        app.answer("ReadGoogle", Ok(far("r2", "Hours")));
        app.sets("r2", "Costs", "B900", "=2+3");
        app.passes(2_000);
        app.answer("EditGoogle", Ok(moved_google()));
        assert_eq!(app.waits_quietly(), 1);
        assert_eq!(app.wanted_cells(), "A801:E1000");
        app.reads_parts(|_| far("r3", name));
        app.passes(1_000);
        assert_eq!(app.has("EditGoogle"), usize::from(goes), "{name}");
        assert_eq!(app.doc().stop().is_none(), goes, "{name}");
    }
}

/// Council 9, 509 of seat 5. A formula and another height of its row leave together, and Bob has given that
/// row his own height since Mira looked.
#[test]
fn a_formula_takes_no_height_of_a_row_along_that_nobody_has_seen() {
    let read = |revision: &str, row: u32, height: f64| {
        let mut read = costs(revision, "Costs", 100, &[RENT]);
        read["content"]["holds"]["sheets"][0]["rows"] =
            json!([{"row": row, "height": height, "hidden": false}]);
        read
    };
    // His row, and another one.
    for (row, goes) in [(2, false), (3, true)] {
        let mut app = App::open_costs();
        app.sets("r1", "Costs", "B2", "=A1");
        let high = Edits::Workbook(vec![SheetEdit::SetRowHeight {
            sheet: "Costs".into(),
            rows: "2:2".into(),
            height: Some(30.),
        }]);
        app.with(|drive, now| drive.edit_doc(&id("plan"), "r1", None, high, now))
            .unwrap();
        app.passes(2_000);
        app.answer("EditGoogle", Ok(moved_google()));
        assert_eq!(app.waits_quietly(), 2);
        app.reads_parts(|_| read("r2", row, 60.));
        app.passes(1_000);
        assert_eq!(app.has("EditGoogle"), usize::from(goes), "{row}");
        assert_eq!(app.doc().stop().is_none(), goes, "{row}");
    }
}

#[test]
fn what_waits_for_a_reading_is_kept_until_that_comes() {
    let mut app = three_formulas();
    app.answer("ReadGoogle", no(Code::Unavailable));
    assert_eq!(app.waits_quietly(), 2);
    assert!(matches!(app.doc().saving(), State::Waiting(_)));
    assert!(app.drive.unsaved_mark().is_some());
    app.passes(5_000);
    // The connection goes and comes back in the middle of it.
    app.cut();
    app.passes(5_000);
    assert_eq!(app.waits_quietly(), 2);
    app.welcome(2);
    app.passes(1_000);
    let now = costs("r2", "Costs", 100, &[RENT, ("B1", "=A1")]);
    app.answer("ReadGoogle", Ok(now));
    app.passes(1_000);
    assert_eq!(app.saves_cells().0, "r2");
}

/// Google says that somebody changed the spreadsheet, and nothing of it is on this screen.
#[test]
fn a_formula_that_google_refused_is_tried_again_only_so_often() {
    let mut app = App::open_costs();
    app.sets("r1", "Costs", "B1", "=A1");
    app.passes(2_000);
    let moved = json!({"is": "moved", "revision": null, "why": "Somebody was faster."});
    for round in 2..5 {
        app.answer("EditGoogle", Ok(moved.clone()));
        assert_eq!(app.waits_quietly(), 1);
        let revision = format!("r{round}");
        app.answer("ReadGoogle", Ok(costs(&revision, "Costs", 100, &[RENT])));
        app.passes(1_000);
        assert_eq!(app.saves_cells().0, revision);
    }
    app.answer("EditGoogle", Ok(moved));
    assert!(app.doc().stop().is_some() && app.unsaved_cells() == 1);
}

#[test]
fn what_waits_in_a_google_document_asks_only_if_others_have_written() {
    for (now, is_same) in [("blue tiles", true), ("blue red tiles", false)] {
        let mut app = App::online();
        app.open_doc("tiles");
        app.type_into_doc("tiles", "blue ");
        app.type_into_doc("blue tiles", "new ");
        let mut saved = saved_google("r2");
        saved["merged"] = json!(true);
        app.answer("EditGoogle", Ok(saved));
        assert!(app.doc().stop().is_none() && app.has("EditGoogle") == 0);
        assert_eq!(app.doc().saving(), State::Unsaved);
        let tab = json!({"id": "t1", "title": "Tab 1", "level": 0});
        app.answer("ReadGoogle", Ok(read_google("r2", &tab, &page(now))));
        app.passes(1_000);
        assert_eq!(app.has("EditGoogle"), usize::from(is_same), "{now}");
        assert_eq!(app.doc().stop().is_none(), is_same, "{now}");
        assert_eq!(app.doc().is_beside(), !is_same, "{now}");
        assert_eq!(typed(&app.doc().unsaved().unwrap()), "new ");
    }
}

/// A presentation with one box on each slide.
fn deck(revision: &str, texts: &[&str]) -> Value {
    let slide = |text: &&str| {
        let shape = json!({"id": 2, "name": "Title", "kind": "shape", "placeholder": "title",
            "geometry": null, "inherited": false, "grouped": false, "fill": null,
            "line": {"paint": null, "width": null}, "text": 0,
            "paragraphs": [{"text": text, "locked": [], "runs": [], "align": null, "level": 0,
                "list": null}]});
        json!({"hidden": false, "layout": null, "notes": true, "shapes": [shape]})
    };
    let slides: Vec<Value> = texts.iter().map(slide).collect();
    json!({"revision": revision, "canEdit": true, "tabs": [], "tab": "", "parts": 1,
        "content": {"kind": "deck", "holds": {"slides": slides}}})
}

impl App {
    /// Types in front of what stands on a slide that was read first.
    fn types_on_slide(&mut self, slide: usize, seen: &str, new: &str) {
        let edits = Edits::Deck(vec![SlideEdit::Type {
            slide,
            text: 0,
            paragraph: 0,
            seen: seen.into(),
            start: 0,
            end: 0,
            new: new.into(),
        }]);
        let typed = self.with(|drive, now| drive.edit_doc(&id("plan"), "r1", None, edits, now));
        typed.unwrap();
        self.passes(2_000);
    }
}

#[test]
fn what_waits_in_a_presentation_goes_on_only_if_google_proves_that_nobody_was_there() {
    // Also if it reads as it did: see below.
    for (now, is_proven) in [
        ("blue tiles", true),
        ("blue tiles", false),
        ("blue red tiles", false),
    ] {
        let mut app = App::online();
        app.call(|drive, now| drive.open_doc(&id("plan"), now));
        app.answer("OpenGoogle", Ok(opened_google("presentation", 1)));
        app.answer("ReadGoogle", Ok(deck("r1", &["tiles"])));
        app.types_on_slide(0, "tiles", "blue ");
        app.types_on_slide(0, "blue tiles", "new ");
        let mut saved = saved_google("r2");
        saved["merged"] = json!(!is_proven);
        app.answer("EditGoogle", Ok(saved));
        if !is_proven {
            app.answer("ReadGoogle", Ok(deck("r2", &[now])));
        }
        app.passes(2_000);
        assert_eq!(app.has("EditGoogle"), usize::from(is_proven), "{now}");
        assert_eq!(app.doc().stop().is_none(), is_proven, "{now}");
        assert_eq!(typed(&app.doc().unsaved().unwrap()), "new ");
    }
}

/// Council 9, 507 of seat 4 and 503 of seat 5. Two slides of a template have the same words in the same
/// places, and are for two customers. Bob swaps them while the title of the first slide is on its way, or
/// gives a box another colour of the theme. Neither is in what is read here.
#[test]
fn what_waits_in_a_presentation_never_goes_to_another_slide_that_looks_the_same() {
    let fill = Edits::Deck(vec![SlideEdit::StyleShape {
        slide: 1,
        shape: 2,
        fill: Some(aulora_api::documents::Paint::Solid {
            color: "ff0000".into(),
        }),
        line: None,
    }]);
    for paints in [false, true] {
        let mut app = App::online();
        app.call(|drive, now| drive.open_doc(&id("plan"), now));
        app.answer("OpenGoogle", Ok(opened_google("presentation", 1)));
        let slides = |title: &'static str| [title, "Pending", "Pending"];
        app.answer("ReadGoogle", Ok(deck("r1", &slides("Plan"))));
        app.types_on_slide(0, "Plan", "Our ");
        if paints {
            let fill = fill.clone();
            app.with(|drive, now| drive.edit_doc(&id("plan"), "r1", None, fill, now))
                .unwrap();
            app.passes(2_000);
        } else {
            app.types_on_slide(1, "Pending", "Not ");
        }
        let mut saved = saved_google("r2+");
        saved["merged"] = json!(true);
        app.answer("EditGoogle", Ok(saved));
        app.answer("ReadGoogle", Ok(deck("r3", &slides("Our Plan"))));
        app.passes(10_000);
        assert_eq!(app.has("EditGoogle"), 0, "{paints}");
        assert!(matches!(app.doc().stop(), Some(Stop::Read { .. })));
        assert!(app.doc().is_beside() && app.doc().unsaved().is_some());
    }
}

/// Council 9, 505 of seat 5. The words are the same, and lead to another heading.
#[test]
fn what_waits_in_a_document_asks_if_a_link_leads_elsewhere() {
    let tab = json!({"id": "t1", "title": "Tab 1", "level": 0});
    let linked = |text: &str, heading: &str| {
        let mut content = page(text);
        if let Content::Word(word) = &mut content
            && let Block::Paragraph(own) = &mut word.blocks[0]
        {
            let end = text.chars().count();
            own.links.push(aulora_api::documents::Link {
                start: end - 5,
                end,
                target: format!("#heading={heading}"),
            });
        }
        content
    };
    for (heading, is_same) in [("h.1", true), ("h.2", false)] {
        let mut app = App::online();
        app.call(|drive, now| drive.open_doc(&id("plan"), now));
        app.answer("OpenGoogle", Ok(opened_google("document", 1)));
        let first = linked("see tiles", "h.1");
        app.answer("ReadGoogle", Ok(read_google("r1", &tab, &first)));
        app.type_into_doc("see tiles", "to ");
        // This would take the link away.
        let over = Edits::Word(vec![WordEdit::Type {
            paragraph: 0,
            seen: "to see tiles".into(),
            start: 7,
            end: 12,
            new: "boats".into(),
        }]);
        app.with(|drive, now| drive.edit_doc(&id("plan"), "r1", Some("t1"), over, now))
            .unwrap();
        let mut saved = saved_google("r2+");
        saved["merged"] = json!(true);
        app.answer("EditGoogle", Ok(saved));
        let now = linked("to see tiles", heading);
        app.answer("ReadGoogle", Ok(read_google("r3", &tab, &now)));
        app.passes(2_000);
        assert_eq!(app.has("EditGoogle"), usize::from(is_same), "{heading}");
        assert_eq!(app.doc().stop().is_none(), is_same, "{heading}");
    }
}

#[test]
fn what_someone_typed_into_a_google_document_is_offered_when_access_ends() {
    let mut app = App::online();
    app.open_doc("tiles");
    app.type_into_doc("tiles", "blue ");
    app.answer("EditGoogle", no(Code::NotFound));
    // That can also mean that they may only read it, so nothing goes before that is certain.
    assert!(app.rescued().is_empty());
    app.answer("OpenGoogle", no(Code::NotFound));
    assert_eq!(app.rescued(), ["blue "]);
    assert!(app.doc().fresh().is_gone() && app.doc().content().is_none());
}

#[test]
fn a_google_document_is_shown_as_a_whole_beside_what_can_be_changed() {
    let mut app = App::online();
    app.open_doc("tiles");
    let all = |modified: i64, text: &str| {
        Ok(json!({"modifiedAt": modified, "parts": 1, "content": page(text)}))
    };
    app.call(|drive, now| drive.show_all(&id("plan"), now));
    app.call(|drive, now| drive.show_all(&id("plan"), now));
    assert_eq!(app.has("ViewGoogle"), 1, "Google writes one at a time");
    assert_eq!(app.doc().overview_state(), (true, None));
    app.answer("ViewGoogle", all(1, "all tabs"));
    let shown = |app: &App| app.doc().overview().and_then(|all| all.content().cloned());
    assert_eq!(shown(&app), Some(page("all tabs")));
    assert_eq!(app.doc().content(), Some(&page("tiles")));
    assert!(!app.doc().is_overview_old());

    // Somebody writes in it, and that is said.
    app.passes(60_000);
    app.answer("OpenGoogle", Ok(opened_google("document", 2)));
    assert!(app.doc().is_overview_old());
    app.call(|drive, now| drive.show_all(&id("plan"), now));
    // The old one stays until the new one is here, also if that never comes.
    app.answer("ViewGoogle", no(Code::Unavailable));
    let (reads, problem) = app.doc().overview_state();
    assert!(!reads && problem.is_some());
    assert_eq!(shown(&app), Some(page("all tabs")));
    app.call(|drive, now| drive.show_all(&id("plan"), now));
    app.answer("ViewGoogle", all(2, "all new tabs"));
    assert_eq!(shown(&app), Some(page("all new tabs")));
    assert!(!app.doc().is_overview_old());

    // Whoever loses the document loses this too, and nothing comes behind it.
    app.call(|drive, now| drive.show_all(&id("plan"), now));
    app.passes(60_000);
    app.answer("OpenGoogle", no(Code::NotFound));
    app.answer("ViewGoogle", all(2, "all new tabs"));
    assert!(app.doc().overview().is_none());
}

#[test]
fn an_answer_from_before_a_document_was_closed_is_no_part_of_it() {
    let mut app = App::online();
    let open = |app: &mut App| {
        app.call(|drive, now| drive.open_doc(&id("plan"), now));
        app.answer("OpenGoogle", Ok(opened_google("document", 1)));
    };
    let part = |text: &str| {
        let tab = json!({"id": "t1", "title": "Tab 1", "level": 0});
        let mut part = read_google("r1", &tab, &page(text));
        part["parts"] = json!(2);
        Ok(part)
    };
    open(&mut app);
    app.call(|drive, now| drive.close_doc(&id("plan"), now));
    open(&mut app);
    assert_eq!(app.has("ReadGoogle"), 2);
    // The first of them is the old one. It is no first part, so nothing is asked for behind it.
    app.answer("ReadGoogle", part("old"));
    assert_eq!(app.has("ReadGoogle"), 1);
    assert_eq!(app.doc().content(), None);
    app.answer("ReadGoogle", part("new"));
    assert_eq!(app.doc().content(), Some(&page("new")));
}

#[test]
fn an_edit_goes_into_the_tab_that_somebody_had_on_screen() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_doc(&id("plan"), now));
    app.answer("OpenGoogle", Ok(opened_google("document", 1)));
    let tabs =
        json!([{"id": "t1", "title": "One", "level": 0}, {"id": "t2", "title": "Two", "level": 0}]);
    let read = |tab: &str| {
        json!({"revision": "r1", "canEdit": true, "tabs": tabs, "tab": tab, "parts": 1,
            "content": page("tiles")})
    };
    app.answer("ReadGoogle", Ok(read("t1")));
    // Another view of it goes on to the other tab, where the same words stand.
    app.call(|drive, now| drive.show_tab(&id("plan"), "t2".into(), now));
    app.answer("ReadGoogle", Ok(read("t2")));
    app.type_into_doc("tiles", "blue ");
    let tab = app.wants.iter().find_map(|want| match want {
        Want::Send { order, .. } => match &**order {
            Order::EditGoogle(edit) => Some(edit.change.clone()),
            _ => None,
        },
        _ => None,
    });
    match tab.unwrap() {
        aulora_api::files::GoogleChange::Edit { tab, .. } => assert_eq!(tab.as_deref(), Some("t1")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_was_typed_stands_beside_how_the_document_reads_since_then() {
    let tab = json!({"id": "t1", "title": "Tab 1", "level": 0});
    let other = json!({"id": "t2", "title": "Tab 2", "level": 0});
    let read = |revision: &str, text: &str| Ok(read_google(revision, &tab, &page(text)));
    let mut app = App::online();
    app.open_doc("tiles");
    app.type_into_doc("tiles", "blue ");
    assert!(!app.doc().is_beside());
    let moved = json!({"is": "moved", "revision": "r2", "why": "Somebody else was faster."});
    app.answer("EditGoogle", Ok(moved.clone()));
    // What is on screen is from before that, so it says nothing about the others.
    assert!(app.doc().stop().is_some() && app.doc().is_whole());
    assert!(!app.doc().is_beside());
    // This time nobody answers, but the next look at it does.
    app.answer("ReadGoogle", no(Code::Unavailable));
    assert!(!app.doc().is_beside());
    app.passes(60_000);
    app.answer("OpenGoogle", Ok(opened_google("document", 2)));
    app.answer("ReadGoogle", read("r2", "red tiles"));
    assert!(app.doc().is_beside());

    // Others go on while somebody chooses, and it stays the newest one.
    app.passes(60_000);
    app.answer("OpenGoogle", Ok(opened_google("document", 3)));
    app.answer("ReadGoogle", read("r3", "green tiles"));
    assert!(app.doc().is_beside() && app.doc().unsaved().is_some());

    // Another tab says nothing about this one.
    app.call(|drive, now| drive.show_tab(&id("plan"), "t2".into(), now));
    app.answer(
        "ReadGoogle",
        Ok(read_google("r3", &other, &page("green tiles"))),
    );
    assert!(app.doc().is_whole() && !app.doc().is_beside());
    app.call(|drive, now| drive.show_tab(&id("plan"), "t1".into(), now));
    app.answer("ReadGoogle", read("r3", "green tiles"));
    assert!(app.doc().is_beside());

    // What they chose leaves for that version, and for no older one.
    let edits = Edits::Word(vec![WordEdit::Type {
        paragraph: 0,
        seen: "green tiles".into(),
        start: 0,
        end: 5,
        new: "blue".into(),
    }]);
    let chosen = edits.clone();
    app.call(|drive, now| drive.go_on_doc(&id("plan"), Some(chosen), now));
    app.passes(1_000);
    assert!(app.doc().stop().is_none() && !app.doc().is_beside());
    let sent = app.wants.iter().find_map(|want| match want {
        Want::Send { order, .. } => match &**order {
            Order::EditGoogle(edit) => Some(edit.clone()),
            _ => None,
        },
        _ => None,
    });
    let sent = serde_json::to_value(sent.expect("it leaves")).unwrap();
    assert_eq!(sent["revision"], json!("r3"), "{sent}");
    // Somebody was faster once more, and nothing of it is lost.
    app.answer("EditGoogle", Ok(moved));
    assert_eq!(app.doc().unsaved(), Some(edits));
}

#[test]
fn what_google_never_answered_and_what_others_wrote_waits_over_a_restart() {
    let unsure = json!({"is": "unsure", "revision": "r2"});
    let review = json!({"is": "saved", "revision": "r2", "merged": true, "checked": true,
        "review": [{"yours": "blue tiles", "at": null, "now": "red tiles"}]});
    for (answer, unsaved) in [(unsure, true), (review, false)] {
        let mut app = App::online();
        app.open_doc("tiles");
        app.type_into_doc("tiles", "blue ");
        app.call(|drive, now| drive.close_doc(&id("plan"), now));
        app.answer("EditGoogle", Ok(answer));
        // Nobody looks at it, so they are told.
        assert!(app.says.iter().any(|say| matches!(say, Say::Tell(_))));
        let mut app = app.restart();
        app.welcome(2);
        app.passes(10_000);
        assert_eq!(app.has("EditGoogle"), 0, "nothing is sent again by itself");
        let doc = app.doc();
        assert!(doc.stop().is_some());
        assert_eq!(doc.unsaved().is_some(), unsaved);
    }
}

// What is written down before anything leaves.

fn edit_a(app: &mut App, words: &str) {
    app.with(|drive, now| drive.edit(&id("a"), typed_word(words), now))
        .unwrap();
}

#[test]
fn nothing_leaves_before_the_device_has_it() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    app.slow = true;
    edit_a(&mut app, "blue ");
    let place = FilePlace::Private;
    app.with(|drive, now| drive.new_file("b.txt", Format::Text, &place, &[], now));
    let files = vec![(source("c.txt", 3), String::new())];
    app.with(|drive, now| drive.upload(None, files, &place, &[], now));
    let to = To::Folder("/home/mira".into());
    app.with(|drive, now| drive.load(&[id("a")], None, &to, now))
        .unwrap();
    app.passes(5_000);
    let left = |app: &App| {
        let kinds = ["Edit", "New", "Start", "reserve"];
        kinds.map(|kind| app.has(kind))
    };
    assert_eq!(left(&app), [0; 4]);
    app.catch_up();
    assert_eq!(left(&app), [1; 4]);
    // The app ends now, and the server has done all of it.
    let of = |app: &App| {
        let found = app.wants.iter().find_map(|want| match want {
            Want::Send { order, .. } => match &**order {
                Order::Edit(edit) => Some(edit.once.save.clone()),
                _ => None,
            },
            _ => None,
        });
        found.unwrap()
    };
    let first = of(&app);
    let mut app = app.restart();
    app.welcome(2);
    app.passes(5_000);
    assert_eq!(of(&app), first, "so it does nothing twice");
}

/// Somebody types while the device still writes what they typed before, and quits.
#[test]
fn the_newest_words_are_in_what_the_app_waits_for_before_it_ends() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    app.cut();
    assert!(!app.drive.is_writing());
    app.slow = true;
    edit_a(&mut app, "blue ");
    edit_a(&mut app, "dark ");
    // The list of the files with unsaved words has a slot of its own, and is written too.
    let drafts = |app: &App| {
        let is_draft =
            |job: &&Job| matches!(&job.0, Work::Save { slot, .. } if slot.name == "drive/edits");
        app.jobs.iter().filter(is_draft).count()
    };
    assert_eq!(drafts(&app), 1, "one at a time");
    assert!(app.drive.is_writing());
    app.call(Drive::rest);
    assert_eq!(drafts(&app), 2, "the newest words go behind the first");
    // What the store has by now is all that the next run finds.
    let all: Vec<Job> = app.jobs.drain(..).collect();
    let App {
        mut store,
        mut keeper,
        ..
    } = app;
    for job in all {
        keeper.run(&mut store, job);
    }
    let app = App::on(store);
    let words = typed(&app.sheet("a").unsaved().unwrap());
    assert!(
        words.contains("blue ") && words.contains("dark "),
        "{words}"
    );
}

#[test]
fn a_disk_that_is_full_is_seen_and_nothing_is_lost() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    app.full = true;
    edit_a(&mut app, "blue ");
    app.passes(5_000);
    assert_eq!(app.has("Edit"), 0);
    assert!(app.drive.is_unkept() && app.says.contains(&Say::Unkept));
    assert!(app.sheet("a").unsaved().is_some());
    app.full = false;
    app.passes(60_000);
    assert!(!app.drive.is_unkept());
    assert_eq!(app.has("Edit"), 1);
}

#[test]
fn a_long_draft_and_a_large_folder_are_there_after_a_restart() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    app.cut();
    edit_a(&mut app, "first ");
    let long = "ä".repeat(1024 * 1024);
    edit_a(&mut app, &long);
    let one = |at: usize| (source(&format!("{at}.txt"), 3), "Trip".to_owned());
    let files = (0..2_000).map(one).collect();
    let folder = Some("Trip".to_owned());
    let people = ["theo", "vera", "sam"].map(|name| aulora_api::files::Person {
        user: id(name),
        edit: true,
    });
    app.with(|drive, now| drive.upload(folder, files, &FilePlace::Private, &people, now));
    app.passes(2_000);
    let app = app.restart();
    assert_eq!(app.drive.uploads().len(), 2_000);
    let words = typed(&app.sheet("a").unsaved().unwrap());
    assert!(words.starts_with("first ") && words.ends_with(&long));
}

#[test]
fn something_new_does_not_take_the_place_of_what_was_on_its_way() {
    let mut app = App::online();
    let place = FilePlace::Private;
    let add = |app: &mut App, name: &str| {
        let files = vec![(source(name, 3), String::new())];
        app.with(|drive, now| drive.upload(None, files, &place, &[], now));
    };
    add(&mut app, "old.txt");
    let mut app = app.restart();
    // As fast as anybody can be, with the same numbers as before.
    let can = Can {
        edit: true,
        pdf: Pdf::Server,
    };
    let (drive, first) = Drive::new(id("mira"), can, chance());
    (app.drive, app.slow) = (drive, true);
    app.take(first);
    for name in ["new.txt", "newer.txt", "newest.txt"] {
        add(&mut app, name);
    }
    app.catch_up();
    let names = |app: &App| {
        let mut all: Vec<_> = app.drive.uploads().into_iter().map(|it| it.name).collect();
        all.sort();
        all
    };
    let all = ["new.txt", "newer.txt", "newest.txt", "old.txt"];
    assert_eq!(names(&app), all);
    let app = app.restart();
    assert_eq!(names(&app), all);
}

#[test]
fn two_versions_of_a_file_never_become_one_upload() {
    let mut app = App::online();
    let files = vec![(source("walk.txt", 2 * PART), String::new())];
    app.with(|drive, now| drive.upload(None, files, &FilePlace::Private, &[], now));
    app.done(
        "Start",
        Ok(json!({"id": "u1", "partSize": PART, "parts": 2})),
    );
    send_part(&mut app);
    send_part(&mut app);
    app.done("Finish", Ok(Value::Null));
    // Another file with the same length and time stands there now.
    assert_eq!(read_again(&mut app, 8), 1);
    let going = app.drive.uploads().remove(0);
    assert!(matches!(going.stage, Stage::Failed(_)), "{going:?}");
    assert_eq!(app.has("Create"), 0);
}

#[test]
fn a_new_version_is_made_of_the_one_that_somebody_saw() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    let page = |revision| json!({"files": [file("a", revision)], "next": null});
    app.snapshot("files:user:mira", page(1));
    // While they choose the file, somebody else saves.
    app.snapshot("files:user:mira", page(2));
    app.with(|drive, now| drive.replace(&id("a"), 1, source("a.txt", 3), now))
        .unwrap();
    app.done(
        "Start",
        Ok(json!({"id": "u1", "partSize": PART, "parts": 1})),
    );
    send_part(&mut app);
    app.done("Finish", Ok(Value::Null));
    read_again(&mut app, 7);
    let base = app.wants.iter().find_map(|want| match want {
        Want::Send { order, .. } => match &**order {
            Order::Save(save) => Some(save.base),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(base, Some(1), "so the two wait for a decision");
}

#[test]
fn a_new_version_can_be_anything_that_is_not_certainly_another_kind() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    let of = |name: &str, format: &str| {
        let mut file = file(name, 1);
        file["format"] = json!(format);
        file
    };
    // A newer server knows a format that this app doesn't.
    let files = [
        of("lake", "film"),
        of("tool", "other"),
        of("odd", "hologram"),
    ];
    app.snapshot("files:user:mira", json!({"files": files, "next": null}));
    assert_eq!(
        app.names(&Shelf::Mine).len(),
        3,
        "the list is there as a whole"
    );
    let mut replace = |file: &str, name: &str| {
        app.with(|drive, now| drive.replace(&id(file), 1, source(name, 3), now))
            .is_ok()
    };
    assert!(replace("lake", "Lake.mov") && replace("tool", "Tool.exe"));
    assert!(replace("odd", "Plan.pdf") && !replace("lake", "Plan.pdf"));
}

#[test]
fn a_player_gets_the_parts_that_it_wants_and_says_when_it_has_all() {
    let mut app = App::online();
    let mut film = file("a", 1);
    film["format"] = json!("film");
    film["size"] = json!(2 * PART + 5);
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    app.snapshot("files:user:mira", json!({"files": [film], "next": null}));
    app.with(|drive, now| drive.load(&[id("a")], None, &To::View(7), now))
        .unwrap();
    app.answer("Content", Ok(json!("/v2/files/content/t")));
    let next = |app: &mut App| {
        let is_part = |want: &Want| matches!(want, Want::Write(_));
        let Want::Write(part) = app.next(is_part) else {
            unreachable!()
        };
        assert_eq!(part.to, To::View(7));
        part
    };
    assert_eq!(fetch(&mut app), 0..PART);
    let first = next(&mut app);
    // What describes this film stands at its end.
    app.call(|drive, now| drive.wrote_and_wants(first.load, 2 * PART, now));
    assert_eq!(fetch(&mut app), 2 * PART..2 * PART + 5);
    let end = next(&mut app);
    // The one in the middle is still missing, and nobody may take it for whole.
    assert_eq!((end.from, end.is_last), (2 * PART, false));
    assert!(!app.drive.loads()[0].done);
    // The address has ended meanwhile, and the same part comes again.
    app.passes(5 * 60 * 1_000);
    app.call(|drive, now| drive.wrote_and_wants(first.load, PART, now));
    app.answer("Content", Ok(json!("/v2/files/content/u")));
    assert_eq!(fetch(&mut app), PART..2 * PART);
    let middle = next(&mut app);
    assert_eq!((middle.from, middle.is_last), (PART, false));
    app.call(|drive, now| drive.cancel(first.load, now));
    assert!(app.drive.loads().is_empty() && app.has("fetch") == 0);
}

/// Council 9, 506 of seat 4. All of a file is there, and the disk can't give it its name. The app tells
/// people to rename it, so it stays until they take the download away themselves.
#[test]
fn a_whole_file_without_its_name_stays_until_somebody_removes_it() {
    const WHY: &str = "All of it is there as “a.part”.";
    let whole = |at_once: bool| {
        let mut app = App::online();
        app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
        app.snapshot(
            "files:user:mira",
            json!({"files": [file("a", 1)], "next": null}),
        );
        let to = To::Folder("/home/mira".into());
        app.with(|drive, now| drive.load(&[id("a")], None, &to, now))
            .unwrap();
        let load = reserve(&mut app, "a.part");
        app.answer("Content", Ok(json!("/content/a")));
        fetch(&mut app);
        assert!(matches!(
            app.next(|want| matches!(want, Want::Write(_))),
            Want::Write(Part { is_last: true, .. })
        ));
        if at_once {
            app.call(|drive, now| drive.not_named(load, WHY.into(), now));
        } else {
            let why = Err("The disk is full.".to_owned());
            app.call(|drive, now| drive.wrote_part(load, why, now));
        }
        (app, load)
    };
    // Anything else that went wrong leaves nothing behind.
    let (app, _) = whole(false);
    assert_eq!((app.has("drop"), app.drive.loads().len()), (1, 1));

    let (mut app, load) = whole(true);
    let failed = app.drive.loads().remove(0).failed;
    assert_eq!((failed.as_deref(), app.has("drop")), (Some(WHY), 0));
    // Also after a restart, and when the list of what is over is cleared.
    app.passes(2_000);
    let mut app = app.restart();
    app.welcome(2);
    assert_eq!((app.has("look"), app.has("drop")), (1, 0));
    app.call(|drive, now| drive.there(load, Some(0), now));
    assert_eq!(app.drive.loads().remove(0).failed.as_deref(), Some(WHY));
    app.call(|drive, now| drive.clear(now));
    assert_eq!((app.drive.loads().len(), app.has("drop")), (0, 0));

    // Whoever takes it away has read that it goes.
    let (mut app, load) = whole(true);
    app.call(|drive, now| drive.cancel(load, now));
    assert_eq!((app.drive.loads().len(), app.has("drop")), (0, 1));

    // The next try goes on with the same file. Its last part is written again, and it gets its name.
    let (mut app, load) = whole(true);
    app.call(|drive, now| drive.load_again(load, now));
    assert_eq!((app.has("reserve"), app.has("drop")), (0, 0));
    fetch(&mut app);
    assert_eq!(write(&mut app).place.as_deref(), Some("a.part"));
    assert!(app.drive.loads().remove(0).done);

    // Somebody has renamed it before that. Then there is nothing to go on with, and nothing to delete.
    let (mut app, load) = whole(true);
    app.call(|drive, now| drive.load_again(load, now));
    fetch(&mut app);
    app.next(|want| matches!(want, Want::Write(_)));
    let gone = Err("It isn’t there.".to_owned());
    app.call(|drive, now| drive.wrote_part(load, gone, now));
    app.call(|drive, now| drive.load_again(load, now));
    assert_eq!((app.has("reserve"), app.has("drop")), (1, 0));
}

#[test]
fn two_downloads_of_one_name_never_write_into_one_file() {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    let mut large = file("a", 1);
    large["size"] = json!(PART + 5);
    app.snapshot("files:user:mira", json!({"files": [large], "next": null}));
    let to = To::Folder("/home/mira".into());
    let mut places = vec![];
    for place in ["one.part", "two.part"] {
        app.with(|drive, now| drive.load(&[id("a")], None, &to, now))
            .unwrap();
        places.push((reserve(&mut app, place), place.to_owned()));
    }
    let mut app = app.restart();
    let looks = app.wants.iter().filter_map(|want| match want {
        Want::Look { load, there } => Some((*load, there.place.clone())),
        _ => None,
    });
    let mut looks: Vec<_> = looks.collect();
    looks.sort();
    assert_eq!(looks, places);
    // Giving one up takes only its own.
    let (first, _) = places[0];
    app.call(|drive, now| drive.cancel(first, now));
    let dropped: Vec<_> = app
        .wants
        .iter()
        .filter_map(|want| match want {
            Want::Drop(there) => Some(there.place.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(dropped, ["one.part"]);
}

#[test]
fn whoever_may_only_read_from_now_on_keeps_what_they_typed() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    edit_a(&mut app, "blue ");
    app.passes(2_000);
    app.call(|drive, now| drive.close_file(&id("a"), now));
    app.answer("Edit", no(Code::NotFound));
    assert!(app.rescued().is_empty());
    let mut read_only = file("a", 1);
    (read_only["canEdit"], read_only["canManage"]) = (json!(false), json!(false));
    app.answer("Open", Ok(opened(read_only)));
    let stop = app.sheet("a").stop();
    assert!(matches!(stop, Some(Stop::Refused(why)) if why.contains("still read")));
    // Also after a restart, with the copy for reading offline.
    let mut app = app.restart();
    app.call(|drive, now| drive.open_file(&id("a"), now));
    assert_eq!(typed(&app.sheet("a").unsaved().unwrap()), "blue ");
    assert_eq!(app.text("a"), "tiles");
}

#[test]
fn words_of_a_file_that_nobody_has_open_wait_until_somebody_takes_them() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    app.cut();
    edit_a(&mut app, "my words");
    let mut app = app.restart();
    app.welcome(2);
    app.passes(2_000);
    app.answer("Edit", no(Code::NotFound));
    app.answer("Open", no(Code::NotFound));
    let kept: Vec<_> = app
        .drive
        .rescued()
        .iter()
        .map(|it| it.text.clone())
        .collect();
    assert_eq!(kept, ["my words"]);
    // Whoever ends the app now is asked first.
    assert!(app.drive.has_changes());
    app.call(|drive, now| drive.take_rescued(&id("a"), now));
    assert!(app.drive.rescued().is_empty() && !app.drive.has_changes());
}

// What goes with the account.

#[test]
fn what_the_server_does_not_have_is_found_without_opening_anything() {
    let found = |app: &App| has_unsaved(&app.store).unwrap();
    let mut app = App::online();
    app.open("a", 1, "tiles");
    let to = To::Folder("/home/mira".into());
    app.with(|drive, now| drive.load(&[id("a")], None, &to, now))
        .unwrap();
    app.passes(2_000);
    assert!(!found(&app), "a download is no loss");
    app.cut();
    edit_a(&mut app, "blue ");
    assert!(found(&app));
    // Too long for one record.
    edit_a(&mut app, &"ä".repeat(1024 * 1024));
    let mut app = app.restart();
    assert!(found(&app));
    app.welcome(2);
    app.passes(5_000);
    let saved = json!({"revision": 2, "head": 2, "conflict": null, "fork": null});
    let saved = json!({"is": "saved", "saved": saved, "merged": false, "staleCharts": false});
    app.answer("Edit", Ok(saved));
    app.passes(2_000);
    assert!(!found(&app));

    app.open_doc("tiles");
    app.cut();
    app.type_into_doc("tiles", "blue ");
    assert!(found(&app));

    let mut app = App::online();
    app.cut();
    let place = FilePlace::Private;
    let files = vec![(source("c.txt", 3), String::new())];
    app.with(|drive, now| drive.upload(None, files, &place, &[], now));
    assert!(found(&app));
    let number = app.drive.uploads()[0].number;
    app.call(|drive, now| drive.cancel(number, now));
    app.passes(2_000);
    assert!(!found(&app));

    let mut app = App::online();
    app.cut();
    app.with(|drive, now| drive.new_file("b.txt", Format::Text, &place, &[], now));
    assert!(found(&app));
}

#[test]
fn what_cannot_be_read_is_not_taken_for_nothing() {
    let mut damaged = store();
    let kept = damaged.save_draft("drive:work", "7", 0, "{").unwrap();
    assert!(matches!(kept, DraftSave::Saved(_)));
    assert!(has_unsaved(&damaged).is_err());
    let mut damaged = store();
    let kept = damaged.save_draft("user:mira", "drive/waiting", 0, "{");
    assert!(matches!(kept.unwrap(), DraftSave::Saved(_)));
    assert!(has_unsaved(&damaged).is_err());
}

#[test]
fn whoever_goes_on_working_gets_another_mark() {
    let mut app = App::online();
    app.open("a", 1, "tiles");
    assert_eq!(app.drive.unsaved_mark(), None);
    let mut seen = vec![];
    let mut is_new = |app: &App| {
        let mark = app.drive.unsaved_mark();
        assert!(mark.is_some() && !seen.contains(&mark));
        seen.push(mark);
    };
    edit_a(&mut app, "blue ");
    is_new(&app);
    edit_a(&mut app, "light ");
    is_new(&app);
    app.passes(2_000);
    let saved = json!({"revision": 2, "head": 2, "conflict": null, "fork": null});
    let saved = json!({"is": "saved", "saved": saved, "merged": false, "staleCharts": false});
    app.answer("Edit", Ok(saved));
    assert_eq!(app.drive.unsaved_mark(), None);
    // As the first time, and still another one.
    edit_a(&mut app, "blue ");
    is_new(&app);
    let place = FilePlace::Private;
    let files = vec![(source("c.txt", 3), String::new())];
    app.with(|drive, now| drive.upload(None, files, &place, &[], now));
    is_new(&app);
}

/// A list, a file in it and a Google document are on screen, and access to all of them has ended.
fn all_lost(shelf: &Shelf) -> App {
    let mut app = App::online();
    app.call(|drive, now| drive.open_list(shelf, now));
    let page = json!({"files": [file("a", 1)], "next": null});
    app.snapshot("files:channel:trail", page);
    app.open("a", 1, "tiles");
    app.open_doc("tiles");
    app.type_into_doc("tiles", "blue ");
    app.answer("EditGoogle", no(Code::NotFound));
    app.close_stream("files:channel:trail");
    app.close_stream("file:a");
    app.answer("OpenGoogle", no(Code::NotFound));
    assert_eq!(lost(&app, shelf), [true; 3]);
    app
}

fn lost(app: &App, shelf: &Shelf) -> [bool; 3] {
    let list = app.drive.list(shelf).unwrap().fresh().is_gone();
    let file = app.sheet("a").fresh().is_gone();
    [list, file, app.doc().fresh().is_gone()]
}

/// How often the server was asked about each of the three.
fn asks(app: &App) -> [usize; 3] {
    ["List", "Open", "OpenGoogle"].map(|kind| app.has(kind))
}

#[test]
fn what_is_on_screen_is_back_when_the_access_is() {
    let shelf = Shelf::Channel(id("trail"));
    let mut app = all_lost(&shelf);
    // Nobody says that it is back, so the app asks, and each time a little later.
    app.passes(4_000);
    assert_eq!(asks(&app), [0; 3]);
    app.passes(1_000);
    assert_eq!(asks(&app), [1; 3]);
    let refuse = |app: &mut App| {
        for kind in ["List", "Open", "OpenGoogle"] {
            app.answer(kind, no(Code::NotFound));
        }
    };
    refuse(&mut app);
    app.passes(9_000);
    assert_eq!(asks(&app), [0; 3]);
    app.passes(1_000);
    assert_eq!(asks(&app), [1; 3]);
    refuse(&mut app);
    // The list of channels is another now, which is a reason to ask at once.
    let trail = aulora_account::fixtures::channel("trail", "text", 0);
    let trail = serde_json::from_value(trail).unwrap();
    app.call(|drive, now| drive.channels(&[trail], now));
    assert_eq!(asks(&app), [1; 3]);
    // Until the server has said yes, nothing of it is shown.
    assert_eq!(lost(&app, &shelf), [true; 3]);
    assert!(app.names(&shelf).is_empty() && app.sheet("a").content().is_none());

    let follows = |app: &App| {
        let streams = ["follow files:channel:trail", "follow file:a"];
        streams.map(|kind| app.has(kind))
    };
    let before = follows(&app);
    let first = json!({"files": [file("a", 2)], "next": null});
    app.answer("List", Ok(first));
    app.answer("Open", Ok(opened(file("a", 2))));
    app.answer("OpenGoogle", Ok(opened_google("document", 2)));
    assert_eq!(lost(&app, &shelf), [false; 3]);
    assert_eq!(app.names(&shelf), ["a"]);
    // They hear again of what others do.
    assert_eq!(follows(&app), before.map(|count| count + 1));
    app.answer("Open", Ok(opened(file("a", 2))));
    app.answer("View", Ok(part(2, 1, "newer tiles")));
    assert_eq!(app.text("a"), "newer tiles");
    assert!(app.sheet("a").shown().unwrap().edit);
    app.answer("OpenGoogle", Ok(opened_google("document", 2)));
    let tab = json!({"id": "t1", "title": "Tab 1", "level": 0});
    let content = read_google("r3", &tab, &page("newer tiles"));
    app.answer("ReadGoogle", Ok(content));
    assert!(app.doc().is_whole());
    // Nobody asks for it any more.
    app.passes(50_000);
    assert_eq!(asks(&app)[..2], [0; 2]);
}

#[test]
fn nobody_asks_for_what_is_not_on_screen_any_more() {
    let shelf = Shelf::Channel(id("trail"));
    let mut app = all_lost(&shelf);
    app.call(|drive, now| drive.close_list(&shelf, now));
    app.call(|drive, now| drive.close_file(&id("a"), now));
    app.call(|drive, now| drive.close_doc(&id("plan"), now));
    app.passes(1_000_000);
    assert_eq!(asks(&app), [0; 3]);
    // Without a connection nobody asks either, and with the next one at once.
    let mut app = all_lost(&shelf);
    app.cut();
    app.passes(1_000_000);
    assert_eq!(asks(&app), [0; 3]);
    app.welcome(2);
    assert_eq!(asks(&app), [1; 3]);
}

/// Only a finished look that found nothing says that something isn't on this device.
#[test]
fn the_device_says_when_it_has_looked() {
    let mut app = App::beginning(store());
    app.call(|drive, now| drive.open_list(&Shelf::Mine, now));
    app.call(|drive, now| drive.open_list(&Shelf::Deleted, now));
    app.call(|drive, now| drive.open_file(&id("a"), now));
    let is_reading = |app: &App, shelf: &Shelf| app.drive.list(shelf).unwrap().is_reading();
    assert!(is_reading(&app, &Shelf::Mine) && app.sheet("a").is_reading());
    // The device never keeps what was deleted.
    assert!(!is_reading(&app, &Shelf::Deleted));
    app.says.clear();
    app.slow = false;
    app.catch_up();
    assert!(!is_reading(&app, &Shelf::Mine) && !app.sheet("a").is_reading());
    assert_eq!(*app.sheet("a").fresh(), Fresh::Loading);
    for say in [Say::List(Shelf::Mine), Say::File(id("a"))] {
        assert!(app.says.contains(&say), "{say:?}");
    }
}
