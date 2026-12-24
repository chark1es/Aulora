mod common;

use aulora_files::{Choice, Error, Files, Hold, Policy};
use common::*;
use std::time::Duration;

async fn key(env: &Env, revision: i64) -> String {
    sqlx::query_scalar("SELECT object_key FROM revisions WHERE id=$1")
        .bind(revision)
        .fetch_one(&env.pool)
        .await
        .unwrap()
}

/// Expire, then collect once the backup period has passed. Returns what
/// expired and the keys that left the bucket.
async fn run_retention(env: &Env) -> (Vec<i64>, Vec<String>) {
    let mut expired = env.files.expire().await.unwrap();
    expired.sort_unstable();
    let before = env.stored().await;
    // Unreferenced, but a backup may still name it.
    env.clock.advance(BACKUP_DAYS * DAY - 1);
    env.files.collect().await.unwrap();
    assert_eq!(env.stored().await.len(), before.len());
    env.clock.advance(1);
    env.files.collect().await.unwrap();
    let after = env.stored().await;
    let gone = before.into_iter().filter(|k| !after.contains(k)).collect();
    env.consistent().await;
    (expired, gone)
}

async fn keys(env: &Env, revisions: &[i64]) -> Vec<String> {
    let mut all = Vec::new();
    for revision in revisions {
        all.push(key(env, *revision).await);
    }
    all.sort();
    all
}

#[tokio::test]
async fn short_retention_is_refused() {
    let week = Duration::from_millis(7 * DAY as u64);
    let short = Duration::from_millis((30 * DAY - 1) as u64);
    for retention in [Duration::ZERO, week, short] {
        assert!(matches!(
            Policy::new(Some(retention), week),
            Err(Error::Invalid(_))
        ));
    }
    assert!(Policy::new(None, Duration::from_secs(60)).is_err());
    assert!(Policy::new(Some(Duration::from_millis(30 * DAY as u64)), week).is_ok());
}

#[tokio::test]
async fn versions_are_kept_unless_retention_is_set() {
    let week = Duration::from_millis(7 * DAY as u64);
    let env = Env::with(Policy::new(None, week).unwrap()).await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, "f").await;
    save(&env.files, &mira, "f", base, "two").await;
    env.clock.advance(10_000 * DAY);
    assert!(env.files.expire().await.unwrap().is_empty());
    env.drop_database().await;
}

#[tokio::test]
async fn an_unresolved_branch_keeps_all_it_needs() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let files: &Files<Faults> = &env.files;
    let first = create(files, &mira, "f").await;
    let base = save(files, &mira, "f", first, "base").await.revision;
    let middle = save(files, &mira, "f", base, "middle").await.revision;
    let stale = save(files, &mira, "f", base, "stale").await;
    let tip = save(files, &mira, "f", stale.revision, "tip").await;
    let head = save(files, &mira, "f", middle, "head").await.revision;

    env.clock.advance(31 * DAY);
    let (expired, gone) = run_retention(&env).await;
    // Only main-line history: not the head, the branch or its base.
    assert_eq!(expired, [first, middle]);
    let mut gone = gone;
    gone.sort();
    assert_eq!(gone, keys(&env, &[first, middle]).await);
    for revision in [base, stale.revision, tip.revision, head] {
        bytes(files, &mira, "f", revision).await;
    }
    let lost = files.bytes(&mira, "f", first).await;
    assert!(matches!(lost, Err(Error::Gone)));
    let history = files.history(&mira, "f", 0).await.unwrap();
    assert_eq!(history.len(), 6, "history outlives the bytes");

    let at = (tip.conflict.unwrap(), head, tip.revision);
    let command = resolution(&mira, "f", "resolve", at, Choice::Head);
    let resolved = files.resolve(&mira, command, None).await.unwrap().revision;
    // The base and the branch are free now; the tip was superseded just now.
    let (expired, mut gone) = run_retention(&env).await;
    assert_eq!(expired, [base, stale.revision]);
    gone.sort();
    assert_eq!(gone, keys(&env, &[base, stale.revision]).await);
    env.clock.advance(30 * DAY);
    let (expired, gone) = run_retention(&env).await;
    assert_eq!(expired, [tip.revision, head]);
    // The head's bytes are the resolution's too, so only the tip's go.
    assert_eq!(gone, keys(&env, &[tip.revision]).await);
    bytes(files, &mira, "f", resolved).await;
    assert_eq!(env.count("SELECT count(*) FROM expiries").await, 6);
    env.drop_database().await;
}

