//! Files with a history on a real server: the log over this server's members, roles and
//! channels, with a store in memory.
mod drive;
mod images;
mod live;
mod native;
mod picked;
mod restore;
mod search;
mod sheets;
mod slides;

use super::{
    edit::{Change, Changed, Editor, Refusal, use_editors},
    rights, *,
};
use crate::{Ctx, State, attachments::tests as attached, run_next};
use attached::{World, code, id, world};
use aulora_api::{
    Code, Failure, Id, Query, Server,
    attachments::Place,
    documents::{Content, Edits, Mark, Point, TextKind},
    files::{
        Action, Create, Decision, Delete, Edit, Edited, File, FilePlace, Format, History, List,
        Move, Once, Open, Opened, Person, Readable, Rename, Resolve, Restore, Save, Saved, Share,
        Shelf, Side, View, Way,
    },
};
use sqlx::AssertSqlSafe;

const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;

fn pdf(text: &str) -> Vec<u8> {
    format!("%PDF-1.7\n{text}\n%%EOF\n").into_bytes()
}

/// A file ID as a client makes it.
fn file(n: u32) -> Id {
    id(&format!("{n:032x}"))
}

fn once(world: &World, save: &str) -> Once {
    Once {
        save: id(save),
        epoch: world.server.now(),
    }
}

fn open_channel() -> FilePlace {
    FilePlace::Channel(id("open"))
}

fn secret() -> FilePlace {
    FilePlace::Channel(id("secret"))
}

fn person(name: &str, edit: bool) -> Person {
    Person {
        user: id(name),
        edit,
    }
}

impl World {
    /// What a client sends that has just looked who has the file.
    async fn share(&self, n: u32, people: Vec<Person>) -> Share {
        let mut db = self.server.state.pool().acquire().await.unwrap();
        let seen = super::rights::others(&mut db, file(n).as_str()).await;
        Share {
            file: file(n),
            seen: seen.unwrap(),
            people,
            looked: None,
        }
    }

    async fn act<A: Action>(&self, user: &str, action: &A) -> Result<A::Output, Failure> {
        let (_, token) = self.server.sign_in(user).await;
        self.act_as(&token, action).await
    }

    async fn act_as<A: Action>(&self, token: &str, action: &A) -> Result<A::Output, Failure> {
        let url = format!("http://{}{}", self.server.address, A::PATH);
        let body = serde_json::to_vec(action).unwrap();
        let sent = self.http.post(url).bearer_auth(token);
        let sent = sent.header("content-type", "application/json").body(body);
        let answer = sent.send().await.unwrap();
        let ok = answer.status().is_success();
        let body = answer.bytes().await.unwrap();
        if ok {
            Ok(serde_json::from_slice(&body).unwrap())
        } else {
            Err(serde_json::from_slice(&body).unwrap())
        }
    }

    async fn upload_own(&self, user: &str, bytes: &[u8]) -> Id {
        self.upload(user, Place::Own, "application/pdf", bytes)
            .await
    }

    /// A new PDF.
    async fn make(&self, user: &str, n: u32, place: FilePlace, people: Vec<Person>) -> Saved {
        let create = Create {
            file: file(n),
            once: once(self, "make"),
            name: "Plan.pdf".into(),
            format: Format::Pdf,
            place,
            people,
            upload: self.upload_own(user, &pdf("one")).await,
        };
        self.act(user, &create).await.unwrap()
    }

    async fn save_as(
        &self,
        user: &str,
        n: u32,
        save: &str,
        base: i64,
        bytes: &[u8],
    ) -> Result<Saved, Failure> {
        let save = Save {
            file: file(n),
            once: once(self, save),
            base,
            upload: self.upload_own(user, bytes).await,
        };
        self.act(user, &save).await
    }

    async fn question<Q: Query>(&self, user: &str, question: Q) -> Result<Q::Output> {
        let (caller, _) = self.server.sign_in(user).await;
        self.ask(&caller, question).await
    }

    async fn open(&self, user: &str, n: u32) -> Result<Opened> {
        self.question(user, Open { file: file(n) }).await
    }

    async fn read(&self, user: &str, n: u32) -> Vec<u8> {
        let opened = self.open(user, n).await.unwrap();
        self.get(&opened.url.unwrap(), None).await.body
    }

