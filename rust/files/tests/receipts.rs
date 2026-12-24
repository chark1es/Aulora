mod common;

use aulora_files::{Command, Error};
use common::*;
use std::sync::atomic::Ordering::SeqCst;

#[tokio::test]
async fn a_replay_returns_the_original_without_uploading() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let command = new_file(&mira, "f");
    let first = env
        .files
        .create(&mira, command.clone(), &pdf("one"))
        .await
        .unwrap();
    let second = save(&env.files, &mira, "f", first.revision, "two").await;
    let puts = env.store.puts.load(SeqCst);
    let again = env.files.create(&mira, command, &pdf("one")).await.unwrap();
    assert_eq!(again, first);
    assert_eq!(
        save(&env.files, &mira, "f", first.revision, "two").await,
        second
    );
    assert_eq!(env.store.puts.load(SeqCst), puts);
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 2);
    env.drop_database().await;
}

#[tokio::test]
async fn a_reused_save_id_with_another_payload_is_rejected() {
    let env = Env::new().await;
    let (mira, theo) = (env.actor("mira").await, env.actor("theo").await);
    let base = create(&env.files, &mira, "f").await;
    let done = save(&env.files, &mira, "f", base, "once").await;
    let puts = env.store.puts.load(SeqCst);
    let changed = [
        (&mira, over(&mira, "f", "once", base), pdf("other bytes")),
        (&mira, over(&mira, "f", "once", done.revision), pdf("once")),
        // The same ID and bytes from another editor are another command.
        (&theo, over(&theo, "f", "once", base), pdf("once")),
    ];
    for (actor, command, content) in changed {
        let refused = env.files.save(actor, command, &content).await;
        assert!(matches!(refused, Err(Error::Reused)));
    }
    assert_eq!(env.store.puts.load(SeqCst), puts);
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 2);
    env.drop_database().await;
}

#[tokio::test]
async fn publishing_rechecks_the_receipt_under_lock() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, "f").await;
    // Two sends of one command both pass the early check and both upload.
    let command = Command::Save(over(&mira, "f", "twice", base));
    let content = pdf("twice");
    let one = staged(&env.files, &mira, &command, &content).await;
    let two = staged(&env.files, &mira, &command, &content).await;
    let publish = async |stage| {
        env.files
            .publish(&mira, &command, Some(stage))
            .await
            .unwrap()
    };
    let (first, second) = tokio::join!(publish(&one), publish(&two));
    assert_eq!(first, second);
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 2);
    assert_eq!(env.count("SELECT count(*) FROM object_refs").await, 2);
    env.clock.advance(DAY);
    assert_eq!(env.files.collect().await.unwrap().deleted, 1);
    env.consistent().await;
    env.drop_database().await;
}

#[tokio::test]
async fn an_old_retry_epoch_only_replays() {
    let env = Env::new().await;
    let token = session(&env.pool, "mira").await;
    let mira = aulora_files::Actor::authenticate(&env.pool, &token)
        .await
        .unwrap();
    let base = create(&env.files, &mira, "f").await;
    let done = save(&env.files, &mira, "f", base, "kept").await;
    // Renewal gives the same session a new epoch.
    sqlx::query("UPDATE sessions SET expires=expires+interval '1 hour' WHERE member='mira'")
        .execute(&env.pool)
        .await
        .unwrap();
    let renewed = aulora_files::Actor::authenticate(&env.pool, &token)
        .await
        .unwrap();
    assert_ne!(renewed.epoch, mira.epoch);
    let replay = env
        .files
        .save(&renewed, over(&mira, "f", "kept", base), &pdf("kept"))
        .await
        .unwrap();
    assert_eq!(replay, done);
    let fresh = env
        .files
        .save(&renewed, over(&mira, "f", "new", base), &pdf("new"))
        .await;
    assert!(matches!(fresh, Err(Error::Expired)));
    env.drop_database().await;
}

#[tokio::test]
async fn history_is_immutable() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, "f").await;
    save(&env.files, &mira, "f", base, "next").await;
    for change in [
        "UPDATE revisions SET digest=decode(repeat('00',32),'hex')",
        "DELETE FROM revisions",
        "UPDATE revision_parents SET parent_id=parent_id",
        "DELETE FROM revision_parents",
    ] {
        let refused = sqlx::query(change).execute(&env.pool).await;
        assert!(refused.is_err(), "{change}");
    }
    env.drop_database().await;
}
