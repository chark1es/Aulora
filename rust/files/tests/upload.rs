//! What an upload may write, and what a stage may publish.

mod common;

use aulora_files::{Command, Error, Format, ObjectStore, Staged, StoreError};
use common::*;
use std::sync::atomic::Ordering::SeqCst;

struct Pending {
    env: Env,
    mira: aulora_files::Actor,
    base: i64,
    command: Command,
}

impl Pending {
    async fn new() -> Self {
        let env = Env::new().await;
        let mira = env.actor("mira").await;
        let base = create(&env.files, &mira, F).await;
        let command = Command::Save(over(&mira, F, "next", base));
        Self {
            env,
            mira,
            base,
            command,
        }
    }

    async fn stage(&self) -> Staged {
        let files = &self.env.files;
        files
            .stage(&self.mira, &self.command, &pdf("next"))
            .await
            .unwrap()
    }

    async fn upload(&self, stage: &Staged, content: &[u8]) -> Result<(), Error> {
        self.env.files.upload(&self.mira, stage, content).await
    }

    /// Publish, and read back exactly what was staged.
    async fn publishes(self, stage: &Staged) {
        let files = &self.env.files;
        let done = files
            .publish(&self.mira, &self.command, Some(stage))
            .await
            .unwrap();
        let stored = bytes(files, &self.mira, F, done.revision).await;
        assert_eq!(stored, pdf("next"));
        self.env.consistent().await;
        self.env.drop_database().await;
    }
}

#[tokio::test]
async fn a_repeated_upload_destroys_nothing() {
    let pending = Pending::new().await;
    let stage = pending.stage().await;
    pending.upload(&stage, &pdf("next")).await.unwrap();
    let other = pending.upload(&stage, &pdf("other")).await;
    assert_is!(other, Err(Error::Invalid(_)));
    let again = pending.upload(&stage, &pdf("next")).await;
    assert_is!(again, Err(Error::StageLost));
    assert_eq!(pending.env.store.puts.load(SeqCst), 2);
    pending.publishes(&stage).await;
}

#[tokio::test]
async fn the_store_refuses_to_overwrite() {
    let env = Env::new().await;
    let store = &env.store.inner;
    let taken = object_name(1);
    store.put(&taken, b"first".to_vec()).await.unwrap();
    let second = store.put(&taken, b"second".to_vec()).await;
    assert_is!(second, Err(StoreError::Exists));
    let held = store.get(&taken, 16).await.unwrap().unwrap();
    assert_eq!(held, b"first");
    env.drop_database().await;
}

#[tokio::test]
async fn an_upload_whose_answer_was_lost_is_checked_and_accepted() {
    let pending = Pending::new().await;
    let stage = pending.stage().await;
    pending.env.store.lose_ack.store(true, SeqCst);
    pending.upload(&stage, &pdf("next")).await.unwrap();
    pending.publishes(&stage).await;
}

#[tokio::test]
async fn another_object_under_the_key_is_never_accepted() {
    let pending = Pending::new().await;
    let stage = pending.stage().await;
    let store = &pending.env.store.inner;
    store.put(stage.key(), b"squatter".to_vec()).await.unwrap();
    let refused = pending.upload(&stage, &pdf("next")).await;
    assert_is!(refused, Err(Error::Altered));
    let publish = pending
        .env
        .files
        .publish(&pending.mira, &pending.command, Some(&stage))
        .await;
    assert_is!(publish, Err(Error::StageLost));
    let held = store.get(stage.key(), 16).await.unwrap().unwrap();
    assert_eq!(held, b"squatter");
    pending.env.drop_database().await;
}

#[tokio::test]
async fn a_stage_publishes_only_its_own_command() {
    let pending = Pending::new().await;
    let files = &pending.env.files;
    let head = save(files, &pending.mira, F, pending.base, "head").await;
    // The base is stale. Claiming the head instead would hide the conflict.
    let stage = staged(files, &pending.mira, &pending.command, &pdf("next")).await;
    let changed = Command::Save(over(&pending.mira, F, "next", head.revision));
    let refused = files.publish(&pending.mira, &changed, Some(&stage)).await;
    assert_is!(refused, Err(Error::StageLost));
    let done = files
        .publish(&pending.mira, &pending.command, Some(&stage))
        .await
        .unwrap();
    assert!(done.is_sibling());

    // A PDF stage cannot become a Word file.
    let pdf_file = Command::Create(new_file(&pending.mira, G));
    let stage = staged(files, &pending.mira, &pdf_file, &pdf("new")).await;
    let mut word = new_file(&pending.mira, G);
    word.format = Format::Docx;
    let refused = files
        .publish(&pending.mira, &Command::Create(word), Some(&stage))
        .await;
    assert_is!(refused, Err(Error::StageLost));
    pending.env.drop_database().await;
}

#[tokio::test]
async fn a_never_uploaded_stage_is_refused() {
    let pending = Pending::new().await;
    let stage = pending.stage().await;
    let files = &pending.env.files;
    let refused = files
        .publish(&pending.mira, &pending.command, Some(&stage))
        .await;
    assert_is!(refused, Err(Error::StageLost));
    pending.env.drop_database().await;
}

#[tokio::test]
async fn a_stage_of_another_digest_is_refused() {
    let pending = Pending::new().await;
    let files = &pending.env.files;
    let other = staged(files, &pending.mira, &pending.command, &pdf("other")).await;
    // Its command says it holds other bytes than these.
    let stage = pending.stage().await;
    let wrong = pending.upload(&stage, &pdf("other")).await;
    assert_is!(wrong, Err(Error::Invalid(_)));
    let done = files
        .publish(&pending.mira, &pending.command, Some(&other))
        .await
        .unwrap();
    let held = bytes(files, &pending.mira, F, done.revision).await;
    assert_eq!(held, pdf("other"));
    let second = pending.upload(&stage, &pdf("next")).await;
    second.unwrap();
    let reused = files
        .publish(&pending.mira, &pending.command, Some(&stage))
        .await;
    assert_is!(reused, Err(Error::Reused));
    pending.env.drop_database().await;
}

#[tokio::test]
async fn an_already_live_stage_is_refused() {
    let pending = Pending::new().await;
    let files = &pending.env.files;
    let stage = staged(files, &pending.mira, &pending.command, &pdf("next")).await;
    files
        .publish(&pending.mira, &pending.command, Some(&stage))
        .await
        .unwrap();
    // Without its receipt, only the object's state stands in the way.
    sqlx::query("DELETE FROM file_receipts WHERE save_id='next'")
        .execute(&pending.env.pool)
        .await
        .unwrap();
    let again = files
        .publish(&pending.mira, &pending.command, Some(&stage))
        .await;
    assert_is!(again, Err(Error::StageLost));
    pending.env.drop_database().await;
}

#[tokio::test]
async fn a_grant_lost_during_the_upload_stops_verification() {
    let pending = Pending::new().await;
    let stage = pending.stage().await;
    let pause = Pause::at("uploaded");
    let files = pending.env.files.clone().with_probe(pause.probe());
    let (mira, staged) = (pending.mira.clone(), stage.clone());
    let uploading = tokio::spawn(async move { files.upload(&mira, &staged, &pdf("next")).await });
    pause.reached().await;
    aulora_files::revoke_grant(&pending.env.pool, F, "mira")
        .await
        .unwrap();
    pause.release();
    assert_is!(within(uploading).await.unwrap(), Err(Error::Denied));
    let verified = "SELECT count(*) FROM file_objects WHERE save_id='next' AND state='verified'";
    assert_eq!(pending.env.count(verified).await, 0);
    pending.env.drop_database().await;
}