#[tokio::test]
async fn a_revision_is_not_expired_before_thirty_days() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let first = create(&env.files, &mira, "f").await;
    // It stays the head for a long time, then moves.
    env.clock.advance(100 * DAY);
    save(&env.files, &mira, "f", first, "two").await;
    env.clock.advance(30 * DAY - 1);
    assert!(env.files.expire().await.unwrap().is_empty());
    env.clock.advance(1);
    assert_eq!(env.files.expire().await.unwrap(), [first]);
    env.drop_database().await;
}

#[tokio::test]
async fn holds_protect_what_later_slices_need() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let first = create(&env.files, &mira, "f").await;
    let second = save(&env.files, &mira, "f", first, "two").await.revision;
    save(&env.files, &mira, "f", second, "three").await;
    let files = &env.files;
    for (reason, holder) in [
        (Hold::OpenGap, "gap"),
        (Hold::CommonBase, "link"),
        (Hold::PendingDelivery, "job"),
    ] {
        files.hold("f", first, reason, holder).await.unwrap();
    }
    env.clock.advance(31 * DAY);
    assert_eq!(files.expire().await.unwrap(), [second]);
    files.release(first, Hold::OpenGap, "gap").await.unwrap();
    files
        .release(first, Hold::CommonBase, "link")
        .await
        .unwrap();
    assert!(files.expire().await.unwrap().is_empty());
    files
        .release(first, Hold::PendingDelivery, "job")
        .await
        .unwrap();
    assert_eq!(files.expire().await.unwrap(), [first]);
    let late = files.hold("f", first, Hold::OpenGap, "gap").await;
    assert!(matches!(late, Err(Error::Gone)));
    env.drop_database().await;
}

#[tokio::test]
async fn nothing_is_deleted_during_a_backup() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let first = create(&env.files, &mira, "f").await;
    save(&env.files, &mira, "f", first, "two").await;
    env.clock.advance(31 * DAY);
    env.files.expire().await.unwrap();
    env.clock.advance(BACKUP_DAYS * DAY);
    let one = env.files.begin_backup().await.unwrap();
    let two = env.files.begin_backup().await.unwrap();
    env.files.finish_backup(one).await.unwrap();
    assert_eq!(env.files.collect().await.unwrap().claimed, 0);
    assert_eq!(env.stored().await.len(), 2);
    env.files.finish_backup(two).await.unwrap();
    assert_eq!(env.files.collect().await.unwrap().deleted, 1);
    env.drop_database().await;
}

#[tokio::test]
async fn a_backup_that_starts_after_a_claim_still_defers_deletion() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let first = create(&env.files, &mira, "f").await;
    save(&env.files, &mira, "f", first, "two").await;
    env.clock.advance(31 * DAY);
    env.files.expire().await.unwrap();
    env.clock.advance(BACKUP_DAYS * DAY);
    let pause = Pause::at("claimed");
    let held = env.files.clone().with_probe(pause.probe());
    let collecting = tokio::spawn(async move { held.collect().await });
    pause.reached().await;
    let backup = env.files.begin_backup().await.unwrap();
    pause.release();
    let collected = within(collecting).await.unwrap().unwrap();
    assert_eq!((collected.claimed, collected.deleted), (1, 0));
    env.files.finish_backup(backup).await.unwrap();
    assert_eq!(env.files.collect().await.unwrap().deleted, 1);
    env.drop_database().await;
}
