//! Stage, upload, lease expiry, commit and collection, interleaved by holding
//! one of them at a named point.

mod common;

use aulora_files::{Command, Error, Receipt, Staged};
use common::*;
use std::sync::atomic::Ordering::SeqCst;

const LEASE: i64 = 15 * 60 * 1000;

struct Pending {
    env: Env,
    mira: aulora_files::Actor,
    command: Command,
}

impl Pending {
    /// A file with one revision, and a save not yet staged.
    async fn new() -> Self {
        let env = Env::new().await;
        env.pad().await;
        let mira = env.actor("mira").await;
        let base = create(&env.files, &mira, F).await;
        let command = Command::Save(over(&mira, F, "next", base));
        Self { env, mira, command }
    }

    async fn staged(&self) -> Staged {
        staged(&self.env.files, &self.mira, &self.command, &pdf("next")).await
    }

    async fn publish(&self, stage: &Staged) -> Result<Receipt, Error> {
        self.env
            .files
            .publish(&self.mira, &self.command, Some(stage))
            .await
    }

    /// Nothing published, and nothing left behind.
    async fn gone(self) {
        self.env.consistent().await;
        let published = "SELECT count(*) FROM file_revisions WHERE save_id<>'pad'";
        assert_eq!(self.env.count(published).await, 1);
        assert_eq!(self.env.stored().await.len(), 1);
        self.env.drop_database().await;
    }
}

#[tokio::test]
async fn a_locked_live_commit_beats_collection() {
    let pending = Pending::new().await;
    let stage = pending.staged().await;
    let pause = Pause::at("before_commit");
    let held = pending.env.files.clone().with_probe(pause.probe());
    let (mira, command) = (pending.mira.clone(), pending.command.clone());
    let publishing = tokio::spawn(async move { held.publish(&mira, &command, Some(&stage)).await });
    pause.reached().await;
    // The lease runs out while the commit holds the row: it is skipped.
    pending.env.clock.advance(LEASE + 1);
    let collected = within(pending.env.files.collect()).await.unwrap();
    assert_eq!(collected.claimed, 0);
    pause.release();
    within(publishing).await.unwrap().unwrap();
    assert_eq!(pending.env.files.collect().await.unwrap().claimed, 0);
    pending.env.consistent().await;
    assert_eq!(pending.env.stored().await.len(), 2);
    pending.env.drop_database().await;
}

#[tokio::test]
async fn collection_beats_an_expired_stage() {
    let pending = Pending::new().await;
    let stage = pending.staged().await;
    pending.env.clock.advance(LEASE);
    let pause = Pause::at("claimed");
    let held = pending.env.files.clone().with_probe(pause.probe());
    let collecting = tokio::spawn(async move { held.collect().await });
    pause.reached().await;
    // Claimed and not yet deleted: the bytes are there but never publishable.
    assert_is!(pending.publish(&stage).await, Err(Error::StageLost));
    let renewed = pending.env.files.renew(&pending.mira, &stage).await;
    assert_is!(renewed, Err(Error::StageLost));
    pause.release();
    assert_eq!(within(collecting).await.unwrap().unwrap().deleted, 1);
    pending.gone().await;
}

#[tokio::test]
async fn an_expired_unclaimed_stage_cannot_publish_or_renew() {
    let pending = Pending::new().await;
    let stage = pending.staged().await;
    pending.env.clock.advance(LEASE);
    assert_is!(pending.publish(&stage).await, Err(Error::StageLost));
    let renewed = pending.env.files.renew(&pending.mira, &stage).await;
    assert_is!(renewed, Err(Error::StageLost));
    // The whole save takes a fresh key.
    let Command::Save(command) = pending.command.clone() else {
        unreachable!()
    };
    let files = &pending.env.files;
    files
        .save(&pending.mira, command, &pdf("next"))
        .await
        .unwrap();
    assert_eq!(files.collect().await.unwrap().deleted, 1);
    pending.env.consistent().await;
    pending.env.drop_database().await;
}

