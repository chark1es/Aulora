//! A lease that runs out while its holder waits for the stage's row.

mod common;

use aulora_files::{Command, Error, Staged};
use common::*;
use sqlx::{Postgres, Transaction};

const LEASE: i64 = 15 * 60 * 1000;

struct Waiting {
    env: Env,
    mira: aulora_files::Actor,
    command: Command,
    stage: Staged,
}

impl Waiting {
    /// A stage of a new save, uploaded or not.
    async fn new(uploaded: bool) -> Self {
        let env = Env::new().await;
        let mira = env.actor("mira").await;
        let base = create(&env.files, &mira, F).await;
        let command = Command::Save(over(&mira, F, "next", base));
        let stage = env
            .files
            .stage(&mira, &command, &pdf("next"))
            .await
            .unwrap();
        if uploaded {
            env.files.upload(&mira, &stage, &pdf("next")).await.unwrap();
        }
        Self {
            env,
            mira,
            command,
            stage,
        }
    }

    /// Hold the stage's row, as an operation that changes nothing would.
    async fn lock(&self) -> Transaction<'static, Postgres> {
        let mut holder = self.env.pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM file_objects WHERE key=$1 FOR UPDATE")
            .bind(self.stage.key())
            .execute(&mut *holder)
            .await
            .unwrap();
        holder
    }

    /// Once `waiter` is blocked, let the lease run out and free the row.
    async fn expire_behind<T>(
        &self,
        holder: Transaction<'static, Postgres>,
        waiter: tokio::task::JoinHandle<T>,
    ) -> T {
        self.env.blocked().await;
        self.env.clock.advance(LEASE);
        holder.commit().await.unwrap();
        within(waiter).await.unwrap()
    }
}

#[tokio::test]
async fn an_expired_lease_is_not_renewed_after_a_wait() {
    let waiting = Waiting::new(true).await;
    let holder = waiting.lock().await;
    let files = waiting.env.files.clone();
    let (mira, stage) = (waiting.mira.clone(), waiting.stage.clone());
    let renewing = tokio::spawn(async move { files.renew(&mira, &stage).await });
    let renewed = waiting.expire_behind(holder, renewing).await;
    assert_is!(renewed, Err(Error::StageLost));
    waiting.env.drop_database().await;
}

#[tokio::test]
async fn an_expired_lease_is_not_marked_verified_after_a_wait() {
    let waiting = Waiting::new(false).await;
    let pause = Pause::at("uploaded");
    let files = waiting.env.files.clone().with_probe(pause.probe());
    let (mira, stage) = (waiting.mira.clone(), waiting.stage.clone());
    let uploading = tokio::spawn(async move { files.upload(&mira, &stage, &pdf("next")).await });
    pause.reached().await;
    let holder = waiting.lock().await;
    pause.release();
    let uploaded = waiting.expire_behind(holder, uploading).await;
    assert_is!(uploaded, Err(Error::StageLost));
    waiting.env.drop_database().await;
}

#[tokio::test]
async fn an_expired_lease_is_not_published_after_a_wait() {
    let waiting = Waiting::new(true).await;
    let holder = waiting.lock().await;
    let files = waiting.env.files.clone();
    let (mira, stage) = (waiting.mira.clone(), waiting.stage.clone());
    let command = waiting.command.clone();
    let publishing =
        tokio::spawn(async move { files.publish(&mira, &command, Some(&stage)).await });
    let published = waiting.expire_behind(holder, publishing).await;
    assert_is!(published, Err(Error::StageLost));
    waiting.env.drop_database().await;
}
