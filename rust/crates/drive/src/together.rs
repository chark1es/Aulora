//! From a view to the server and back, through real accounts and their connection.

use aulora_account::{Accounts, Chance, Do, Event, Kept, Now as Clock, Saved, Told};
use aulora_api::{Code, Failure, Server, files::Shelf, identity::Device};
use aulora_api_client::{Link, News, Origin, Reply, Secret};
use aulora_client_files::viewer::{Can, Pdf};
use aulora_storage::Store;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::{
    tests::{file, id, opened, part, store},
    *,
};

fn chance() -> Chance {
    static LAST: AtomicU64 = AtomicU64::new(1 << 32);
    Chance {
        unit: || 1.,
        bytes: || {
            let mut bytes = [0; 64];
            bytes[..8].copy_from_slice(&LAST.fetch_add(1, Relaxed).to_be_bytes());
            Some(bytes)
        },
    }
}

const NOW: Clock = Clock {
    ticks: 0,
    unix: 1_800_000_000_000,
};

struct App {
    accounts: Accounts,
    runner: Runner,
    keeper: Keeper,
    store: Store,
    socket: u64,
    frames: Vec<Value>,
    /// Ticket and path of each request.
    asked: Vec<(u64, String)>,
    says: Vec<Say>,
}

impl App {
    fn new() -> Self {
        let (mut accounts, _) = Accounts::new(Device::default(), chance());
        accounts.shown(true, NOW);
        let mira = Kept {
            origin: Origin::parse("https://chat.example.org").unwrap(),
            user: id("mira"),
            session: id("s1"),
            token: Secret::new("t0ken"),
            deleting: false,
            lapsed: None,
        };
        let saved = Saved {
            accounts: vec![mira],
            visit: None,
        };
        let first = accounts.handle(Event::Recalled(Ok(saved)), NOW);
        let number = accounts.all()[0].number;
        let can = Can {
            edit: true,
            pdf: Pdf::Server,
        };
        let (runner, step) = Runner::new(&mut accounts, number, id("mira"), can, NOW);
        let mut this = Self {
            accounts,
            runner,
            keeper: Keeper::default(),
            store: store(),
            socket: 0,
            frames: vec![],
            asked: vec![],
            says: vec![],
        };
        this.carry(first);
        this.take(step);
        this.settle();
        let welcome = Server::Welcome {
            epoch: 1,
            user: id("mira"),
            session: id("s1"),
        };
        this.hear(welcome);
        this
    }

    fn carry(&mut self, dos: Vec<Do>) {
        for one in dos {
            match one {
                Do::Open { socket, .. } => self.socket = socket,
                Do::Frame { text, .. } => self.frames.push(serde_json::from_str(&text).unwrap()),
                Do::Send { ticket, ask, .. } => self.asked.push((ticket, ask.path)),
                _ => {}
            }
        }
    }

    fn take(&mut self, step: Step) {
        self.carry(step.dos);
        self.says.extend(step.says);
        for job in step.jobs {
            if let Some(back) = self.keeper.run(&mut self.store, job) {
                let step = self.runner.back(&mut self.accounts, back, NOW);
                self.take(step);
            }
        }
    }

    fn settle(&mut self) {
        loop {
            let told = self.accounts.told();
            if told.is_empty() {
                return;
            }
            for told in told {
                let step = self.runner.told(&mut self.accounts, &told, NOW);
                self.take(step);
            }
        }
    }

    fn happens(&mut self, event: Event) {
        let dos = self.accounts.handle(event, NOW);
        self.carry(dos);
        self.settle();
    }

    fn hear(&mut self, frame: Server) {
        let socket = self.socket;
        self.happens(Event::Received { socket, frame });
    }

    fn frame(&self, key: &str, value: &str) -> &Value {
        let found = self.frames.iter().find(|frame| frame[key] == value);
        found.unwrap_or_else(|| panic!("no {value} in {:?}", self.frames))
    }
}

#[test]
fn a_view_gets_its_list_and_changes_a_file() {
    let mut app = App::new();
    let step = app.runner.call(&mut app.accounts, NOW, |drive, now| {
        drive.open_list(&Shelf::Mine, now)
    });
    app.take(step);
    app.settle();
    app.frame("stream", "files:user:mira");
    app.hear(Server::Snapshot {
        stream: "files:user:mira".into(),
        head: 1,
        data: json!({"files": [file("a", 1)], "next": null}),
    });
    let files = app.runner.drive().list(&Shelf::Mine).unwrap().files().len();
    assert_eq!(files, 1);
    let (act, step) = app.runner.with(&mut app.accounts, NOW, |drive, now| {
        drive.change(&id("a"), Change::Delete, now)
    });
    app.take(step);
    app.settle();
    let op = app.frame("name", "files.delete")["op"].clone();
    let done = json!({"type": "done", "op": op, "output": null});
    app.hear(serde_json::from_value(done).unwrap());
    let result = Ok(());
    assert!(app.says.contains(&Say::Acted { act, result }));
}

