mod common;

use aulora_files::{Choice, Command, Error, Files, Hold, ObjectStore, Policy};
use common::*;
use sqlx::AssertSqlSafe;
use std::time::Duration;

async fn key(env: &Env, revision: i64) -> String {
    sqlx::query_scalar("SELECT object_key FROM file_revisions WHERE id=$1")
        .bind(revision)
        .fetch_one(&env.pool)
        .await
        .unwrap()
}

/// Expire, then collect once the backup period has passed. Returns what
/// expired and the keys that left the bucket.
async fn run_retention(env: &Env) -> (Vec<i64>, Vec<String>) {
    let mut expired = env.files.expire().await.unwrap().revisions;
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
        assert_is!(Policy::new(Some(retention), week), Err(Error::Invalid(_)));
    }
    assert!(Policy::new(None, Duration::from_secs(60)).is_err());
    assert!(Policy::new(Some(Duration::from_millis(30 * DAY as u64)), week).is_ok());
}

#[tokio::test]
async fn versions_are_kept_unless_retention_is_set() {
    let week = Duration::from_millis(7 * DAY as u64);
    let env = Env::with(Policy::new(None, week).unwrap()).await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    save(&env.files, &mira, F, base, "two").await;
    env.clock.advance(10_000 * DAY);
    assert!(env.files.expire().await.unwrap().revisions.is_empty());
    env.drop_database().await;
}

#[tokio::test]
async fn an_unresolved_branch_keeps_all_it_needs() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let files: &Files<Faults> = &env.files;
    let first = create(files, &mira, F).await;
    let base = save(files, &mira, F, first, "base").await.revision;
    let middle = save(files, &mira, F, base, "middle").await.revision;
    let stale = save(files, &mira, F, base, "stale").await;
    let tip = save(files, &mira, F, stale.revision, "tip").await;
    let head = save(files, &mira, F, middle, "head").await.revision;

    env.clock.advance(31 * DAY);
    let (expired, gone) = run_retention(&env).await;
    // Only main-line history: not the head, the branch or its base.
    assert_eq!(expired, [first, middle]);
    let mut gone = gone;
    gone.sort();
    assert_eq!(gone, keys(&env, &[first, middle]).await);
    for revision in [base, stale.revision, tip.revision, head] {
        bytes(files, &mira, F, revision).await;
    }
    let lost = files.bytes(&mira, F, first).await;
    assert_is!(lost, Err(Error::Gone));
    let history = files.history(&mira, F, 0).await.unwrap();
    assert_eq!(history.len(), 6, "history outlives the bytes");

    let at = At {
        conflict: tip.conflict.unwrap(),
        head,
        tip: tip.revision,
    };
    let command = resolution(&mira, F, "resolve", at, Choice::Head);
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
    bytes(files, &mira, F, resolved).await;
    assert_eq!(env.count("SELECT count(*) FROM file_expiries").await, 6);
    env.drop_database().await;
}

#[tokio::test]
async fn a_revision_is_not_expired_before_thirty_days() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let first = create(&env.files, &mira, F).await;
    // It stays the head for a long time, then moves.
    env.clock.advance(100 * DAY);
    save(&env.files, &mira, F, first, "two").await;
    env.clock.advance(30 * DAY - 1);
    assert!(env.files.expire().await.unwrap().revisions.is_empty());
    env.clock.advance(1);
    assert_eq!(env.files.expire().await.unwrap().revisions, [first]);
    env.drop_database().await;
}

#[tokio::test]
async fn holds_protect_what_later_slices_need() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let first = create(&env.files, &mira, F).await;
    let second = save(&env.files, &mira, F, first, "two").await.revision;
    save(&env.files, &mira, F, second, "three").await;
    let files = &env.files;
    for (reason, holder) in [
        (Hold::OpenGap, "gap"),
        (Hold::CommonBase, "link"),
        (Hold::PendingDelivery, "job"),
    ] {
        files.hold(F, first, reason, holder).await.unwrap();
    }
    env.clock.advance(31 * DAY);
    assert_eq!(files.expire().await.unwrap().revisions, [second]);
    files.release(first, Hold::OpenGap, "gap").await.unwrap();
    files
        .release(first, Hold::CommonBase, "link")
        .await
        .unwrap();
    assert!(files.expire().await.unwrap().revisions.is_empty());
    files
        .release(first, Hold::PendingDelivery, "job")
        .await
        .unwrap();
    assert_eq!(files.expire().await.unwrap().revisions, [first]);
    let late = files.hold(F, first, Hold::OpenGap, "gap").await;
    assert_is!(late, Err(Error::Gone));
    env.drop_database().await;
}

#[tokio::test]
async fn nothing_is_deleted_during_a_backup() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let first = create(&env.files, &mira, F).await;
    save(&env.files, &mira, F, first, "two").await;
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
    env.pad().await;
    let mira = env.actor("mira").await;
    let first = create(&env.files, &mira, F).await;
    save(&env.files, &mira, F, first, "two").await;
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

/// Two abandoned uploads, both past their leases.
async fn abandoned() -> Env {
    let env = Env::new().await;
    env.pad().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    for id in ["a", "b"] {
        let command = Command::Save(over(&mira, F, id, base));
        staged(&env.files, &mira, &command, &pdf(id)).await;
    }
    env.clock.advance(DAY);
    env
}

