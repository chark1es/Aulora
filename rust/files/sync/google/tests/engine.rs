//! The whole engine over HTTP: link, push, pull, recover, disagree, deliver.

#[path = "../../tests/common/mod.rs"]
mod common;
mod google;

use aulora_drive_sync::{Engine, LinkState, LinkStatus, Pick, Setup};
use aulora_files::{Actor, Choice, Member, Resolve, S3, Save};
use aulora_google_drive::{
    AccessToken, Endpoint, Event, GoogleDrive, Quota, TokenReply, Tokens, Trace,
};
use common::{Base, Clock, MINUTE, START, Seeded, pdf};
use google::Google;
use std::sync::{Arc, Mutex, atomic::AtomicU64, atomic::Ordering::SeqCst};

const FILE: &str = "file-1";
const DRIVE: &str = "drive-1";

struct OneToken;

impl Tokens for OneToken {
    fn access<'a>(&'a self, _: &'a str, _: Option<&'a AccessToken>) -> TokenReply<'a> {
        Box::pin(async { Ok(AccessToken("token-1".into())) })
    }
}

#[derive(Default)]
struct Kept(Mutex<Vec<Event>>);

impl Trace for Kept {
    fn record(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

struct World {
    base: Base,
    google: Google,
    clock: Arc<Clock>,
    engine: Engine<GoogleDrive, S3>,
    trace: Arc<Kept>,
    mira: Actor,
    file: String,
    link: String,
    saves: AtomicU64,
}

/// More than one chunk of 256 KiB.
fn large(text: &str) -> Vec<u8> {
    pdf(&format!("{text} {}", "x".repeat(300 * 1024)))
}

impl World {
    async fn new(shared: bool) -> Self {
        let google = Google::start().await;
        google.create(FILE, shared.then_some(DRIVE), &large("synthetic-P"));
        let (base, clock) = (Base::new().await, Clock::at(START));
        let trace = Arc::new(Kept::default());
        let endpoint = Endpoint {
            origin: google.origin.clone(),
        };
        let quota = Quota::default();
        let drive = GoogleDrive::new(endpoint, Arc::new(OneToken), quota, trace.clone());
        let engine = Engine::new(Setup {
            pool: base.pool.clone(),
            files: base.files.clone(),
            drive: Arc::new(drive.unwrap()),
            time: clock.clone(),
            ids: Arc::new(Seeded {
                seed: 1,
                next: AtomicU64::new(0),
            }),
            keys: base.keys.clone(),
            inbox: base.inboxes.clone(),
            chunk: 256 * 1024,
        })
        .unwrap();
        let mira = base.actor("mira").await;
        let grant = engine.add_grant(&mira, "grant-mira").await.unwrap();
        let file = format!("{:032x}", 0xf1);
        let pick = Pick {
            grant,
            drive_file: FILE.into(),
            file: file.clone(),
            access: vec![Member {
                member: "mira".into(),
                editor: true,
            }],
        };
        let link = engine.pick(&mira, pick).await.unwrap();
        // Linking asks where the file is, before anybody knows its drive.
        trace.0.lock().unwrap().clear();
        Self {
            base,
            google,
            clock,
            engine,
            trace,
            mira,
            file,
            link,
            saves: AtomicU64::new(0),
        }
    }

    async fn sync(&self) {
        self.engine.poll().await.unwrap();
        for _ in 0..200 {
            self.engine.schedule().await.unwrap();
            if self.engine.run_next("worker").await.unwrap().is_some() {
                continue;
            }
            match self.engine.next_due().await.unwrap() {
                Some(at) if at <= self.clock.now() + 20 * MINUTE => {
                    self.clock.0.fetch_max(at, SeqCst);
                }
                _ => return,
            }
        }
        panic!("the jobs never settled");
    }

    async fn save(&self, bytes: &[u8]) {
        let files = &self.base.files;
        let head = files.head(&self.mira, &self.file).await.unwrap();
        let save = Save {
            file: self.file.clone(),
            save: format!("s{}", self.saves.fetch_add(1, SeqCst)),
            epoch: self.mira.epoch,
            base: head.id,
        };
        files.save(&self.mira, save, bytes).await.unwrap();
    }

    async fn status(&self) -> LinkStatus {
        self.engine.status(&self.mira, &self.link).await.unwrap()
    }

    async fn bytes(&self, revision: i64) -> Vec<u8> {
        let files = &self.base.files;
        let stream = files.bytes(&self.mira, &self.file, revision).await;
        let (mut stream, mut bytes) = (stream.unwrap(), Vec::new());
        while let Some(part) = stream.next().await.unwrap() {
            bytes.extend_from_slice(part);
        }
        bytes
    }

    fn allowed(&self) {
        let violations = self.google.state().violations.clone();
        assert!(violations.is_empty(), "{violations:?}");
    }
}

async fn a_day_of_sync(shared: bool) {
    let world = World::new(shared).await;
    world.save(&large("synthetic-U")).await;
    world.sync().await;
    assert_eq!(world.google.head(FILE), large("synthetic-U"));
    world
        .google
        .write(FILE, &large("synthetic-B"), "account-theo");
    world.sync().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert_eq!(world.bytes(status.revision).await, large("synthetic-B"));
    // Somebody saves in Drive just before the last chunk arrives.
    let raced = (FILE.to_owned(), large("synthetic-raced"));
    world.google.state().before_final.push_back(raced);
    world.save(&large("synthetic-U2")).await;
    world.sync().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert_eq!(status.captures.len(), 1, "{status:?}");
    let recovered = world.bytes(status.captures[0].revision).await;
    assert_eq!(recovered, large("synthetic-raced"));
    assert_eq!(world.google.head(FILE), large("synthetic-U2"));
    world.allowed();
    // A10 and the parameters of every other shared-drive call.
    let events = world.trace.0.lock().unwrap().clone();
    let drive = shared.then_some(DRIVE);
    for event in events.iter().filter(|e| e.file.is_some()) {
        assert_eq!(event.shared_drive.as_deref(), drive, "{event:?}");
        let revision = event.method.starts_with("revisions.");
        // Whether a file has moved to a shared drive is asked with the parameter.
        if !shared && event.method == "files.get" {
            continue;
        }
        assert_eq!(event.all_drives, shared && !revision, "{event:?}");
    }
    assert!(events.iter().any(|e| e.method == "revisions.update"));
}

#[tokio::test]
async fn a_day_of_sync_in_my_drive() {
    a_day_of_sync(false).await;
}

#[tokio::test]
async fn a_day_of_sync_on_a_shared_drive() {
    a_day_of_sync(true).await;
}

#[tokio::test]
async fn a_conflict_from_the_copy_to_its_resolution() {
    let world = World::new(false).await;
    let reader = serde_json::json!({ "id": "p-theo", "type": "user", "role": "reader",
        "emailAddress": "theo@example.test", "allowFileDiscovery": false });
    let share = |file: &str| {
        let mut state = world.google.state();
        let file = state.files.get_mut(file).unwrap();
        file.permissions.push(reader.clone());
    };
    share(FILE);
    world
        .google
        .write(FILE, &large("synthetic-B"), "account-theo");
    world.save(&large("synthetic-A")).await;
    world.sync().await;
    let copy = world.status().await.copy.expect("a copy");
    assert!(copy.delivered, "{copy:?}");
    assert_eq!(world.google.head(&copy.drive_file), large("synthetic-A"));
    let permissions = world.google.state().files[&copy.drive_file]
        .permissions
        .clone();
    let others = permissions.iter().filter(|p| p["role"] != "owner");
    let others: Vec<&serde_json::Value> = others.map(|p| &p["emailAddress"]).collect();
    assert_eq!(others, ["theo@example.test"]);
    let files = &world.base.files;
    let open = files.conflicts(&world.mira, &world.file).await.unwrap();
    let resolve = Resolve {
        file: world.file.clone(),
        save: "resolve".into(),
        epoch: world.mira.epoch,
        conflict: open[0].id,
        head: files.head(&world.mira, &world.file).await.unwrap().id,
        tip: open[0].tip,
        choice: Choice::Merged,
    };
    let merged = large("synthetic-merged");
    let resolved = files.resolve(&world.mira, resolve, Some(&merged)).await;
    resolved.unwrap();
    world.sync().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert_eq!(world.google.head(FILE), merged);
    let name = world.google.state().files[&copy.drive_file].name.clone();
    assert_eq!(name, "file-1 (Aulora conflict, resolved).pdf");
    world.allowed();
}