    async fn job(&self, kind: &str) {
        self.sql(&format!(
            "UPDATE jobs SET run_at = CASE WHEN kind = '{kind}' THEN 0 ELSE 9000000000000000 END"
        ))
        .await;
        assert!(run_next(&self.server.state).await.unwrap());
        let failed = "SELECT count(*) FROM jobs WHERE error IS NOT NULL";
        assert_eq!(self.count(failed).await, 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_keeps_every_version_and_nothing_readable() {
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, open_channel(), vec![]).await;
    assert_eq!((made.revision, made.conflict), (made.head, None));
    let second = world
        .save_as("theo", 1, "s1", made.head, &pdf("two"))
        .await
        .unwrap();
    assert_eq!(second.head, second.revision);
    let opened = world.open("vera", 1).await.unwrap();
    assert_eq!(opened.file.name.as_deref(), Some("Plan.pdf"));
    assert_eq!(
        (opened.file.saved_by, opened.file.owner),
        (id("theo"), id("mira"))
    );
    let url = opened.url.unwrap();
    let got = world.get(&url, None).await;
    assert_eq!((got.status, got.body), (200, pdf("two")));
    assert_eq!(got.headers["content-type"], "application/octet-stream");
    let got = world.get(&url, Some("bytes=0-4")).await;
    assert_eq!((got.status, got.body), (206, b"%PDF-".to_vec()));

    let versions = world
        .question(
            "vera",
            History {
                file: file(1),
                after: 0,
            },
        )
        .await
        .unwrap();
    let seen: Vec<_> = versions
        .iter()
        .map(|v| (v.revision, v.parents.clone(), v.kept))
        .collect();
    assert_eq!(
        seen,
        [
            (made.head, vec![], true),
            (second.head, vec![made.head], true)
        ]
    );
    let restore = Restore {
        file: file(1),
        once: once(&world, "back"),
        base: second.head,
        revision: made.head,
    };
    let third = world.act("mira", &restore).await.unwrap();
    assert_eq!(third.head, third.revision);
    assert_eq!(world.read("vera", 1).await, pdf("one"));

    // Neither the name nor a digest of the content can be found in the database.
    let name: String = sqlx::query_scalar("SELECT name FROM files")
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    // With its dot, which chance can't put there.
    assert!(!name.contains("Plan.pdf"));
    use sha2::{Digest, Sha256};
    for text in ["one", "two"] {
        let plain = Sha256::digest(pdf(text)).to_vec();
        for table in ["file_revisions", "file_objects"] {
            let sql = format!("SELECT count(*) FROM {table} WHERE digest = $1");
            let found: i64 = sqlx::query_scalar(AssertSqlSafe(sql))
                .bind(&plain)
                .fetch_one(world.server.state.pool())
                .await
                .unwrap();
            assert_eq!(found, 0, "{table}");
        }
    }
    // Backups find each object, with the digest of what is stored.
    let rows: Vec<(String, Vec<u8>, i64)> =
        sqlx::query_as("SELECT key, sha256, bytes FROM stored_objects_files")
            .fetch_all(world.server.state.pool())
            .await
            .unwrap();
    assert_eq!(rows.len(), 3);
    for (key, sha256, bytes) in rows {
        let object = world.bucket.object(&key).unwrap();
        assert_eq!(
            (sha256, bytes),
            (Sha256::digest(&object).to_vec(), object.len() as i64)
        );
    }
    world.server.close().await;
}

/// Sets the quota to what is used now and this much more.
async fn leave_room(world: &World, bytes: usize) {
    let used = {
        let mut db = world.server.state.pool().acquire().await.unwrap();
        crate::attachments::room::stored(&mut db)
            .await
            .unwrap()
            .used
    };
    let quota = used + bytes as i64;
    world
        .sql(&format!(
            "UPDATE storage_limits SET quota_bytes = {quota}, max_upload_bytes = 1024"
        ))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn versions_stop_at_the_same_quota_and_a_repeat_needs_no_room() {
    let Some(world) = world().await else { return };
    // So that the limit of an upload fits under each quota below.
    let large = pdf(&"x".repeat(1000));
    let made = world.make("mira", 1, FilePlace::Private, vec![]).await;
    let other = world.make("theo", 2, FilePlace::Private, vec![]).await;
    let third = world.make("vera", 3, FilePlace::Private, vec![]).await;
    let big = async |user: &str, n: u32, base: i64, save: &str| Save {
        file: file(n),
        once: once(&world, save),
        base,
        upload: world
            .upload(user, Place::Own, "application/pdf", &large)
            .await,
    };
    let first = big("mira", 1, made.head, "first").await;
    let saved = world.act("mira", &first).await.unwrap();
    let mine = big("mira", 1, saved.head, "second").await;
    let theirs = big("theo", 2, other.head, "second").await;
    let hers = big("vera", 3, third.head, "second").await;

    leave_room(&world, large.len() - 1).await;
    let refused = world.act("mira", &mine).await.unwrap_err();
    assert_eq!(refused.code, Code::Conflict);
    assert!(refused.message.contains("reached the limit"));
    // What was saved is found again, however full it is.
    assert_eq!(world.act("mira", &first).await.unwrap(), saved);

    // There is room for one of these. The log starts again if the other was first.
    leave_room(&world, large.len()).await;
    let (one, two) = tokio::join!(world.act("mira", &mine), world.act("theo", &theirs));
    assert_ne!(one.is_ok(), two.is_ok(), "{one:?} {two:?}");
    let refused = one.err().or(two.err()).unwrap();
    assert_eq!(refused.code, Code::Conflict);

    // An upload and a version meet at the same limit too.
    leave_room(&world, large.len()).await;
    let (upload, version) = tokio::join!(
        world.start("theo", Place::Own, "application/pdf", &large),
        world.act("vera", &hers)
    );
    assert_ne!(upload.is_ok(), version.is_ok(), "{upload:?} {version:?}");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_version_that_is_let_go_counts_as_deleted() {
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, FilePlace::Private, vec![]).await;
    let stored = async || {
        let mut db = world.server.state.pool().acquire().await.unwrap();
        let stored = crate::attachments::room::stored(&mut db).await.unwrap();
        (stored.used, stored.deleted)
    };
    let (before, none) = stored().await;
    assert_eq!(none, 0);
    let size = pdf("one").len() as i64;
    // As retention does it.
    world
        .sql(&format!(
            "DELETE FROM file_object_refs WHERE revision_id = {};
             UPDATE file_objects SET unreferenced_at = 1 WHERE state = 'live'",
            made.revision
        ))
        .await;
    assert_eq!(stored().await, (before - size, size));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_counts_once_however_often_it_comes() {
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, FilePlace::Private, vec![]).await;
    let save = Save {
        file: file(1),
        once: once(&world, "s1"),
        base: made.head,
        upload: world.upload_own("mira", &pdf("two")).await,
    };
    // Two at once, and one after both.
    let (a, b) = tokio::join!(world.act("mira", &save), world.act("mira", &save));
    let first = a.unwrap();
    assert_eq!(b.unwrap(), first);
    // Two weeks later the answer is the same, from another upload of the same bytes.
    world.server.advance(15 * DAY);
    let again = Save {
        upload: world.upload_own("mira", &pdf("two")).await,
        ..save.clone()
    };
    assert_eq!(world.act("mira", &again).await.unwrap(), first);
    let other = Save {
        upload: world.upload_own("mira", &pdf("three")).await,
        ..save.clone()
    };
    assert_eq!(
        world.act("mira", &other).await.unwrap_err().code,
        Code::Conflict
    );
    // Something new under the old epoch is refused, and so is one from the future.
    let mut new = other;
    new.once.save = id("s2");
    assert_eq!(
        world.act("mira", &new).await.unwrap_err().code,
        Code::Expired
    );
    new.once.epoch = world.server.now() + DAY;
    assert_eq!(
        world.act("mira", &new).await.unwrap_err().code,
        Code::Invalid
    );
    assert_eq!(world.count("SELECT count(*) FROM file_revisions").await, 2);
    // Another process has the same key for digests, so it recognizes them too.
    let state = &world.server.state;
    let (one, two) = (
        Keys::load(state.pool(), state.keys()).await.unwrap(),
        Keys::load(state.pool(), state.keys()).await.unwrap(),
    );
    assert_eq!(*one.digest_key(), *two.digest_key());
    assert!(one.key(0).is_none(), "the digests' key seals nothing");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stale_save_waits_beside_the_file_for_a_decision() {
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, open_channel(), vec![]).await;
    let (_, token) = world.server.sign_in("vera").await;
    let mut socket = world.server.connect(&token).await;
    socket.subscribe(&format!("file:{}", file(1)), None).await;
    let Some(Server::Snapshot { data, .. }) = socket.next().await else {
        panic!("no snapshot");
    };
    assert_eq!(data["file"]["name"], "Plan.pdf");
    assert!(matches!(socket.next().await, Some(Server::Ready { .. })));

    let first = world
        .save_as("mira", 1, "a", made.head, &pdf("mira's"))
        .await
        .unwrap();
    let stale = world
        .save_as("theo", 1, "b", made.head, &pdf("theo's"))
        .await
        .unwrap();
    assert_eq!(stale.head, first.head, "the file stays as it is");
    let conflict = stale.conflict.unwrap();
    for expected in ["head", "conflict"] {
        let Some(Server::Event { kind, data, .. }) = socket.next().await else {
            panic!("no event");
        };
        assert_eq!(kind, expected);
        assert!(data.unwrap()["revision"].is_i64());
    }
    assert_eq!(world.open("vera", 1).await.unwrap().file.conflicts, 1);
    let decide = |save: &str, tip, decision| Resolve {
        file: file(1),
        once: once(&world, save),
        conflict,
        head: first.head,
        tip,
        decision,
    };
    // Only over the versions that were compared.
    let keep = Decision::Keep { side: Side::Other };
    let wrong = world
        .act("mira", &decide("r0", first.head, keep.clone()))
        .await;
    assert_eq!(wrong.unwrap_err().code, Code::Conflict);
    let both = Decision::KeepBoth {
        side: Side::Other,
        file: file(2),
        name: "Mira's plan.pdf".into(),
        place: FilePlace::Private,
        seen: vec![],
        people: vec![person("theo", false)],
    };
    let done = world
        .act("mira", &decide("r1", stale.revision, both))
        .await
        .unwrap();
    assert_eq!(done.fork, Some(file(2)));
    assert_eq!(world.read("vera", 1).await, pdf("theo's"));
    assert_eq!(world.read("theo", 2).await, pdf("mira's"));
    let forked = world.open("theo", 2).await.unwrap().file;
    assert_eq!((forked.owner, forked.can_edit), (id("mira"), false));
    assert_eq!(code(world.open("vera", 2).await), Code::NotFound);
    let late = world.act("mira", &decide("r2", stale.revision, keep)).await;
    assert_eq!(late.unwrap_err().code, Code::Conflict);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_place_and_the_people_decide_who_may_do_what() {
    let Some(world) = world().await else { return };
    let made = world
        .make("mira", 1, secret(), vec![person("vera", false)])
        .await;
    let rights = async |user: &str| {
        let file = world.open(user, 1).await.ok()?.file;
        Some((file.can_edit, file.can_manage))
    };
    assert_eq!(rights("mira").await, Some((true, true)));
    assert_eq!(rights("theo").await, Some((true, false)), "in the channel");
    assert_eq!(rights("vera").await, Some((false, false)), "shared to read");
    assert_eq!(
        rights("owner").await,
        None,
        "not even an owner of the server"
    );
    assert_eq!(rights("stranger").await, None);
    let refused = world.save_as("vera", 1, "v", made.head, &pdf("x")).await;
    assert_eq!(refused.unwrap_err().code, Code::NotFound);
    let refused = world.save_as("owner", 1, "o", made.head, &pdf("x")).await;
    assert_eq!(refused.unwrap_err().code, Code::NotFound);
    // A timeout leaves reading. An archived channel is closed for changes.
    world
        .sql("UPDATE members SET timeout_until = 9000000000000 WHERE user_id = 'theo'")
        .await;
    assert_eq!(rights("theo").await, Some((false, false)));
    world.sql("UPDATE members SET timeout_until = NULL").await;
    world
        .sql("UPDATE channels SET archived = true WHERE id = 'secret'")
        .await;
    assert_eq!(rights("theo").await, Some((false, false)));
    world.sql("UPDATE channels SET archived = false").await;
    // Whoever leaves the workspace has nothing, though the file was shared by name.
    world
        .sql("DELETE FROM members WHERE user_id = 'vera'")
        .await;
    assert_eq!(rights("vera").await, None);

    // Not into a channel that one doesn't see, and only by who manages the file.
    let into = |place| Move {
        file: file(1),
        place,
        looked: None,
    };
    assert_eq!(
        code(world.run("theo", into(open_channel())).await),
        Code::Denied
    );
    let hidden = FilePlace::Channel(id("nowhere"));
    assert_eq!(code(world.run("mira", into(hidden)).await), Code::NotFound);
    world.run("mira", into(FilePlace::Private)).await.unwrap();
    assert_eq!(rights("theo").await, None);
    let share = world.share(1, vec![person("theo", true)]).await;
    world.run("mira", share.clone()).await.unwrap();
    assert_eq!(rights("theo").await, Some((true, false)));
    assert_eq!(code(world.run("theo", share).await), Code::Denied);
    let unknown = world.share(1, vec![person("stranger", true)]).await;
    assert_eq!(code(world.run("mira", unknown).await), Code::Invalid);
    world.server.close().await;
}

/// A device asks this about the files that it keeps, each time that it has a connection.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_learns_with_one_question_what_it_has_to_forget() {
    let Some(world) = world().await else { return };
    let shared = vec![person("theo", false)];
    world.make("mira", 1, open_channel(), vec![]).await;
    world.make("mira", 2, FilePlace::Private, shared).await;
    world.make("mira", 3, FilePlace::Private, vec![]).await;
    let ask = async |user: &str| {
        let files = [4, 3, 2, 1].map(file).to_vec();
        let left = world.question(user, Readable { files }).await;
        left.map_err(Error::into_failure)
    };
    assert_eq!(ask("mira").await.unwrap(), [3, 2, 1].map(file));
    // One that is somebody else's and one that was never there are the same.
    assert_eq!(ask("theo").await.unwrap(), [2, 1].map(file));
    // It says the same as opening each of them, also for a channel that not everybody is in.
    world.make("mira", 4, secret(), vec![]).await;
    for user in ["mira", "theo", "vera", "owner"] {
        let mut open = vec![];
        for n in [4, 3, 2, 1] {
            if world.open(user, n).await.is_ok() {
                open.push(file(n));
            }
        }
        assert_eq!(ask(user).await.unwrap(), open, "{user}");
    }
    assert_eq!(ask("theo").await.unwrap(), [4, 2, 1].map(file));
    let share = world.share(2, vec![]).await;
    world.run("mira", share).await.unwrap();
    assert_eq!(ask("theo").await.unwrap(), [4, 1].map(file));
    let gone = Delete { file: file(1) };
    world.run("mira", gone).await.unwrap();
    assert_eq!(ask("theo").await.unwrap(), [file(4)]);
    assert_eq!(ask("stranger").await.unwrap_err().code, Code::Denied);
    let many = Readable {
        files: vec![file(1); 201],
    };
    let refused = world.question("mira", many).await.unwrap_err();
    assert_eq!(refused.into_failure().code, Code::Invalid);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lost_access_ends_the_stream_the_address_and_the_save() {
    let Some(world) = world().await else { return };
    let made = world
        .make("mira", 1, FilePlace::Private, vec![person("theo", true)])
        .await;
    let (_, token) = world.server.sign_in("theo").await;
    let mut socket = world.server.connect(&token).await;
    socket.subscribe(&format!("file:{}", file(1)), None).await;
    assert!(matches!(socket.next().await, Some(Server::Snapshot { .. })));
    assert!(matches!(socket.next().await, Some(Server::Ready { .. })));
    let url = world.open("theo", 1).await.unwrap().url.unwrap();
    assert_eq!(world.get(&url, None).await.status, 200);
    let nobody = world.share(1, vec![]).await;
    world.run("mira", nobody).await.unwrap();
    loop {
        match socket.next().await {
            Some(Server::Closed { .. }) => break,
            Some(Server::Event { .. }) => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(world.get(&url, None).await.status, 404);
    let save = world.save_as("theo", 1, "t", made.head, &pdf("x")).await;
    assert_eq!(save.unwrap_err().code, Code::NotFound);
    // Signing out ends an address as well.
    let url = world.open("mira", 1).await.unwrap().url.unwrap();
    world.sql("UPDATE sessions SET revoked_at = 1").await;
    assert_eq!(world.get(&url, None).await.status, 404);
    world.server.close().await;
}

/// For a client that writes the file itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_version_made_of_both_ends_the_conflict() {
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, open_channel(), vec![]).await;
    let (hers, theirs) = (pdf("mira's"), pdf("theo's"));
    let first = world.save_as("mira", 1, "a", made.head, &hers);
    let first = first.await.unwrap();
    let stale = world.save_as("theo", 1, "b", made.head, &theirs);
    let stale = stale.await.unwrap();
    let merge = async |save: &str, head: i64| Resolve {
        file: file(1),
        once: once(&world, save),
        conflict: stale.conflict.unwrap(),
        head,
        tip: stale.revision,
        decision: Decision::Merged {
            upload: world.upload_own("mira", &pdf("both")).await,
        },
    };
    let late = world.act("mira", &merge("early", made.head).await).await;
    assert_eq!(late.unwrap_err().code, Code::Conflict);
    let right = merge("merge", first.head).await;
    let done = world.act("mira", &right).await.unwrap();
    assert_eq!((done.head, done.conflict), (done.revision, None));
    // The answer was lost, and nothing is made twice.
    assert_eq!(world.act("mira", &right).await.unwrap(), done);
    assert_eq!(world.read("theo", 1).await, pdf("both"));
    assert_eq!(world.open("theo", 1).await.unwrap().file.conflicts, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeat_gets_its_answer_when_the_upload_is_long_gone() {
    let Some(world) = world().await else { return };
    let create = Create {
        file: file(1),
        once: once(&world, "make"),
        name: "Plan.pdf".into(),
        format: Format::Pdf,
        place: open_channel(),
        people: vec![],
        upload: world.upload_own("mira", &pdf("one")).await,
    };
    let made = world.act("mira", &create).await.unwrap();
    let save = async |name: &str, text: &str| Save {
        file: file(1),
        once: once(&world, name),
        base: made.head,
        upload: world.upload_own("mira", &pdf(text)).await,
    };
    let first = save("a", "two").await;
    let saved = world.act("mira", &first).await.unwrap();
    let second = save("b", "three").await;
    let beside = world.act("mira", &second).await.unwrap();
    let merge = Resolve {
        file: file(1),
        once: once(&world, "merge"),
        conflict: beside.conflict.unwrap(),
        head: saved.head,
        tip: beside.revision,
        decision: Decision::Merged {
            upload: world.upload_own("mira", &pdf("both")).await,
        },
    };
    let merged = world.act("mira", &merge).await.unwrap();

    // Each answer was lost, and the device is back two days later.
    world.server.advance(2 * DAY);
    world.job("attachments.sweep").await;
    let new = Save {
        once: once(&world, "new"),
        ..first.clone()
    };
    let gone = world.act("mira", &new).await.unwrap_err();
    assert_eq!(gone.code, Code::NotFound, "the upload is gone");
    assert_eq!(world.act("mira", &create).await.unwrap(), made);
    assert_eq!(world.act("mira", &first).await.unwrap(), saved);
    assert_eq!(world.act("mira", &second).await.unwrap(), beside);
    assert_eq!(world.act("mira", &merge).await.unwrap(), merged);
    assert_eq!(world.count("SELECT count(*) FROM file_revisions").await, 4);

    // Nothing else is taken for it: another person's request, or another one under its name.
    assert!(world.act("theo", &first).await.is_err());
    let other = Save {
        base: merged.head,
        ..first
    };
    assert!(world.act("mira", &other).await.is_err());
    let renamed = Create {
        name: "Other.pdf".into(),
        ..create
    };
    assert!(world.act("mira", &renamed).await.is_err());
    world.server.close().await;
}

/// As on a board. Otherwise one person who leaves would keep everybody else on the list.
#[tokio::test(flavor = "multi_thread")]
async fn who_has_left_stands_in_nobody_s_way() {
    let Some(world) = world().await else { return };
    let people = vec![person("theo", true), person("vera", false)];
    let made = world
        .make("mira", 1, FilePlace::Private, people.clone())
        .await;
    let stale = world
        .save_as("mira", 1, "a", made.head, &pdf("two"))
        .await
        .unwrap();
    let other = world
        .save_as("mira", 1, "b", made.head, &pdf("three"))
        .await;
    let other = other.unwrap();
    world
        .sql("DELETE FROM members WHERE user_id = 'theo'")
        .await;
    // "Keep both" takes the list along, and makes nothing for who has left.
    let both = Resolve {
        file: file(1),
        once: once(&world, "both"),
        conflict: other.conflict.unwrap(),
        head: stale.head,
        tip: other.revision,
        decision: Decision::KeepBoth {
            side: Side::Current,
            file: file(2),
            name: "Other.pdf".into(),
            place: FilePlace::Private,
            seen: people.clone(),
            people,
        },
    };
    let done = world.act("mira", &both).await.unwrap();
    // Asked again after somebody else has left too, it is still the same.
    world
        .sql("DELETE FROM members WHERE user_id = 'owner'")
        .await;
    assert_eq!(world.act("mira", &both).await.unwrap(), done);
    let fork = world.open("mira", 2).await.unwrap().file;
    let readers: Vec<Id> = fork.people.into_iter().map(|one| one.user).collect();
    assert!(readers.contains(&id("vera")) && !readers.contains(&id("theo")));

    // Taking access away from one works, though the other stays on the list.
    let only = world.share(1, vec![person("theo", true)]).await;
    world.run("mira", only).await.unwrap();
    assert_eq!(code(world.open("vera", 1).await), Code::NotFound);
    // Nobody who isn't a member gets onto it anew.
    let both = vec![person("theo", true), person("stranger", false)];
    let stranger = world.share(1, both).await;
    assert_eq!(code(world.run("mira", stranger).await), Code::Invalid);
    let nobody = world.share(1, vec![]).await;
    world.run("mira", nobody).await.unwrap();
    let back = world.share(1, vec![person("theo", true)]).await;
    assert_eq!(code(world.run("mira", back).await), Code::Invalid);
    world.server.close().await;
}

/// Somebody has the form for sharing open on two devices. What one takes away, the other doesn't give
/// back with a change for somebody else.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_list_gives_nobody_their_access_back() {
    let Some(world) = world().await else { return };
    let both = vec![person("theo", true), person("vera", false)];
    let made = world
        .make("mira", 1, FilePlace::Private, both.clone())
        .await;
    let later = [person("theo", true), person("vera", true)].to_vec();
    let on_the_computer = world.share(1, later).await;
    let on_the_phone = world.share(1, vec![person("vera", false)]).await;
    world.run("mira", on_the_phone).await.unwrap();
    assert_eq!(code(world.open("theo", 1).await), Code::NotFound);
    let refused = world.run("mira", on_the_computer).await;
    assert_eq!(code(refused), Code::Conflict);
    assert_eq!(code(world.open("theo", 1).await), Code::NotFound);
    let now = world.open("vera", 1).await.unwrap().file;
    assert_eq!(
        now.people,
        [person("vera", false)],
        "and nothing else changed"
    );

    // The same with the file that "keep both" makes for the same people.
    let (one, two) = (pdf("one"), pdf("two"));
    let first = world.save_as("mira", 1, "a", made.head, &one).await;
    let other = world.save_as("mira", 1, "b", made.head, &two).await;
    let (first, other) = (first.unwrap(), other.unwrap());
    let keep = |save: &str, n, people: Vec<Person>| Resolve {
        file: file(1),
        once: once(&world, save),
        conflict: other.conflict.unwrap(),
        head: first.head,
        tip: other.revision,
        decision: Decision::KeepBoth {
            side: Side::Current,
            file: file(n),
            name: "Other.pdf".into(),
            place: FilePlace::Private,
            seen: people.clone(),
            people,
        },
    };
    let refused = world.act("mira", &keep("old", 2, both)).await;
    assert_eq!(refused.unwrap_err().code, Code::Conflict);
    assert_eq!(code(world.open("theo", 2).await), Code::NotFound);
    let new = keep("new", 3, vec![person("vera", false)]);
    let done = world.act("mira", &new).await.unwrap();
    // The answer was lost, and the list is another one by now. It is still done only once.
    let nobody = world.share(1, vec![]).await;
    world.run("mira", nobody).await.unwrap();
    assert_eq!(world.act("mira", &new).await.unwrap(), done);
    world.server.close().await;
}

/// Every socket of the workspace would otherwise look at each of its streams once more.
#[tokio::test(flavor = "multi_thread")]
async fn sharing_a_file_wakes_only_who_has_to_do_with_it() {
    use crate::hub::Wake;
    let Some(world) = world().await else { return };
    let shared = vec![person("theo", true)];
    world.make("mira", 1, FilePlace::Private, shared).await;
    let mut wakes = world.server.state.hub().subscribe();
    for people in [vec![], vec![person("vera", false)]] {
        let command = world.share(1, people).await;
        world.run("mira", command).await.unwrap();
    }
    let into = Move {
        file: file(1),
        place: open_channel(),
        looked: None,
    };
    world.run("mira", into).await.unwrap();
    // The last one is on its way through the database.
    let last = "files:channel:open";
    let mut streams = Vec::new();
    while !streams.iter().any(|stream| stream == last) {
        let wake = tokio::time::timeout(Duration::from_secs(10), wakes.recv()).await;
        match &*wake.unwrap().unwrap() {
            Wake::Stream(stream) => streams.push(stream.clone()),
            Wake::Access(user) => panic!("everything of {user:?} is looked at"),
            _ => {}
        }
    }
    assert!(streams.contains(&format!("file:{}", file(1))));
    assert!(streams.contains(&"files:user:theo".into()), "{streams:?}");
    world.server.close().await;
}

/// Opens downloads and takes nothing of them.
async fn stall(world: &World, url: &str, count: usize) -> Vec<tokio::net::TcpStream> {
    use tokio::io::AsyncWriteExt as _;
    let mut all = Vec::new();
    for _ in 0..count {
        let address = world.server.address.to_string();
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let ask = format!("GET {url} HTTP/1.1\r\nhost: aulora\r\n\r\n");
        stream.write_all(ask.as_bytes()).await.unwrap();
        all.push(stream);
    }
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_keeps_the_places_for_downloads_from_others() {
    let Some(world) = world().await else { return };
    let large = pdf(&"tiles\n".repeat(600_000));
    let create = Create {
        file: file(1),
        once: once(&world, "make"),
        name: "Plan.pdf".into(),
        format: Format::Pdf,
        place: open_channel(),
        people: vec![],
        upload: world.upload_own("mira", &large).await,
    };
    world.act("mira", &create).await.unwrap();
    let url = world.open("mira", 1).await.unwrap().url.unwrap();
    let theirs = world.open("theo", 1).await.unwrap().url.unwrap();
    let before = std::time::Instant::now();
    let stalled = stall(&world, &url, DOWNLOADS + 4).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(world.get(&theirs, None).await.body.len(), large.len());
    assert!(before.elapsed() < PATIENCE, "it waited for the others");
    // Their own next one comes too, since whoever takes nothing loses the place.
    drop(stalled);
    assert_eq!(world.get(&url, None).await.body.len(), large.len());
    world.server.close().await;
}

/// Can't read anything, and counts how often it was asked.
#[derive(Default)]
struct Hopeless(std::sync::atomic::AtomicUsize);

impl Editor for Hopeless {
    fn edits(&self, format: Format) -> bool {
        format == Format::Pdf
    }
    fn view(&self, _: Format, _: TextKind, _: &[u8]) -> Result<Vec<Vec<u8>>, Refusal> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(Refusal::No("it is damaged".into()))
    }
    fn apply(&self, _: &Change) -> Result<Changed, Refusal> {
        Err(Refusal::No("it is damaged".into()))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_nobody_can_show_costs_an_engine_only_once() {
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, open_channel(), vec![]).await;
    let editor = std::sync::Arc::new(Hopeless::default());
    let shared: std::sync::Arc<dyn Editor> = editor.clone();
    use_editors(&world.server.state, vec![shared]);
    let view = View {
        file: file(1),
        revision: made.head,
        part: 0,
    };
    let asked = || editor.0.load(std::sync::atomic::Ordering::SeqCst);
    for user in ["mira", "theo", "mira"] {
        let refused = world.act(user, &view).await.unwrap_err();
        assert!(refused.message.contains("it is damaged"));
    }
    assert_eq!(asked(), 1);
    // Whoever may not read it doesn't learn even that.
    let refused = world.act("stranger", &view).await.unwrap_err();
    assert!(!refused.message.contains("damaged"));
    world.server.advance(VIEW_MS + 1);
    assert!(world.act("mira", &view).await.is_err());
    assert_eq!(asked(), 2);
    world.server.close().await;
}

/// An engine reads a whole file for each edit, and for each version that somebody looks at first.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_keeps_the_engines_busy_waits_and_nobody_else_does() {
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, open_channel(), vec![]).await;
    let editor = std::sync::Arc::new(Appending::default());
    let shared: std::sync::Arc<dyn Editor> = editor.clone();
    use_editors(&world.server.state, vec![shared]);
    let view = |revision| View {
        file: file(1),
        revision,
        part: 0,
    };
    let edit = |save: &str| Edit {
        file: file(1),
        once: once(&world, save),
        base: made.head,
        edits: comments(&["more"]),
        beside: false,
    };
    // So much is left of what Mira may do at once.
    let left = async |tokens: u32| {
        let now = world.server.now();
        let set = format!(
            "INSERT INTO rate_limits (key, tokens, at) VALUES ('files.engine:mira', {tokens}, {now})
             ON CONFLICT (key) DO UPDATE SET tokens = excluded.tokens, at = excluded.at"
        );
        world.sql(&set).await;
    };
    left(1).await;
    world.act("mira", &view(made.head)).await.unwrap();
    // It is in memory now, and costs nothing.
    world.act("mira", &view(made.head)).await.unwrap();
    let before = editor.called();
    let refused = world.act("mira", &edit("e")).await.unwrap_err();
    assert_eq!(refused.code, Code::RateLimited);
    assert!(refused.retry_after_ms.is_some());
    assert_eq!(editor.called(), before);
    world.act("theo", &edit("f")).await.unwrap();

    // A second later the same edit goes in. If its answer was lost, it is there at once.
    world.server.advance(1_000);
    let wanted = edit("e");
    let (saved, _) = saved_as(world.act("mira", &wanted).await.unwrap());
    left(0).await;
    let again = saved_as(world.act("mira", &wanted).await.unwrap());
    assert_eq!(again.0, saved);
    let refused = world.act("mira", &view(saved.head)).await.unwrap_err();
    assert_eq!(refused.code, Code::RateLimited);
    world.act("theo", &view(saved.head)).await.unwrap();
    world.server.close().await;
}

/// The log's snapshot is older than its wait for the policy. Without the row that every
/// change of policy moves on, it would go on with rights that are gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_policy_starts_a_commit_again() {
    let Some(world) = world().await else { return };
    world.make("mira", 1, open_channel(), vec![]).await;
    let pool = world.server.state.pool();
    for change in [
        "UPDATE roles SET permissions = 0",
        "DELETE FROM channel_members WHERE user_id = 'theo'",
        "INSERT INTO bans (user_id, at) VALUES ('theo', 1)",
        "UPDATE file_details SET generation = generation + 1",
    ] {
        let mut db = pool.begin().await.unwrap();
        sqlx::query("SET TRANSACTION ISOLATION LEVEL SERIALIZABLE")
            .execute(&mut *db)
            .await
            .unwrap();
        // The snapshot is taken here.
        sqlx::query("SELECT 1").execute(&mut *db).await.unwrap();
        world.sql(change).await;
        let hold = rights::Hold::Yes;
        let now = world.server.now();
        let answer = rights::reads(&mut db, &id("mira"), file(1).as_str(), hold, now).await;
        let Err(e) = answer else {
            panic!("it went on after: {change}");
        };
        assert!(e.lost_race(), "{change}: {e:?}");
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_show_what_somebody_may_see_and_go_on() {
    let Some(world) = world().await else { return };
    world.make("mira", 1, secret(), vec![]).await;
    world
        .make("mira", 2, FilePlace::Private, vec![person("vera", false)])
        .await;
    let names = async |user: &str, place: Shelf| -> Result<Vec<Id>> {
        let page = world.question(user, List { place, after: None }).await?;
        Ok(page.files.into_iter().map(|f: File| f.id).collect())
    };
    let channel = || Shelf::Channel(id("secret"));
    assert_eq!(names("theo", channel()).await.unwrap(), [file(1)]);
    assert_eq!(code(names("vera", channel()).await), Code::NotFound);
    assert_eq!(names("vera", Shelf::Mine).await.unwrap(), [file(2)]);
    assert_eq!(names("mira", Shelf::Mine).await.unwrap().len(), 2);
    assert!(names("theo", Shelf::Mine).await.unwrap().is_empty());
    // Sixty more: the second page has the rest, and none twice.
    world
        .sql(
            "INSERT INTO files SELECT md5(i::text), 'workspace', '', 'pdf' FROM generate_series(1, 60) i;
             INSERT INTO file_details SELECT md5(i::text), 'mira', NULL, 1 FROM generate_series(1, 60) i;
             INSERT INTO file_objects (key, file_id, state, lease_until)
                SELECT 'x/' || i, md5(i::text), 'staged', 0 FROM generate_series(1, 60) i;
             INSERT INTO file_revisions (file_id, author, save_id, object_key, digest, length, created_at)
                SELECT md5(i::text), 'mira', 's', 'x/' || i, decode(repeat('00', 32), 'hex'), 1, i
                FROM generate_series(1, 60) i;
             INSERT INTO file_heads SELECT file_id, id, 0 FROM file_revisions WHERE save_id = 's'",
        )
        .await;
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let list = List {
            place: Shelf::Mine,
            after,
        };
        let page = world.question("mira", list).await.unwrap();
        seen.extend(page.files.into_iter().map(|f| f.id));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(seen.len(), 62);
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 62);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_file_comes_back_for_a_month_and_then_its_bytes_go() {
    let Some(world) = world().await else { return };
    world.make("mira", 1, open_channel(), vec![]).await;
    let rename = Rename {
        file: file(1),
        name: "Better plan.pdf".into(),
    };
    assert_eq!(code(world.run("theo", rename.clone()).await), Code::Denied);
    world.run("mira", rename).await.unwrap();
    let name = world.open("theo", 1).await.unwrap().file.name;
    assert_eq!(name.as_deref(), Some("Better plan.pdf"));
    let delete = api::Delete { file: file(1) };
    let undelete = api::Undelete { file: file(1) };
    assert_eq!(code(world.run("theo", delete.clone()).await), Code::Denied);
    for back in [true, false] {
        world.run("mira", delete.clone()).await.unwrap();
        assert_eq!(code(world.open("mira", 1).await), Code::NotFound);
        let gone = List {
            place: Shelf::Deleted,
            after: None,
        };
        assert_eq!(
            world
                .question("mira", gone.clone())
                .await
                .unwrap()
                .files
                .len(),
            1
        );
        assert!(world.question("theo", gone).await.unwrap().files.is_empty());
        assert_eq!(
            code(world.run("theo", undelete.clone()).await),
            Code::NotFound
        );
        if back {
            world.run("mira", undelete.clone()).await.unwrap();
            assert_eq!(world.read("theo", 1).await, pdf("one"));
        }
    }
    let objects = || {
        world
            .bucket
            .keys()
            .iter()
            .filter(|k| k.starts_with("o/"))
            .count()
    };
    world.server.advance(29 * DAY);
    world.job("files.keep").await;
    assert_eq!(objects(), 1);
    world.server.advance(DAY);
    assert_eq!(code(world.run("mira", undelete).await), Code::NotFound);
    world.job("files.keep").await;
    assert_eq!(objects(), 1, "a backup may still name it");
    assert_eq!(
        world
            .count("SELECT count(*) FROM stored_objects_files")
            .await,
        0
    );
    assert_eq!(
        world
            .count("SELECT count(*) FROM files WHERE name <> ''")
            .await,
        0
    );
    world.server.advance(7 * DAY);
    world.job("files.keep").await;
    assert_eq!(objects(), 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_kind_of_file_is_what_it_says() {
    let Some(world) = world().await else { return };
    let png = b"\x89PNG\r\n\x1a\nsynthetic".to_vec();
    let cases = [
        (
            1,
            "note.md",
            Format::Text,
            "# Grüße".as_bytes().to_vec(),
            Way::EditOriginal,
        ),
        (2, "cat.png", Format::Png, png, Way::EditOriginal),
        (3, "plan.pdf", Format::Pdf, pdf("x"), Way::EditOriginal),
        (
            5,
            "wave.gif",
            Format::Gif,
            b"GIF89a synthetic".to_vec(),
            Way::View,
        ),
    ];
    for (n, name, format, bytes, way) in cases {
        let create = Create {
            file: file(n),
            once: once(&world, "c"),
            name: name.into(),
            format,
            place: open_channel(),
            people: vec![],
            upload: world.upload_own("mira", &bytes).await,
        };
        world.act("mira", &create).await.unwrap();
        let opened = world.open("theo", n).await.unwrap();
        assert_eq!((opened.way, opened.file.format), (way, format), "{name}");
        assert_eq!(opened.reason.is_none(), way == Way::EditOriginal);
        assert_eq!(world.get(&opened.url.unwrap(), None).await.body, bytes);
    }
    // A page isn't a picture, and an ID is 128 bits.
    let upload = world.upload_own("mira", b"<script>").await;
    let mut create = Create {
        file: file(4),
        once: once(&world, "c"),
        name: "a.png".into(),
        format: Format::Png,
        place: open_channel(),
        people: vec![],
        upload,
    };
    for (n, format) in [(6, Format::Png), (7, Format::Docx), (8, Format::Pdf)] {
        (create.file, create.format) = (file(n), format);
        world.act("mira", &create).await.unwrap();
        // It is kept, and nothing opens it as what it isn't.
        let opened = world.open("theo", n).await.unwrap();
        assert_eq!(
            (opened.way, opened.file.format),
            (Way::Unsupported, Format::Other)
        );
        let got = world.get(&opened.url.unwrap(), None).await;
        assert_eq!(got.headers["content-type"], "application/octet-stream");
    }
    // Over a picture nobody saves what is none.
    let saved = world.open("mira", 2).await.unwrap().file.revision;
    for (save, bytes) in [
        ("page", b"<script>".as_slice()),
        ("phone", b"\0\0\0\x18ftypheic\0\0\0\0mif1heic".as_slice()),
    ] {
        let refused = world.save_as("mira", 2, save, saved, bytes).await;
        let refused = refused.unwrap_err();
        assert_eq!(refused.code, Code::Invalid);
        let why = "That doesn't work: this is another kind of file.";
        assert_eq!(refused.message, why);
    }
    create.format = Format::Text;
    create.file = id("short");
    assert_eq!(
        world.act("mira", &create).await.unwrap_err().code,
        Code::Invalid
    );
    // Nobody takes a file over by its ID, or learns that it is there.
    create.once.save = id("other");
    create.upload = world.upload_own("vera", b"mine").await;
    world.make("mira", 9, FilePlace::Private, vec![]).await;
    create.file = file(9);
    let taken = world.act("vera", &create).await.unwrap_err();
    assert_eq!(taken.code, Code::NotFound);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn films_and_other_files_are_kept_and_only_ever_handed_out() {
    let Some(world) = world().await else { return };
    let film = [
        b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2".as_slice(),
        &[7; 100],
    ]
    .concat();
    let wave = [b"RIFF\x24\0\0\0WAVEfmt ".as_slice(), &[7; 40]].concat();
    let program = b"MZ\0\0<script>alert(1)</script>".to_vec();
    // Whatever somebody says that it is, the bytes decide.
    let odd = "text/html\r\nx: y \"Übung\".exe";
    let cases = [
        (
            1,
            "Lake.mp4",
            Format::Film,
            &film,
            Format::Film,
            "video/mp4",
        ),
        (
            2,
            "Lake.zip",
            Format::Other,
            &film,
            Format::Film,
            "video/mp4",
        ),
        (
            3,
            "Waves.mp4",
            Format::Film,
            &wave,
            Format::Sound,
            "audio/wav",
        ),
        (4, "Tool.mp4", Format::Film, &program, Format::Other, ""),
        (5, "Tool.exe", Format::Other, &program, Format::Other, ""),
    ];
    for (n, name, claimed, bytes, format, mime) in cases {
        let create = Create {
            file: file(n),
            once: once(&world, "c"),
            name: name.into(),
            format: claimed,
            place: open_channel(),
            people: vec![],
            upload: world.upload_own("mira", bytes).await,
        };
        let made = world.act("mira", &create).await.unwrap();
        // The answer was lost, and it is asked again.
        assert_eq!(world.act("mira", &create).await.unwrap(), made);
        let opened = world.open("theo", n).await.unwrap();
        assert_eq!(opened.file.format, format, "{name}");
        assert!(opened.reason.is_some() && opened.way != Way::EditOriginal);
        let url = opened.url.unwrap();
        let got = world.get(&url, None).await;
        assert!(got.body == *bytes, "{name}");
        let is_shown = !mime.is_empty();
        let sent = if is_shown {
            mime
        } else {
            "application/octet-stream"
        };
        assert_eq!(got.headers["content-type"], sent, "{name}");
        let how = got.headers["content-disposition"].to_str().unwrap();
        assert_eq!(how.starts_with("inline"), is_shown, "{how}");
        assert_eq!(how.starts_with("attachment"), !is_shown, "{how}");
        assert_eq!(got.headers["x-content-type-options"], "nosniff");
        let policy = got.headers["content-security-policy"].to_str().unwrap();
        assert!(policy.contains("sandbox") && policy.contains("default-src 'none'"));
        // A player asks for a part from the middle, and gets the same type.
        let part = world.get(&url, Some("bytes=9-12")).await;
        assert_eq!((part.status, &part.body[..]), (206, &bytes[9..13]));
        assert_eq!(part.headers["content-type"], sent);
        // No program on the server opens it, neither to look nor to change something.
        let view = View {
            file: file(n),
            revision: made.head,
            part: 0,
        };
        let refused = world.act("theo", &view).await.unwrap_err();
        assert_eq!(refused.code, Code::Invalid, "{name}");
    }

    // A name says nothing to the browser but how the file is called.
    let rename = Rename {
        file: file(5),
        name: odd.replace(['\r', '\n'], ""),
    };
    world.run("mira", rename).await.unwrap();
    let url = world.open("theo", 5).await.unwrap().url.unwrap();
    let got = world.get(&url, None).await;
    let how = got.headers["content-disposition"].to_str().unwrap();
    assert!(how.starts_with("attachment; filename=\"text_htmlx_ y __bung_.exe\""));
    assert!(got.headers.get("x").is_none());

    // Any bytes are a new version of any other file, and only a film is one of a film.
    let base = world.open("mira", 5).await.unwrap().file.revision;
    let saved = world.save_as("theo", 5, "s1", base, &film).await.unwrap();
    assert_eq!(world.read("vera", 5).await, film);
    let opened = world.open("vera", 5).await.unwrap();
    assert_eq!(
        (opened.file.format, opened.file.revision),
        (Format::Other, saved.head)
    );
    let base = world.open("mira", 1).await.unwrap().file.revision;
    let refused = world.save_as("mira", 1, "s1", base, &program).await;
    assert_eq!(refused.unwrap_err().code, Code::Invalid);
    world.server.close().await;
}

/// Puts the text of each comment before the end of the file, and counts its calls.
#[derive(Default)]
struct Appending(std::sync::atomic::AtomicUsize);

impl Appending {
    fn called(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn count(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Editor for Appending {
    fn edits(&self, format: Format) -> bool {
        format == Format::Pdf
    }
    fn view(&self, _: Format, _: TextKind, bytes: &[u8]) -> Result<Vec<Vec<u8>>, Refusal> {
        self.count();
        let part = format!(
            "{{\"kind\":\"text\",\"holds\":{{\"text\":[\"{}\"]}}}}",
            bytes.len()
        );
        Ok(vec![part.into_bytes()])
    }
    fn apply(&self, change: &Change) -> Result<Changed, Refusal> {
        self.count();
        let Edits::Pdf(marks) = &change.edits else {
            return Err(Refusal::No("nothing was asked for".into()));
        };
        let mut bytes = change.head.clone().unwrap_or_else(|| change.base.clone());
        for mark in marks {
            let Mark::Comment { text, .. } = mark else {
                return Err(Refusal::No("only comments".into()));
            };
            if text == "late" && change.head.is_some() {
                return Err(Refusal::Moved("it is late".into()));
            }
            let end = bytes.len() - b"%%EOF\n".len();
            bytes = [&bytes[..end], text.as_bytes(), b"\n%%EOF\n"].concat();
        }
        Ok(Changed {
            bytes,
            stale_charts: false,
        })
    }
}

fn comments(texts: &[&str]) -> Edits {
    let comment = |text: &&str| Mark::Comment {
        page: 0,
        at: Point { x: 1.0, y: 1.0 },
        text: (*text).into(),
        color: [1.0, 1.0, 0.0],
        name: "a".into(),
    };
    Edits::Pdf(texts.iter().map(comment).collect())
}

fn saved_as(edited: Edited) -> (Saved, bool) {
    let Edited::Saved { saved, merged, .. } = edited else {
        panic!("{edited:?}");
    };
    (saved, merged)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_goes_into_the_current_version_or_nowhere() {
    let Some(world) = world().await else { return };
    let made = world
        .make("mira", 1, open_channel(), vec![person("vera", false)])
        .await;
    let editor = std::sync::Arc::new(Appending::default());
    let shared: std::sync::Arc<dyn Editor> = editor.clone();
    use_editors(&world.server.state, vec![shared]);
    let edit = |save: &str, texts: &[&str]| Edit {
        file: file(1),
        once: once(&world, save),
        base: made.head,
        edits: comments(texts),
        beside: false,
    };
    assert_eq!(world.open("mira", 1).await.unwrap().way, Way::EditOriginal);
    let view = View {
        file: file(1),
        revision: made.head,
        part: 0,
    };
    let found = world.act("vera", &view).await.unwrap();
    let Content::Text(text) = found.content else {
        panic!("another kind");
    };
    assert_eq!(
        (found.parts, text.text),
        (1, vec![pdf("one").len().to_string()])
    );
    assert!(world.act("stranger", &view).await.is_err());
    let beyond = View { part: 1, ..view };
    let beyond = world.act("vera", &beyond).await.unwrap_err();
    assert_eq!(beyond.code, Code::Invalid);

    // Twice at once, and again when the answer was lost: one version.
    let first = edit("e", &["more"]);
    let (a, b) = tokio::join!(world.act("mira", &first), world.act("mira", &first));
    let (a, merged) = saved_as(a.unwrap());
    assert_eq!((saved_as(b.unwrap()).0, merged), (a.clone(), false));
    world.server.advance(15 * DAY);
    assert_eq!(saved_as(world.act("mira", &first).await.unwrap()).0, a);
    assert_eq!(world.read("mira", 1).await, b"%PDF-1.7\none\nmore\n%%EOF\n");
    assert_eq!(world.count("SELECT count(*) FROM file_revisions").await, 2);
    // The same ID for something else, and something new under the old epoch.
    let other = edit("e", &["different"]);
    let other = world.act("mira", &other).await.unwrap_err();
    assert_eq!(other.code, Code::Conflict);
    let mut old = edit("old", &["x"]);
    old.once.epoch -= 15 * DAY;
    assert_eq!(
        world.act("mira", &old).await.unwrap_err().code,
        Code::Expired
    );

    // Over an old version it goes into the current one.
    let second = world.act("theo", &edit("f", &["theo's"])).await.unwrap();
    let (second, merged) = saved_as(second);
    assert_eq!(
        (second.head, second.conflict, merged),
        (second.revision, None, true)
    );
    let all = b"%PDF-1.7\none\nmore\ntheo's\n%%EOF\n";
    assert_eq!(world.read("mira", 1).await, all);
    // One that doesn't fit saves nothing and says which version is there now.
    let mut late = edit("g", &["late"]);
    let moved = world.act("theo", &late).await.unwrap();
    let Edited::Moved { head, why } = moved else {
        panic!("{moved:?}");
    };
    assert_eq!(head, second.head);
    assert!(why.contains("it is late"));
    assert_eq!(world.count("SELECT count(*) FROM file_revisions").await, 3);
    // It can still be kept beside it, for somebody to decide.
    late.beside = true;
    let (beside, _) = saved_as(world.act("theo", &late).await.unwrap());
    assert_eq!(beside.head, second.head);
    assert!(beside.conflict.is_some());
    // More of it goes into that version, also what would fit into the current one.
    let mut more = edit("h", &["and more"]);
    (more.base, more.beside) = (beside.revision, true);
    let (rest, merged) = saved_as(world.act("theo", &more).await.unwrap());
    assert_eq!((rest.head, merged), (second.head, false));
    assert_eq!(rest.conflict, beside.conflict);
    let mut none = edit("i", &[]);
    (none.base, none.beside) = (rest.revision, true);
    let (none, _) = saved_as(world.act("theo", &none).await.unwrap());
    assert_eq!(
        (none.revision, none.conflict),
        (rest.revision, rest.conflict)
    );
    // Nothing is made of no change.
    let same = world.act("mira", &edit("n", &[])).await.unwrap();
    assert_eq!(saved_as(same).0.revision, second.head);
    assert_eq!(world.count("SELECT count(*) FROM file_revisions").await, 5);

    // Vera may only read this one, because its channel is hidden from them. They learn that
    // before an editor starts, and before anything of the file is fetched.
    let made = world
        .make("mira", 2, secret(), vec![person("vera", false)])
        .await;
    let file = world.open("vera", 2).await.unwrap().file;
    assert!(!file.can_edit);
    let before = (editor.called(), world.bucket.count("GET"));
    for beside in [false, true] {
        let mut wanted = edit("v", &["x"]);
        (wanted.file, wanted.base, wanted.beside) = (file.id.clone(), made.head, beside);
        let refused = world.act("vera", &wanted).await.unwrap_err();
        // After "not found" their app would forget the file, and what they typed.
        assert_eq!(refused.code, Code::Denied, "{beside}");
    }
    assert_eq!((editor.called(), world.bucket.count("GET")), before);
    assert_eq!(world.count("SELECT count(*) FROM file_revisions").await, 6);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_under_a_name_that_is_taken_is_never_said_to_be_saved() {
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, open_channel(), vec![]).await;
    let editor: std::sync::Arc<dyn Editor> = std::sync::Arc::new(Appending::default());
    use_editors(&world.server.state, vec![editor]);
    let (two, three) = (pdf("two"), pdf("three"));
    let saved = world.save_as("mira", 1, "s", made.head, &two);
    let saved = saved.await.unwrap();
    let edit = Edit {
        file: file(1),
        once: once(&world, "s"),
        base: saved.head,
        edits: comments(&["more"]),
        beside: false,
    };
    for _ in 0..3 {
        let refused = world.act("mira", &edit).await.unwrap_err();
        assert_eq!(refused.code, Code::Conflict);
    }
    let beside = world.save_as("mira", 1, "b", made.head, &three);
    let beside = beside.await.unwrap();
    let merge = Resolve {
        file: file(1),
        once: once(&world, "s"),
        conflict: beside.conflict.unwrap(),
        head: saved.head,
        tip: beside.revision,
        decision: Decision::Edited {
            side: Side::Current,
            edits: comments(&["more"]),
        },
    };
    for _ in 0..3 {
        let refused = world.act("mira", &merge).await.unwrap_err();
        assert_eq!(refused.code, Code::Conflict);
    }
    assert_eq!(world.read("mira", 1).await, two);
    assert_eq!(world.count("SELECT count(*) FROM file_edits").await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_account_leaves_shared_files_and_takes_its_own() {
    let Some(world) = world().await else { return };
    world.make("mira", 1, open_channel(), vec![]).await;
    world
        .make("mira", 2, FilePlace::Private, vec![person("theo", true)])
        .await;
    world
        .make("mira", 3, FilePlace::Private, vec![person("theo", false)])
        .await;
    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    ctx.account_ended(&id("mira")).await.unwrap();
    ctx.commit().await.unwrap();
    assert_eq!(world.read("theo", 1).await, pdf("one"));
    let heir = world.open("theo", 2).await.unwrap().file;
    assert_eq!((heir.owner, heir.can_manage), (id("theo"), true));
    assert_eq!(code(world.open("theo", 3).await), Code::NotFound);
    world.job("files.keep").await;
    assert_eq!(
        world
            .count("SELECT count(*) FROM stored_objects_files")
            .await,
        2
    );
    world.server.close().await;
}

/// Whoever holds the bot next would get the file with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_bot_inherits_no_private_file() {
    let Some(world) = world().await else { return };
    // It stands before `theo` in every order.
    world
        .sql(
            "INSERT INTO users (id, created_at) VALUES ('bot_b', 1);
             INSERT INTO members (user_id, joined_at, bot_grants) VALUES ('bot_b', 1, 1)",
        )
        .await;
    let alone = vec![person("bot_b", true), person("theo", false)];
    world.make("mira", 1, FilePlace::Private, alone).await;
    let both = vec![person("bot_b", true), person("theo", true)];
    world.make("mira", 2, FilePlace::Private, both).await;
    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    ctx.account_ended(&id("mira")).await.unwrap();
    ctx.commit().await.unwrap();
    for user in ["bot_b", "theo"] {
        assert_eq!(code(world.open(user, 1).await), Code::NotFound, "{user}");
    }
    assert_eq!(world.open("theo", 2).await.unwrap().file.owner, id("theo"));
    world.open("bot_b", 2).await.unwrap();
    world.server.close().await;
}

/// The log must not take a second connection while the query holds one. With twelve in the
/// pool of the fixture, these would all wait for each other.
#[tokio::test(flavor = "multi_thread")]
async fn many_questions_about_versions_dont_stop_the_server() {
    let Some(world) = world().await else { return };
    world.make("mira", 1, open_channel(), vec![]).await;
    let (caller, _) = world.server.sign_in("mira").await;
    let args = serde_json::to_value(History {
        file: file(1),
        after: 0,
    });
    let args = args.unwrap();
    let mut asked = tokio::task::JoinSet::new();
    for _ in 0..40 {
        let (state, caller, args) = (world.server.state.clone(), caller.clone(), args.clone());
        asked.spawn(async move { crate::query(&state, &caller, History::NAME, args).await });
    }
    let all = tokio::time::timeout(std::time::Duration::from_secs(20), asked.join_all());
    for versions in all.await.expect("they wait for each other") {
        assert_eq!(versions.unwrap().as_array().unwrap().len(), 1);
    }
    world.server.close().await;
}

/// What fetching a Google copy again asks first, and any import from Google Drive that is
/// repeated. It gives its connection back before the log takes one.
#[tokio::test(flavor = "multi_thread")]
async fn many_repeated_imports_dont_stop_the_server() {
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, open_channel(), vec![]).await;
    let save: String = sqlx::query_scalar(
        "SELECT save_id FROM file_receipts WHERE file_id = $1 AND revision_id = $2",
    )
    .bind(file(1).as_str())
    .bind(made.revision)
    .fetch_one(world.server.state.pool())
    .await
    .unwrap();
    let (caller, _) = world.server.sign_in("mira").await;
    let mut asked = tokio::task::JoinSet::new();
    for _ in 0..40 {
        let (state, caller, save) = (world.server.state.clone(), caller.clone(), save.clone());
        asked.spawn(async move { super::picked::done(&state, &caller, &file(1), &save).await });
    }
    let all = tokio::time::timeout(std::time::Duration::from_secs(20), asked.join_all());
    for saved in all.await.expect("they wait for each other") {
        assert_eq!(saved.unwrap().unwrap().revision, made.revision);
    }
    world.server.close().await;
}

/// Whoever shares a file with a bot lets in those who hold it, and nobody who comes later.
#[tokio::test(flavor = "multi_thread")]
async fn a_bot_shows_a_file_to_nobody_who_does_not_have_it() {
    use aulora_api::{
        access::{BlockUsers, Permission, Permissions},
        bots::{CreateBot, Language, SetGrants, SetToken, SwitchBot, TOKEN_PREFIX, Template},
    };
    let Some(world) = world().await else { return };
    let manage = Permissions::of(&[Permission::ManageBots]).bits();
    world
        .sql(&format!(
            "INSERT INTO roles (id, name, position, permissions)
                VALUES ('makers', 'makers', 1, {manage});
             INSERT INTO member_roles VALUES ('theo', 'makers'), ('vera', 'makers')"
        ))
        .await;
    let new = CreateBot {
        name: "Helper".into(),
        description: None,
        language: Language::Python,
        template: Template::Blank,
    };
    let bot = world.run("owner", new).await.unwrap();
    let grants = SetGrants {
        bot: bot.clone(),
        grants: Permissions::of(&[Permission::ViewChannel]),
        channels: None,
        before: None,
    };
    world.run("owner", grants).await.unwrap();
    let on = SwitchBot {
        bot: bot.clone(),
        enabled: true,
    };
    world.run("owner", on).await.unwrap();
    let account = format!("bot_{bot}");
    let new_token = |letter: &str| SetToken {
        bot: bot.clone(),
        token: format!("{TOKEN_PREFIX}{}", letter.repeat(43)),
    };
    world.run("vera", new_token("v")).await.unwrap();
    let works = "SELECT count(*) FROM bots WHERE token_hash IS NOT NULL";

    // `vera` doesn't have this one, and whoever made it let the bot in all the same.
    let people = vec![person("theo", true), person(&account, false)];
    world.make("mira", 1, FilePlace::Private, people).await;
    assert_eq!(code(world.open("vera", 1).await), Code::NotFound);
    world.open(&account, 1).await.unwrap();
    let look_again = BlockUsers {
        channel: id("open"),
        block: vec![],
        unblock: vec![],
    };
    world.run("owner", look_again).await.unwrap();
    assert_eq!(world.count(works).await, 1);

    // `vera` only sees this one in its channel, and then it isn't there any more.
    let people = vec![person(&account, false)];
    world.make("mira", 2, open_channel(), people).await;
    world.open("vera", 2).await.unwrap();
    let away = Move {
        file: file(2),
        place: FilePlace::Private,
        looked: None,
    };
    world.run("mira", away).await.unwrap();
    assert_eq!(world.count(works).await, 0);

    // `theo` has the first one, so the bot stays there, and not at the other one.
    world.run("theo", new_token("t")).await.unwrap();
    world.open(&account, 1).await.unwrap();
    assert_eq!(code(world.open(&account, 2).await), Code::NotFound);
    world.open("mira", 2).await.unwrap();

    // Whoever is taken off by hand loses the bot too.
    let without = world.share(1, vec![person(&account, false)]).await;
    world.run("mira", without).await.unwrap();
    assert_eq!(world.count(works).await, 0);
    world.server.close().await;
}
