//! What a command is told when its own attempt cannot say: after a COMMIT that
//! was never answered, or a failure that a committed twin makes moot.

mod common;

use aulora_files::{Actor, Command, Error, Files, KeyProvider, Probe, Receipt, Staged};
use common::{
    proxy::{Cut, cutting, through},
    *,
};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Pause at `before_commit`, cutting that COMMIT on release, and again at
/// `settling`.
fn held_then_cut(cut: Probe, commit: &Arc<Pause>, settle: &Arc<Pause>) -> Probe {
    let (commit, settle) = (commit.probe(), settle.probe());
    Arc::new(move |point| {
        let (commit, cut, settle) = (commit.clone(), cut.clone(), settle.clone());
        Box::pin(async move {
            commit(point).await;
            cut(point).await;
            settle(point).await;
        })
    })
}

/// A and B send one save ID. B queues on A's receipt, A's COMMIT never reaches
/// Postgres, B commits, and only then does A ask what happened.
async fn overtaken(a: &str, b: &str) -> (Env, Result<Receipt, Error>, Receipt) {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let command = Command::Save(over(&mira, F, "shared", base));
    let first = staged(&env.files, &mira, &command, &pdf(a)).await;
    let second = staged(&env.files, &mira, &command, &pdf(b)).await;
    let (commit, settle) = (Pause::at("before_commit"), Pause::at("settling"));
    let (proxy, files) = through(&env, 10).await;
    let cut = cutting(&proxy, Cut::Dropped, |_| {});
    let files = files.with_probe(held_then_cut(cut, &commit, &settle));
    let publish = |files: Files<Faults>, actor: Actor, command: Command, stage: Staged| {
        tokio::spawn(async move { files.publish(&actor, &command, Some(&stage)).await })
    };
    let a = publish(files, mira.clone(), command.clone(), first);
    commit.reached().await;
    let b = publish(env.files.clone(), mira.clone(), command, second);
    env.blocked().await;
    commit.release();
    settle.reached().await;
    let b = within(b).await.unwrap().unwrap();
    settle.release();
    (env, within(a).await.unwrap(), b)
}

#[tokio::test]
async fn another_payloads_receipt_is_never_reported_as_ones_own() {
    let (env, a, _) = overtaken("first", "second").await;
    assert_is!(a, Err(Error::Reused));
    env.drop_database().await;
}

#[tokio::test]
async fn a_twins_receipt_settles_an_unanswered_commit() {
    let (env, a, b) = overtaken("same", "same").await;
    assert_eq!(a.unwrap(), b);
    env.drop_database().await;
}

/// A provider that has lost its keys.
struct NoKeys;

impl KeyProvider for NoKeys {
    fn current(&self) -> u32 {
        1
    }

    fn key(&self, _: u32) -> Option<Zeroizing<[u8; 32]>> {
        None
    }

    fn digest_key(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new([7; 32])
    }
}

#[tokio::test]
async fn an_attempt_without_its_key_finds_the_committed_twin() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let (pool, store) = (env.pool.clone(), env.store.clone());
    let clock = env.clock.clone();
    let keyless = Files::open(pool, store, Arc::new(NoKeys), clock, policy())
        .await
        .unwrap();
    let pause = Pause::at("staged");
    let held = keyless.with_probe(pause.probe());
    let actor = mira.clone();
    let second = tokio::spawn(async move {
        held.save(&actor, over(&actor, F, "twice", base), &pdf("twice"))
            .await
    });
    pause.reached().await;
    let first = save(&env.files, &mira, F, base, "twice").await;
    pause.release();
    assert_eq!(within(second).await.unwrap().unwrap(), first);
    env.drop_database().await;
}

/// The whole of settling is bounded, getting a connection included.
#[tokio::test]
async fn settling_gives_up_when_no_connection_comes() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    // One connection listens and one does the work, so settling needs a new one.
    let (proxy, files) = through(&env, 2).await;
    let files = files.with_probe(cutting(&proxy, Cut::Dropped, |proxy| proxy.stall()));
    let command = Command::Save(over(&mira, F, "stall", base));
    let stage = staged(&env.files, &mira, &command, &pdf("stall")).await;
    let start = Instant::now();
    let result = within(files.publish(&mira, &command, Some(&stage))).await;
    assert_is!(result, Err(Error::Unknown));
    let took = start.elapsed();
    assert!(took < Duration::from_secs(20), "took {took:?}");
}
