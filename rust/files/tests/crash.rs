//! Real process deaths. This binary runs itself as a child, which stops at a
//! named point and is then killed there.

mod common;

use aulora_files::{Command, Error, Files, Probe};
use common::*;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command as Process, Stdio},
    sync::{Arc, atomic::AtomicI64, atomic::Ordering::SeqCst},
};

const MARK: &str = "AT-CRASHPOINT";

fn hang_at(at: String) -> Probe {
    Arc::new(move |point| {
        let stop = point == at;
        Box::pin(async move {
            if stop {
                println!("\n{MARK}");
                std::future::pending::<()>().await;
            }
        })
    })
}

/// The child. Without its variables it does nothing.
#[tokio::test]
async fn crash_child() {
    let Ok(point) = std::env::var("CRASH_POINT") else {
        return;
    };
    let pool = sqlx::PgPool::connect_with(options(&var("CRASH_DATABASE")))
        .await
        .unwrap();
    let key: Vec<u8> = serde_json::from_str(&var("CRASH_KEY")).unwrap();
    let clock = Arc::new(Manual(AtomicI64::new(var("CRASH_NOW").parse().unwrap())));
    let store = Arc::new(Faults::new(s3(&var("CRASH_BUCKET"))));
    let keys = Arc::new(Keys(key.try_into().unwrap()));
    let files = Files::open(pool.clone(), store, keys, clock, policy())
        .await
        .unwrap()
        .with_probe(hang_at(point));
    match var("CRASH_WORK").as_str() {
        "collect" => {
            files.collect().await.unwrap();
        }
        "restore" => {
            files.verify_restore().await.unwrap();
        }
        // "save:<member token>:<file>:<id>:<base>"
        work => {
            let parts: Vec<_> = work.split(':').collect();
            let actor = aulora_files::Actor::authenticate(&pool, parts[1])
                .await
                .unwrap();
            let base = parts[4].parse().unwrap();
            save(&files, &actor, parts[2], base, parts[3]).await;
        }
    }
    panic!("the child ran past its crash point");
}

/// Run `work` in a child and kill it at `point`.
fn kill_at(env: &Env, point: &str, work: &str) {
    // nosemgrep - the test binary re-runs itself; nothing is decided by it.
    let mut child: Child = Process::new(std::env::current_exe().unwrap())
        .args(["crash_child", "--exact", "--nocapture", "--test-threads=1"])
        .env("CRASH_POINT", point)
        .env("CRASH_WORK", work)
        .env("CRASH_DATABASE", &env.database)
        .env("CRASH_BUCKET", &env.bucket)
        .env("CRASH_KEY", serde_json::to_string(&env.keys.0).unwrap())
        .env("CRASH_NOW", env.clock.0.load(SeqCst).to_string())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let output = BufReader::new(child.stdout.take().unwrap());
    let reached = output.lines().any(|line| line.unwrap() == MARK);
    assert!(reached, "the child never reached {point}");
    child.kill().unwrap();
    let status = child.wait().unwrap();
    assert!(!status.success());
}

/// A file with a moved head, so the crashing save is stale and owes a job.
async fn stale_setup(env: &Env) -> (String, i64) {
    let token = session(&env.pool, "mira").await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    save(&env.files, &mira, F, base, "newer").await;
    (token, base)
}

/// Retry after a death at `point`, and check there is exactly one of each.
async fn retried_once(point: &str, committed: bool) {
    let env = Env::new().await;
    let (token, base) = stale_setup(&env).await;
    kill_at(&env, point, &format!("save:{token}:{F}:lost:{base}"));
    let revisions = env.count("SELECT count(*) FROM file_revisions").await;
    assert_eq!(revisions, if committed { 3 } else { 2 }, "all or nothing");
    let mira = aulora_files::Actor::authenticate(&env.pool, &token)
        .await
        .unwrap();
    let before = env.store.puts.load(SeqCst);
    let receipt = save(&env.files, &mira, F, base, "lost").await;
    let uploads = env.store.puts.load(SeqCst) - before;
    assert_eq!(uploads, usize::from(!committed), "a replay uploads nothing");
    assert_eq!(save(&env.files, &mira, F, base, "lost").await, receipt);
    for (query, expected) in [
        ("SELECT count(*) FROM file_revisions", 3),
        ("SELECT count(*) FROM file_object_refs", 3),
        ("SELECT count(*) FROM file_jobs", 1),
        ("SELECT count(*) FROM file_events", 3),
        ("SELECT count(*) FROM file_receipts", 3),
    ] {
        assert_eq!(env.count(query).await, expected, "{query}");
    }
    env.consistent().await;
    // The dead attempt's stage, if any, goes once its lease does.
    env.clock.advance(DAY);
    env.files.collect().await.unwrap();
    assert_eq!(env.stored().await.len(), 3, "no orphan object");
    env.consistent().await;
    env.drop_database().await;
}