#[tokio::test]
async fn a_backup_waits_out_one_deletion_and_stops_the_next() {
    let env = abandoned().await;
    let pause = Pause::at("deleting");
    let held = env.files.clone().with_probe(pause.probe());
    let collecting = tokio::spawn(async move { held.collect().await });
    pause.reached().await;
    let files = env.files.clone();
    let backup = tokio::spawn(async move { files.begin_backup().await });
    env.blocked().await;
    pause.release();
    let backup = within(backup).await.unwrap().unwrap();
    let collected = within(collecting).await.unwrap().unwrap();
    assert_eq!((collected.claimed, collected.deleted), (2, 1));
    assert_eq!(env.stored().await.len(), 2);
    env.files.finish_backup(backup).await.unwrap();
    assert_eq!(env.files.collect().await.unwrap().deleted, 1);
    env.drop_database().await;
}

#[tokio::test]
async fn a_gate_closed_after_the_claim_stops_deletion() {
    let env = abandoned().await;
    let pause = Pause::at("claimed");
    let held = env.files.clone().with_probe(pause.probe());
    let collecting = tokio::spawn(async move { held.collect().await });
    pause.reached().await;
    env.files.mark_restored().await.unwrap();
    pause.release();
    assert_is!(within(collecting).await.unwrap(), Err(Error::Closed));
    assert_eq!(env.stored().await.len(), 3);
    env.drop_database().await;
}

#[tokio::test]
async fn a_sweep_rechecks_before_each_deletion() {
    let env = abandoned().await;
    assert_eq!(env.files.collect().await.unwrap().deleted, 2);
    // Both uploads turn up again, late.
    let keys: Vec<String> =
        sqlx::query_scalar("SELECT key FROM file_objects WHERE state='deleted'")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    for key in keys {
        env.store.inner.put(&key, vec![1]).await.unwrap();
    }
    let pause = Pause::at("sweeping");
    let held = env.files.clone().with_probe(pause.probe());
    let sweeping = tokio::spawn(async move { held.sweep().await });
    pause.reached().await;
    let backup = env.files.begin_backup().await.unwrap();
    pause.release();
    assert_eq!(within(sweeping).await.unwrap().unwrap().deleted, 0);
    assert_eq!(env.stored().await.len(), 3);
    env.files.finish_backup(backup).await.unwrap();
    assert_eq!(env.files.sweep().await.unwrap().deleted, 2);
    env.drop_database().await;
}

/// A second handle whose connections default to `REPEATABLE READ`.
async fn repeatable(env: &Env) -> Files<Faults> {
    let settings = [("default_transaction_isolation", "repeatable\\ read")];
    let pool = sqlx::PgPool::connect_with(options(&env.database).options(settings))
        .await
        .unwrap();
    let default: String = sqlx::query_scalar("SHOW default_transaction_isolation")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(default, "repeatable read");
    let (store, keys, clock) = (env.store.clone(), env.keys.clone(), env.clock.clone());
    Files::open(pool, store, keys, clock, policy())
        .await
        .unwrap()
}

/// Start `collect`, held at `claimed` if `claim_first`, then let a backup that
/// holds the lock commit while the collector waits for it.
async fn backup_commits_under(claim_first: bool) {
    let env = abandoned().await;
    let collector = repeatable(&env).await;
    let claimed = Pause::at("claimed");
    let collector = collector.with_probe(claimed.probe());
    let backing = Pause::at("before_backup_commit");
    let files = env.files.clone().with_probe(backing.probe());
    let (collecting, backup) = if claim_first {
        let collecting = tokio::spawn(async move { collector.collect().await });
        claimed.reached().await;
        let backup = tokio::spawn(async move { files.begin_backup().await });
        backing.reached().await;
        claimed.release();
        (collecting, backup)
    } else {
        let backup = tokio::spawn(async move { files.begin_backup().await });
        backing.reached().await;
        claimed.release();
        (
            tokio::spawn(async move { collector.collect().await }),
            backup,
        )
    };
    env.blocked().await;
    backing.release();
    within(backup).await.unwrap().unwrap();
    let collected = within(collecting).await.unwrap().unwrap();
    // What was claimed before the backup began stays claimed, and no more.
    let claimed = if claim_first { 2 } else { 0 };
    assert_eq!(
        (collected.claimed, collected.deleted),
        (claimed, 0),
        "{collected:?}"
    );
    assert_eq!(env.stored().await.len(), 3);
    env.drop_database().await;
}

#[tokio::test]
async fn a_repeatable_read_pool_still_sees_the_backup_before_deleting() {
    backup_commits_under(true).await;
}

#[tokio::test]
async fn a_repeatable_read_pool_still_sees_the_backup_before_claiming() {
    backup_commits_under(false).await;
}

/// Make expiring `file` fail with `code`, every time.
async fn refuse_expiry(env: &Env, file: &str, code: &str) {
    sqlx::raw_sql(AssertSqlSafe(format!(
        "CREATE OR REPLACE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS
         $$ BEGIN RAISE EXCEPTION USING ERRCODE='{code}', MESSAGE='injected'; END $$;
         CREATE OR REPLACE TRIGGER refuse BEFORE DELETE ON file_object_refs FOR EACH ROW
         WHEN (OLD.file_id='{file}') EXECUTE FUNCTION refuse()"
    )))
    .execute(&env.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_busy_file_is_skipped_and_reported() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    // `G` sorts before `F`, so the busy file comes first.
    let mut firsts = Vec::new();
    for file in [G, F] {
        let first = create(&env.files, &mira, file).await;
        save(&env.files, &mira, file, first, "two").await;
        firsts.push(first);
    }
    env.clock.advance(31 * DAY);
    refuse_expiry(&env, G, "40001").await;
    let expired = env.files.expire().await.unwrap();
    assert_eq!(expired.revisions, [firsts[1]]);
    assert_eq!(expired.busy, [G]);
    // Any other failure still surfaces.
    refuse_expiry(&env, G, "XX000").await;
    assert_is!(env.files.expire().await, Err(Error::Db(_)));
    env.drop_database().await;
}
