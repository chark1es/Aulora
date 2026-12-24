mod common;

use aulora_files::{Command, Error, Files, ObjectStore, Restored};
use common::*;
use std::sync::Arc;

struct Backup {
    env: Env,
    database: String,
    bucket: String,
    /// `(revision, bytes)` for every reference in the database snapshot.
    expected: Vec<(i64, Vec<u8>)>,
    /// Staged when the database was copied, and never published.
    staged: (Command, aulora_files::Staged),
}

/// A physical copy. Postgres requires the source to have no sessions.
async fn copy_database(env: &Env) -> String {
    let copy = format!("{}_snapshot", env.database);
    env.pool.close().await;
    sqlx::query("SELECT pg_terminate_backend(pid, 30000) FROM pg_stat_activity WHERE datname=$1")
        .bind(&env.database)
        .execute(&env.admin)
        .await
        .unwrap();
    sqlx::query(&format!("CREATE DATABASE {copy} TEMPLATE {}", env.database))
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
        let first = create(&env.files, &mira, "f").await;
        let second = save(&env.files, &mira, "f", first, "two").await.revision;
        let head = save(&env.files, &mira, "f", second, "head").await.revision;
        let stale = save(&env.files, &mira, "f", second, "stale").await.revision;
        env.clock.advance(31 * DAY);
        let command = Command::Save(over(&mira, "f", "unfinished", head));
        let stage = staged(&env.files, &mira, &command, &pdf("unfinished")).await;
        let mut expected = Vec::new();
        for revision in [first, second, head, stale] {
            expected.push((revision, bytes(&env.files, &mira, "f", revision).await));
        }
        let backup = env.files.begin_backup().await.unwrap();
        let database = copy_database(&env).await;
        env.reconnect().await;
        // After the database snapshot the original moves on.
        assert_eq!(env.files.expire().await.unwrap(), [first]);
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
            self.env.clock.clone(),
            policy(),
        )
        .await
        .unwrap();
        (pool, files)
    }

    async fn drop_all(self, pool: sqlx::PgPool) {
        pool.close().await;
        sqlx::query(&format!("DROP DATABASE {} WITH (FORCE)", self.database))
            .execute(&self.env.admin)
            .await
            .unwrap();
        self.env.drop_database().await;
    }
}

#[tokio::test]
async fn every_referenced_key_and_digest_restores() {
    let backup = Backup::take().await;
    let (pool, files) = backup.restored().await;
    // An upload the database never heard of.
    s3(&backup.bucket)
        .put("o/surplus", b"surplus".to_vec())
        .await
        .unwrap();
    let restored = files.verify_restore().await.unwrap();
    assert_eq!(
        restored,
        Restored {
            verified: 4,
            surplus: 1
        }
    );
    let mira = actor(&pool, "mira").await;
    for (revision, expected) in &backup.expected {
        assert_eq!(&bytes(&files, &mira, "f", *revision).await, expected);
    }
    // A restore ends every stage the snapshot held.
    let (command, stage) = &backup.staged;
    let mut command = command.clone();
    let Command::Save(save) = &mut command else {
        unreachable!()
    };
    save.epoch = mira.epoch;
    let late = files.publish(&mira, &command, Some(stage)).await;
    assert!(matches!(late, Err(Error::StageLost)));
    // Collection runs again, and takes the two unreferenced stages only.
    assert_eq!(files.collect().await.unwrap().deleted, 2);
    for (revision, expected) in &backup.expected {
        assert_eq!(&bytes(&files, &mira, "f", *revision).await, expected);
    }
    backup.drop_all(pool).await;
}

/// Refused, and everything that changes state stays off.
async fn refused(files: &Files<Faults>, pool: &sqlx::PgPool, altered: bool) {
    let result = files.verify_restore().await;
    if altered {
        assert!(matches!(result, Err(Error::Altered)));
    } else {
        assert!(matches!(result, Err(Error::Missing)));
    }
    let mira = actor(pool, "mira").await;
    let write = files
        .create(&mira, new_file(&mira, "new"), &pdf("new"))
        .await;
    assert!(matches!(write, Err(Error::Closed)));
    assert!(matches!(files.collect().await, Err(Error::Closed)));
    assert!(matches!(files.sweep().await, Err(Error::Closed)));
    assert!(matches!(files.expire().await, Err(Error::Closed)));
}

#[tokio::test]
async fn a_missing_key_or_altered_object_is_refused() {
    let backup = Backup::take().await;
    let (pool, files) = backup.restored().await;
    let store = s3(&backup.bucket);
    let keys: Vec<String> =
        sqlx::query_scalar("SELECT object_key FROM object_refs ORDER BY object_key")
            .fetch_all(&pool)
            .await
            .unwrap();
    let original = store.get(&keys[0], 1 << 20).await.unwrap().unwrap();
    store.delete(&keys[0]).await.unwrap();
    refused(&files, &pool, false).await;

    let mut flipped = original.clone();
    *flipped.last_mut().unwrap() ^= 1;
    store.put(&keys[0], flipped).await.unwrap();
    refused(&files, &pool, true).await;

    // A whole, authentic object under the wrong key.
    let other = store.get(&keys[1], 1 << 20).await.unwrap().unwrap();
    store.put(&keys[0], other).await.unwrap();
    refused(&files, &pool, true).await;

    store.put(&keys[0], original).await.unwrap();
    assert_eq!(files.verify_restore().await.unwrap().verified, 4);
    backup.drop_all(pool).await;
}