#[tokio::test]
async fn death_before_commit() {
    retried_once("before_commit", false).await;
}

#[tokio::test]
async fn death_after_commit_replays_the_receipt() {
    retried_once("committed", true).await;
}

/// A death around the upload leaves a stage that only collection can end.
async fn abandoned_upload(point: &str, objects: usize) {
    let env = Env::new().await;
    let (token, base) = stale_setup(&env).await;
    kill_at(&env, point, &format!("save:{token}:{F}:lost:{base}"));
    assert_eq!(env.stored().await.len(), 2 + objects);
    assert_eq!(
        env.files.collect().await.unwrap().claimed,
        0,
        "still leased"
    );
    env.clock.advance(DAY);
    let collected = env.files.collect().await.unwrap();
    assert_eq!((collected.claimed, collected.deleted), (1, 1));
    assert_eq!(env.stored().await.len(), 2);
    env.consistent().await;
    env.drop_database().await;
}

#[tokio::test]
async fn death_before_upload() {
    abandoned_upload("staged", 0).await;
}

#[tokio::test]
async fn death_after_upload() {
    abandoned_upload("uploaded", 1).await;
}

/// A claim survives its collector and is finished by the next one.
async fn interrupted_collection(point: &str) {
    let env = Env::new().await;
    env.pad().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let command = Command::Save(over(&mira, F, "abandoned", base));
    let stage = staged(&env.files, &mira, &command, &pdf("abandoned")).await;
    env.clock.advance(DAY);
    kill_at(&env, point, "collect");
    let claimed = "SELECT count(*) FROM file_objects WHERE state='claimed'";
    assert_eq!(env.count(claimed).await, 1);
    let late = env.files.publish(&mira, &command, Some(&stage)).await;
    assert_is!(late, Err(Error::StageLost));
    assert_eq!(env.files.collect().await.unwrap().deleted, 1);
    assert_eq!(env.count(claimed).await, 0);
    assert_eq!(env.stored().await.len(), 1);
    env.consistent().await;
    env.drop_database().await;
}

#[tokio::test]
async fn death_after_claim() {
    interrupted_collection("claimed").await;
}

#[tokio::test]
async fn death_during_deletion() {
    interrupted_collection("deleting").await;
}

/// A death anywhere in a restore leaves the gate closed, and running it again
/// finishes the job.
async fn interrupted_restore(point: &str) {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let command = Command::Save(over(&mira, F, "unfinished", base));
    let stage = staged(&env.files, &mira, &command, &pdf("unfinished")).await;
    env.files.mark_restored().await.unwrap();
    kill_at(&env, point, "restore");
    let write = env.files.publish(&mira, &command, Some(&stage)).await;
    assert_is!(write, Err(Error::Closed));
    assert_eq!(env.files.verify_restore().await.unwrap().verified, 1);
    let late = env.files.publish(&mira, &command, Some(&stage)).await;
    assert_is!(late, Err(Error::StageLost));
    env.consistent().await;
    env.drop_database().await;
}

#[tokio::test]
async fn death_as_a_restore_starts() {
    interrupted_restore("restore_started").await;
}

#[tokio::test]
async fn death_after_a_restore_verifies() {
    interrupted_restore("restore_verified").await;
}

#[tokio::test]
async fn death_as_a_restore_commits() {
    interrupted_restore("restore_reconciling").await;
}