#[test]
fn files_that_are_opened_later_know_that_there_is_a_connection() {
    let mut app = App::new();
    let number = app.accounts.all()[0].number;
    let can = Can {
        edit: true,
        pdf: Pdf::Server,
    };
    let (later, _) = Runner::new(&mut app.accounts, number, id("mira"), can, NOW);
    assert!(later.drive().is_online());
}

#[test]
fn a_request_beside_the_connection_finds_its_way_back() {
    let mut app = App::new();
    let step = app.runner.call(&mut app.accounts, NOW, Drive::ask_picks);
    app.take(step);
    app.settle();
    let at = app
        .asked
        .iter()
        .position(|(_, path)| path == "/v2/files/drive/picked");
    let (ticket, _) = app.asked.remove(at.unwrap());
    app.happens(Event::Replied {
        ticket,
        reply: Some(Reply {
            status: 200,
            body: "[]".into(),
        }),
        refused: None,
    });
    assert_eq!(app.runner.drive().google().picks(), Some(&[][..]));
}

#[test]
fn an_answer_for_another_account_takes_no_kept_file_away() {
    let mut app = App::new();
    let own = app.accounts.all()[0].number;
    let told = |app: &mut App, told: Told| {
        let step = app.runner.told(&mut app.accounts, &told, NOW);
        app.take(step);
    };
    let answer = |app: &mut App, number: u64, question: &str, answer: Value| {
        let of = |(_, path): &(u64, String)| path.ends_with(question);
        let at = app.asked.iter().position(of);
        let at = at.unwrap_or_else(|| panic!("no {question} in {:?}", app.asked));
        let ticket = app.asked[at].0;
        let answer = Ok(answer.to_string());
        told(
            app,
            Told::Answer {
                number,
                ticket,
                answer,
            },
        );
        if number == own {
            app.asked.remove(at);
        }
    };
    let step = app.runner.call(&mut app.accounts, NOW, |drive, now| {
        drive.open_file(&id("a"), now)
    });
    app.take(step);
    answer(&mut app, own, "files.open", opened(file("a", 1)));
    answer(&mut app, own, "files.conflicts", json!([]));
    answer(&mut app, own, "files/view", part(1, 1, "tiles"));
    let kept = |app: &App| app.runner.drive().kept(&id("a"));
    assert_eq!(kept(&app), Some(false));
    let (number, user) = (own, id("mira"));
    let news = News::Link(Link::Offline);
    told(&mut app, Told::News { number, news });
    let news = News::Welcome { epoch: 2, user };
    told(&mut app, Told::News { number, news });
    // The same ticket, and somebody else's account.
    answer(&mut app, own + 1, "files.readable", json!([]));
    assert_eq!(kept(&app), Some(false));
    answer(&mut app, own, "files.readable", json!([]));
    assert_eq!(kept(&app), None);
}

/// The connection forgets a stream that the server has closed. So it has to be asked for anew.
#[test]
fn a_file_on_screen_is_followed_again_once_it_can_be_read() {
    let mut app = App::new();
    let step = app.runner.call(&mut app.accounts, NOW, |drive, now| {
        drive.open_file(&id("a"), now)
    });
    app.take(step);
    app.settle();
    let follows = |app: &App| {
        let is_it = |frame: &&Value| frame["type"] == "subscribe" && frame["stream"] == "file:a";
        app.frames.iter().filter(is_it).count()
    };
    assert_eq!(follows(&app), 1);
    app.hear(Server::Closed {
        stream: "file:a".into(),
        error: Failure {
            code: Code::NotFound,
            message: "This isn’t there.".into(),
            retry_after_ms: None,
        },
    });
    let is_gone = |app: &App| {
        let sheet = app.runner.drive().file(&id("a")).unwrap();
        sheet.fresh().is_gone()
    };
    assert!(is_gone(&app));
    // What was asked before that gets no answer.
    app.asked.clear();
    let later = Clock {
        ticks: 5_000,
        ..NOW
    };
    let step = app.runner.tick(&mut app.accounts, later);
    app.take(step);
    app.settle();
    let at = app
        .asked
        .iter()
        .position(|(_, path)| path.ends_with("files.open"));
    let (ticket, _) = app.asked.remove(at.unwrap());
    assert!(is_gone(&app) && follows(&app) == 1);
    app.happens(Event::Replied {
        ticket,
        reply: Some(Reply {
            status: 200,
            body: opened(file("a", 1)).to_string(),
        }),
        refused: None,
    });
    assert!(!is_gone(&app));
    assert_eq!(follows(&app), 2);
}