#[tokio::test]
async fn a_renewed_lease_still_publishes() {
    let pending = Pending::new().await;
    let stage = pending.staged().await;
    pending.env.clock.advance(LEASE - 1);
    let files = &pending.env.files;
    files.renew(&pending.mira, &stage).await.unwrap();
    pending.env.clock.advance(LEASE - 1);
    assert_eq!(files.collect().await.unwrap().claimed, 0);
    pending.publish(&stage).await.unwrap();
    pending.env.consistent().await;
    pending.env.drop_database().await;
}

#[tokio::test]
async fn a_lease_that_ends_during_upload_is_replaced() {
    let pending = Pending::new().await;
    let pause = Pause::at("uploaded");
    let held = pending.env.files.clone().with_probe(pause.probe());
    let Command::Save(command) = pending.command.clone() else {
        unreachable!()
    };
    let mira = pending.mira.clone();
    let saving = tokio::spawn(async move { held.save(&mira, command, &pdf("next")).await });
    pause.reached().await;
    pending.env.clock.advance(LEASE);
    pause.release();
    within(saving).await.unwrap().unwrap();
    assert_eq!(pending.env.store.puts.load(SeqCst), 3, "a second key");
    assert_eq!(pending.env.files.collect().await.unwrap().deleted, 1);
    pending.env.consistent().await;
    pending.env.drop_database().await;
}

#[tokio::test]
async fn a_failed_or_altered_upload_is_never_published() {
    let pending = Pending::new().await;
    let Command::Save(command) = pending.command.clone() else {
        unreachable!()
    };
    let (files, store) = (&pending.env.files, &pending.env.store);
    store.fail_put.store(true, SeqCst);
    let failed = files
        .save(&pending.mira, command.clone(), &pdf("next"))
        .await;
    assert_is!(failed, Err(Error::Store(_)));
    store.corrupt_get.store(true, SeqCst);
    let altered = files.save(&pending.mira, command, &pdf("next")).await;
    assert_is!(altered, Err(Error::Altered));
    pending.env.clock.advance(LEASE);
    assert_eq!(files.collect().await.unwrap().deleted, 2);
    pending.gone().await;
}

#[tokio::test]
async fn a_failed_delete_is_retried_from_the_claim() {
    let pending = Pending::new().await;
    pending.staged().await;
    pending.env.clock.advance(LEASE);
    let files = &pending.env.files;
    pending.env.store.fail_delete.store(true, SeqCst);
    let first = files.collect().await.unwrap();
    assert_eq!((first.claimed, first.deleted, first.failed), (1, 0, 1));
    assert_eq!(pending.env.stored().await.len(), 2);
    let second = files.collect().await.unwrap();
    assert_eq!((second.claimed, second.deleted, second.failed), (0, 1, 0));
    pending.gone().await;
}

#[tokio::test]
async fn a_late_upload_is_swept() {
    let pending = Pending::new().await;
    let (files, store) = (&pending.env.files, &pending.env.store);
    let stage = files
        .stage(&pending.mira, &pending.command, &pdf("next"))
        .await
        .unwrap();
    store.delay_put.store(true, SeqCst);
    assert!(
        files
            .upload(&pending.mira, &stage, &pdf("next"))
            .await
            .is_err()
    );
    pending.env.clock.advance(LEASE);
    assert_eq!(files.collect().await.unwrap().deleted, 1);
    // It lands after its key was claimed and deleted.
    store.land().await;
    assert_eq!(pending.env.stored().await.len(), 2);
    assert_eq!(files.sweep().await.unwrap().deleted, 1);
    pending.gone().await;
}

#[tokio::test]
async fn another_member_cannot_publish_a_stage() {
    let pending = Pending::new().await;
    let stage = pending.staged().await;
    let theo = pending.env.actor("theo").await;
    let Command::Save(mut own) = pending.command.clone() else {
        unreachable!()
    };
    own.epoch = theo.epoch;
    let stolen = pending
        .env
        .files
        .publish(&theo, &Command::Save(own), Some(&stage))
        .await;
    assert_is!(stolen, Err(Error::StageLost));
    // Nor can a stage serve another of the owner's commands.
    let Command::Save(mut save) = pending.command.clone() else {
        unreachable!()
    };
    save.save = "another".into();
    let other = pending
        .env
        .files
        .publish(&pending.mira, &Command::Save(save), Some(&stage))
        .await;
    assert_is!(other, Err(Error::StageLost));
    pending.env.drop_database().await;
}
