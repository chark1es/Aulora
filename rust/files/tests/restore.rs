mod common;

use aulora_files::{Choice, Clock, Command, Error, Files, ObjectStore, Resolve, Restored};
use common::*;
use sqlx::AssertSqlSafe;
use std::sync::{Arc, atomic::AtomicI64};

struct Backup {
    env: Env,
    database: String,
    bucket: String,
    /// `(revision, bytes)` for every reference in the database snapshot.
    expected: Vec<(i64, Vec<u8>)>,
    /// The time of that stage, whose lease the restored system still sees as
    /// live: only the restore itself can end it.
    staged_at: i64,
    /// Staged when the database was copied, and never published.
    staged: (Command, aulora_files::Staged),
}

/// A physical copy. Postgres requires the source to have no sessions.
async fn copy_database(env: &Env) -> String {
    let copy = format!("{}_snapshot", env.database);
    within(env.pool.close()).await;
    sqlx::query("SELECT pg_terminate_backend(pid, 30000) FROM pg_stat_activity WHERE datname=$1")
        .bind(&env.database)
        .execute(&env.admin)
        .await
        .unwrap();
    sqlx::query(AssertSqlSafe(format!(
        "CREATE DATABASE {copy} TEMPLATE {}",
        env.database
    )))
    .execute(&env.admin)
    .await
    .unwrap();
    copy
}

async fn copy_bucket(env: &Env) -> String {
    let copy = new_bucket().await;
    let target = s3(&copy);
    for key in env.stored().await {
        let bytes = env.store.get(&key, 1 << 20).await.unwrap().unwrap();
        target.put(&key, bytes).await.unwrap();
    }
    copy
}

impl Backup {
    /// Snapshot Postgres, expire a reference, run collection, then snapshot
    /// the bucket.
    async fn take() -> Self {
        let mut env = Env::new().await;
        let mira = env.actor("mira").await;
        let first = create(&env.files, &mira, F).await;
        let second = save(&env.files, &mira, F, first, "two").await.revision;
        let head = save(&env.files, &mira, F, second, "head").await.revision;
        let stale = save(&env.files, &mira, F, second, "stale").await.revision;
        env.clock.advance(31 * DAY);
        let command = Command::Save(over(&mira, F, "unfinished", head));
        let staged_at = env.clock.now_ms();
        let stage = staged(&env.files, &mira, &command, &pdf("unfinished")).await;
        let mut expected = Vec::new();
        for revision in [first, second, head, stale] {
            expected.push((revision, bytes(&env.files, &mira, F, revision).await));
        }
        let backup = env.files.begin_backup().await.unwrap();
        let database = copy_database(&env).await;
        env.reconnect().await;
        // After the database snapshot the original moves on.
        assert_eq!(env.files.expire().await.unwrap().revisions, [first]);
        env.clock.advance(DAY);
        assert_eq!(env.files.collect().await.unwrap().claimed, 0);
        let bucket = copy_bucket(&env).await;
        env.files.finish_backup(backup).await.unwrap();
        // The abandoned stage goes; the expired object waits out its period,
        // then goes too.
        assert_eq!(env.files.collect().await.unwrap().deleted, 1);
        env.clock.advance(BACKUP_DAYS * DAY);
        assert_eq!(env.files.collect().await.unwrap().deleted, 1);
        assert_eq!(env.stored().await.len(), 3);
        env.consistent().await;
        Self {
            env,
            database,
            bucket,
            expected,
            staged_at,
            staged: (command, stage),
        }
    }

    async fn restored(&self) -> (sqlx::PgPool, Files<Faults>) {
        let pool = sqlx::PgPool::connect_with(options(&self.database))
            .await
            .unwrap();
        let files = Files::open(
            pool.clone(),
            Arc::new(Faults::new(s3(&self.bucket))),
            self.env.keys.clone(),
            Arc::new(Manual(AtomicI64::new(self.staged_at))),
            policy(),
        )
        .await
        .unwrap();
        (pool, files)
    }

    async fn drop_all(self, pool: sqlx::PgPool) {
        within(pool.close()).await;
        sqlx::query(AssertSqlSafe(format!(
            "DROP DATABASE {} WITH (FORCE)",
            self.database
        )))
        .execute(&self.env.admin)
        .await
        .unwrap();
        self.env.drop_database().await;
    }
}

/// A key of our shape that the database has never heard of.
const SURPLUS: &str = "o/0123456789abcdef0123456789abcdef";

