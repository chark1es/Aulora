//! Expiry against whatever else holds a file's head. Expiry takes its snapshot
//! before it gets the head lock, so each case checks that it then judges by what
//! the holder committed. The database is padded: on a tiny one, page-level
//! predicate locks abort expiry by accident.

mod common;

use aulora_files::{Actor, Choice, Error, Files, Hold};
use common::*;

/// r1 <- r2 <- r3 (head), all old enough to expire.
struct Line {
    env: Env,
    mira: Actor,
    one: i64,
    two: i64,
    head: i64,
}

impl Line {
    async fn new() -> Self {
        let env = Env::new().await;
        env.pad().await;
        let mira = env.actor("mira").await;
        let one = create(&env.files, &mira, F).await;
        let two = save(&env.files, &mira, F, one, "two").await.revision;
        let head = save(&env.files, &mira, F, two, "three").await.revision;
        env.clock.advance(31 * DAY);
        Self {
            env,
            mira,
            one,
            two,
            head,
        }
    }

    /// Hold `other` at `point` with the head locked, let expiry line up behind
    /// it, then let both finish. Returns what expired.
    async fn expire_behind<T: Send + 'static>(
        &self,
        point: &'static str,
        other: impl FnOnce(Files<Faults>, Actor) -> tokio::task::JoinHandle<T>,
    ) -> (Vec<i64>, T) {
        let pause = Pause::at(point);
        let holder = other(
            self.env.files.clone().with_probe(pause.probe()),
            self.mira.clone(),
        );
        pause.reached().await;
        let files = self.env.files.clone();
        let expiring = tokio::spawn(async move { files.expire().await });
        self.env.blocked().await;
        pause.release();
        let held = within(holder).await.unwrap();
        let mut expired = within(expiring).await.unwrap().unwrap().revisions;
        expired.sort_unstable();
        (expired, held)
    }

    async fn done(self) {
        self.env.consistent().await;
        self.env.drop_database().await;
    }
}

#[tokio::test]
async fn a_branch_that_just_opened_keeps_its_base() {
    let line = Line::new().await;
    let one = line.one;
    let (expired, stale) = line
        .expire_behind("before_commit", |files, mira| {
            tokio::spawn(async move { save(&files, &mira, F, one, "stale").await })
        })
        .await;
    assert!(stale.is_sibling());
    assert_eq!(expired, [line.two]);
    bytes(&line.env.files, &line.mira, F, line.one).await;
    line.done().await;
}

#[tokio::test]
async fn a_branch_that_just_grew_keeps_all_of_itself() {
    let line = Line::new().await;
    let stale = save(&line.env.files, &line.mira, F, line.one, "stale").await;
    let tip = stale.revision;
    line.env.clock.advance(31 * DAY);
    let (expired, grown) = line
        .expire_behind("before_commit", |files, mira| {
            tokio::spawn(async move { save(&files, &mira, F, tip, "grown").await })
        })
        .await;
    assert_eq!(expired, [line.two]);
    for revision in [line.one, tip, grown.revision] {
        bytes(&line.env.files, &line.mira, F, revision).await;
    }
    line.done().await;
}

#[tokio::test]
async fn a_resolution_just_made_is_judged() {
    let line = Line::new().await;
    let stale = save(&line.env.files, &line.mira, F, line.one, "stale").await;
    let at = At {
        conflict: stale.conflict.unwrap(),
        head: line.head,
        tip: stale.revision,
    };
    line.env.clock.advance(31 * DAY);
    let (expired, resolved) = line
        .expire_behind("before_commit", |files, mira| {
            let command = resolution(&mira, F, "resolve", at, Choice::Branch);
            tokio::spawn(async move { files.resolve(&mira, command, None).await.unwrap() })
        })
        .await;
    // Both tips were superseded just now. The base is free.
    assert_eq!(expired, [line.one, line.two]);
    for revision in [line.head, stale.revision, resolved.revision] {
        bytes(&line.env.files, &line.mira, F, revision).await;
    }
    line.done().await;
}

#[tokio::test]
async fn a_hold_just_placed_holds() {
    let line = Line::new().await;
    let one = line.one;
    let (expired, held) = line
        .expire_behind("before_hold_commit", |files, _| {
            tokio::spawn(async move { files.hold(F, one, Hold::OpenGap, "gap").await })
        })
        .await;
    held.unwrap();
    assert_eq!(expired, [line.two]);
    bytes(&line.env.files, &line.mira, F, line.one).await;
    line.done().await;
}

#[tokio::test]
async fn a_hold_just_released_no_longer_holds() {
    let line = Line::new().await;
    let one = line.one;
    let files = &line.env.files;
    files.hold(F, one, Hold::OpenGap, "gap").await.unwrap();
    let (expired, released) = line
        .expire_behind("before_hold_commit", |files, _| {
            tokio::spawn(async move { files.release(one, Hold::OpenGap, "gap").await })
        })
        .await;
    released.unwrap();
    assert_eq!(expired, [line.one, line.two]);
    let gone = line.env.files.bytes(&line.mira, F, one).await;
    assert_is!(gone, Err(Error::Gone));
    line.done().await;
}

#[tokio::test]
async fn two_expiries_expire_once() {
    let line = Line::new().await;
    let (second, first) = line
        .expire_behind("before_expiry_commit", |files, _| {
            tokio::spawn(async move { files.expire().await.unwrap().revisions })
        })
        .await;
    assert_eq!(first.len(), 2);
    assert_eq!(second, Vec::<i64>::new());
    let logged = "SELECT count(*) FROM file_expiries";
    assert_eq!(line.env.count(logged).await, 2);
    line.done().await;
}