#[tokio::test]
async fn every_referenced_key_and_digest_restores() {
    let backup = Backup::take().await;
    let (pool, files) = backup.restored().await;
    let store = s3(&backup.bucket);
    store.put(SURPLUS, b"surplus".to_vec()).await.unwrap();
    store.put("o/not-ours", b"kept".to_vec()).await.unwrap();
    files.mark_restored().await.unwrap();
    let restored = files.verify_restore().await.unwrap();
    let expected = Restored {
        verified: 4,
        surplus: 1,
        foreign: vec!["o/not-ours".into()],
        lost: 0,
    };
    assert_eq!(restored, expected);
    let mira = actor(&pool, "mira").await;
    for (revision, expected) in &backup.expected {
        assert_eq!(&bytes(&files, &mira, F, *revision).await, expected);
    }
    // The snapshot's stage and the surplus go at once; nothing else does.
    assert_eq!(files.collect().await.unwrap().deleted, 2);
    for (revision, expected) in &backup.expected {
        assert_eq!(&bytes(&files, &mira, F, *revision).await, expected);
    }
    assert_eq!(files.sweep().await.unwrap().foreign, ["o/not-ours"]);
    assert!(store.get("o/not-ours", 16).await.unwrap().is_some());
    backup.drop_all(pool).await;
}

#[tokio::test]
async fn a_restore_ends_every_stage_for_good() {
    let backup = Backup::take().await;
    let (pool, files) = backup.restored().await;
    files.mark_restored().await.unwrap();
    files.verify_restore().await.unwrap();
    let mira = actor(&pool, "mira").await;
    let (command, stage) = &backup.staged;
    let mut command = command.clone();
    let Command::Save(save) = &mut command else {
        unreachable!()
    };
    save.epoch = mira.epoch;
    let content = pdf("unfinished");
    // The stage's lease is live by this clock, and stays so if it steps back.
    assert_is!(
        files.publish(&mira, &command, Some(stage)).await,
        Err(Error::StageLost)
    );
    assert_is!(files.renew(&mira, stage).await, Err(Error::StageLost));
    assert_is!(
        files.upload(&mira, stage, &content).await,
        Err(Error::StageLost)
    );
    let states = "SELECT DISTINCT state FROM file_objects WHERE save_id='unfinished'";
    let state: String = sqlx::query_scalar(states).fetch_one(&pool).await.unwrap();
    assert_eq!(state, "void");
    for back in ["staged", "verified", "live"] {
        let change = format!("UPDATE file_objects SET state='{back}' WHERE state='void'");
        assert!(
            sqlx::query(AssertSqlSafe(change))
                .execute(&pool)
                .await
                .is_err(),
            "{back}"
        );
    }
    backup.drop_all(pool).await;
}

#[tokio::test]
async fn a_live_system_is_not_mistaken_for_a_restored_one() {
    let env = Env::new().await;
    let backup = env.files.begin_backup().await.unwrap();
    assert_is!(env.files.verify_restore().await, Err(Error::Invalid(_)));
    let open = "SELECT count(*) FROM file_backups WHERE finished_at IS NULL";
    assert_eq!(env.count(open).await, 1);
    env.files.finish_backup(backup).await.unwrap();
    env.drop_database().await;
}

/// Refused, and everything that changes state stays off.
async fn refused(files: &Files<Faults>, pool: &sqlx::PgPool, altered: bool) {
    let Err(Error::Losses(losses)) = files.verify_restore().await else {
        panic!("it went through");
    };
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].altered, altered);
    let mira = actor(pool, "mira").await;
    let write = files
        .create(&mira, new_file(&mira, FREE), &pdf("new"))
        .await;
    assert_is!(write, Err(Error::Closed));
    assert_is!(files.collect().await, Err(Error::Closed));
    assert_is!(files.sweep().await, Err(Error::Closed));
    assert_is!(files.expire().await, Err(Error::Closed));
}

/// Put bytes at a key that may be taken: the store refuses to overwrite.
async fn replace(store: &aulora_files::S3, key: &str, bytes: Vec<u8>) {
    store.delete(key).await.unwrap();
    store.put(key, bytes).await.unwrap();
}

#[tokio::test]
async fn a_missing_key_or_altered_object_is_refused() {
    let backup = Backup::take().await;
    let (pool, files) = backup.restored().await;
    files.mark_restored().await.unwrap();
    let store = s3(&backup.bucket);
    let keys: Vec<String> =
        sqlx::query_scalar("SELECT object_key FROM file_object_refs ORDER BY object_key")
            .fetch_all(&pool)
            .await
            .unwrap();
    let original = store.get(&keys[0], 1 << 20).await.unwrap().unwrap();
    store.delete(&keys[0]).await.unwrap();
    refused(&files, &pool, false).await;

    let mut flipped = original.clone();
    *flipped.last_mut().unwrap() ^= 1;
    replace(&store, &keys[0], flipped).await;
    refused(&files, &pool, true).await;

    // Damaged where the version of its key is written.
    let mut unknown = original.clone();
    unknown[5] ^= 1;
    replace(&store, &keys[0], unknown).await;
    refused(&files, &pool, true).await;

    // A whole, authentic object under the wrong key.
    let other = store.get(&keys[1], 1 << 20).await.unwrap().unwrap();
    replace(&store, &keys[0], other).await;
    refused(&files, &pool, true).await;

    replace(&store, &keys[0], original).await;
    assert_eq!(files.verify_restore().await.unwrap().verified, 4);
    backup.drop_all(pool).await;
}

#[tokio::test]
async fn losses_are_all_named_and_only_an_acceptance_of_all_opens_the_gate() {
    let backup = Backup::take().await;
    let (pool, files) = backup.restored().await;
    files.mark_restored().await.unwrap();
    let store = s3(&backup.bucket);
    let object = async |revision: i64| -> String {
        sqlx::query_scalar("SELECT object_key FROM file_object_refs WHERE revision_id=$1")
            .bind(revision)
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    let [first, second, head, stale] = [0, 1, 2, 3].map(|i| backup.expected[i].0);
    let (old, current) = (object(first).await, object(head).await);
    store.delete(&old).await.unwrap();
    replace(&store, &current, b"something else".to_vec()).await;
    let mut losses = vec![(old.clone(), first, false), (current.clone(), head, true)];
    losses.sort();
    // Naming one of them, or a file that is fine, changes nothing.
    for accepted in [vec![], vec![old.clone()], vec![object(second).await]] {
        let Err(Error::Losses(found)) = files.accept_losses(&accepted).await else {
            panic!("it went through");
        };
        let named = found
            .iter()
            .map(|l| (l.key.clone(), l.revisions[0], l.altered));
        assert_eq!(named.collect::<Vec<_>>(), losses);
        assert!(found.iter().all(|l| l.file == F && l.current == l.altered));
    }
    // One that is fine isn't given up, whatever was accepted.
    let accepted = [old, current, object(second).await];
    let restored = files.accept_losses(&accepted).await.unwrap();
    assert_eq!((restored.verified, restored.lost), (2, 2));

    let mira = actor(&pool, "mira").await;
    let history = files.history(&mira, F, 0).await.unwrap();
    let lost: Vec<i64> = history.iter().filter(|r| r.lost).map(|r| r.id).collect();
    assert_eq!(lost, [first, head]);
    assert!(history.iter().all(|r| r.lost != r.retained));
    assert_is!(files.bytes(&mira, F, head).await, Err(Error::Lost));
    for (revision, expected) in &backup.expected {
        if ![first, head].contains(revision) {
            assert_eq!(&bytes(&files, &mira, F, *revision).await, expected);
        }
    }
    // A conflict can't be settled with what is lost, and can with the other side.
    let open = files.conflicts(&mira, F).await.unwrap();
    assert_eq!(open[0].tip, stale);
    let resolve = |save: &str, choice| Resolve {
        file: F.into(),
        save: save.into(),
        epoch: mira.epoch,
        conflict: open[0].id,
        head,
        tip: stale,
        choice,
    };
    let kept = files.resolve(&mira, resolve("r1", Choice::Head), None);
    assert_is!(kept.await, Err(Error::Lost));
    let other = files.resolve(&mira, resolve("r2", Choice::Branch), None);
    let settled = other.await.unwrap().revision;
    // And everybody can save again.
    save(&files, &mira, F, settled, "after").await;
    // What was left under the altered key goes in its time.
    files.collect().await.unwrap();
    assert!(store.get(&accepted[1], 64).await.unwrap().is_some());
    backup.drop_all(pool).await;
}

/// A restore that has verified and not yet reconciled.
async fn verified_restore(env: &Env) -> (Arc<Pause>, Running) {
    env.files.mark_restored().await.unwrap();
    let pause = Pause::at("restore_verified");
    let held = env.files.clone().with_probe(pause.probe());
    let running = tokio::spawn(async move { held.verify_restore().await });
    pause.reached().await;
    (pause, running)
}

type Running = tokio::task::JoinHandle<Result<Restored, Error>>;

#[tokio::test]
async fn a_restore_another_run_finished_changes_nothing() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let (pause, late) = verified_restore(&env).await;
    env.files.verify_restore().await.unwrap();
    // The system is live again.
    env.files.begin_backup().await.unwrap();
    let command = Command::Save(over(&mira, F, "live", base));
    let stage = staged(&env.files, &mira, &command, &pdf("live")).await;
    pause.release();
    assert_is!(within(late).await.unwrap(), Err(Error::Invalid(_)));
    let open = "SELECT count(*) FROM file_backups WHERE finished_at IS NULL";
    assert_eq!(env.count(open).await, 1, "the new backup was ended");
    let published = env.files.publish(&mira, &command, Some(&stage)).await;
    assert!(published.is_ok(), "the new stage was voided: {published:?}");
    env.drop_database().await;
}

#[tokio::test]
async fn a_restore_marked_anew_refuses_the_older_run() {
    let env = Env::new().await;
    let (pause, late) = verified_restore(&env).await;
    env.files.mark_restored().await.unwrap();
    pause.release();
    assert_is!(within(late).await.unwrap(), Err(Error::Invalid(_)));
    let marked = "SELECT count(*) FROM file_gate WHERE restored AND NOT writes_open";
    assert_eq!(env.count(marked).await, 1, "the older run reopened");
    env.files.verify_restore().await.unwrap();
    env.drop_database().await;
}
