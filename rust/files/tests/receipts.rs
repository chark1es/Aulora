mod common;

use aulora_files::{Actor, Command, Error, Files, Receipt, Staged};
use common::{
    proxy::{Cut, Proxy},
    *,
};
use sqlx::postgres::PgSslMode;
use std::sync::{Arc, atomic::Ordering::SeqCst};

#[tokio::test]
async fn a_replay_returns_the_original_without_uploading() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let command = new_file(&mira, F);
    let first = env
        .files
        .create(&mira, command.clone(), &pdf("one"))
        .await
        .unwrap();
    let second = save(&env.files, &mira, F, first.revision, "two").await;
    let puts = env.store.puts.load(SeqCst);
    let again = env.files.create(&mira, command, &pdf("one")).await.unwrap();
    assert_eq!(again, first);
    assert_eq!(
        save(&env.files, &mira, F, first.revision, "two").await,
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
    let base = create(&env.files, &mira, F).await;
    let done = save(&env.files, &mira, F, base, "once").await;
    let puts = env.store.puts.load(SeqCst);
    let changed = [
        (&mira, over(&mira, F, "once", base), pdf("other bytes")),
        (&mira, over(&mira, F, "once", done.revision), pdf("once")),
        // The same ID and bytes from another editor are another command.
        (&theo, over(&theo, F, "once", base), pdf("once")),
    ];
    for (actor, command, content) in changed {
        let refused = env.files.save(actor, command, &content).await;
        assert_is!(refused, Err(Error::Reused));
    }
    assert_eq!(env.store.puts.load(SeqCst), puts);
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 2);
    env.drop_database().await;
}

#[tokio::test]
async fn publishing_rechecks_the_receipt_under_lock() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    // Two sends of one command both pass the early check and both upload.
    let command = Command::Save(over(&mira, F, "twice", base));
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
    let mira = Actor::authenticate(&env.pool, &token).await.unwrap();
    let base = create(&env.files, &mira, F).await;
    let done = save(&env.files, &mira, F, base, "kept").await;
    // Renewal gives the same session a new epoch.
    sqlx::query("UPDATE sessions SET expires=expires+interval '1 hour' WHERE member='mira'")
        .execute(&env.pool)
        .await
        .unwrap();
    let renewed = Actor::authenticate(&env.pool, &token).await.unwrap();
    assert_ne!(renewed.epoch, mira.epoch);
    let replay = env
        .files
        .save(&renewed, over(&mira, F, "kept", base), &pdf("kept"))
        .await
        .unwrap();
    assert_eq!(replay, done);
    let fresh = env
        .files
        .save(&renewed, over(&mira, F, "new", base), &pdf("new"))
        .await;
    assert_is!(fresh, Err(Error::Expired));
    env.drop_database().await;
}

#[tokio::test]
async fn history_is_immutable() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    save(&env.files, &mira, F, base, "next").await;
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

#[tokio::test]
async fn a_retry_after_session_renewal_finds_its_receipt() {
    let env = Env::new().await;
    let token = session(&env.pool, "mira").await;
    let mira = Actor::authenticate(&env.pool, &token).await.unwrap();
    let base = create(&env.files, &mira, F).await;
    let done = save(&env.files, &mira, F, base, "kept").await;
    sqlx::query("UPDATE sessions SET expires=expires+interval '1 hour'")
        .execute(&env.pool)
        .await
        .unwrap();
    let renewed = Actor::authenticate(&env.pool, &token).await.unwrap();
    // The client rebuilds the command under its new epoch.
    let retry = env
        .files
        .save(&renewed, over(&renewed, F, "kept", base), &pdf("kept"))
        .await
        .unwrap();
    assert_eq!(retry, done);
    env.drop_database().await;
}

/// The second of two sends waits on the first's receipt, not merely after it.
#[tokio::test]
async fn a_concurrent_duplicate_waits_for_the_receipt() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let command = Command::Save(over(&mira, F, "twice", base));
    let one = staged(&env.files, &mira, &command, &pdf("twice")).await;
    let two = staged(&env.files, &mira, &command, &pdf("twice")).await;
    let pause = Pause::at("before_commit");
    let publish = |files: Files<Faults>, stage: Staged| {
        let (mira, command) = (mira.clone(), command.clone());
        tokio::spawn(async move { files.publish(&mira, &command, Some(&stage)).await })
    };
    let first = publish(env.files.clone().with_probe(pause.probe()), one);
    pause.reached().await;
    let second = publish(env.files.clone(), two);
    env.blocked().await;
    pause.release();
    let first = within(first).await.unwrap().unwrap();
    let second = within(second).await.unwrap().unwrap();
    assert_eq!(first, second);
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 2);
    env.drop_database().await;
}

#[tokio::test]
async fn a_failed_upload_reports_its_committed_twin() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let pause = Pause::at("staged");
    let held = env.files.clone().with_probe(pause.probe());
    let actor = mira.clone();
    let second = tokio::spawn(async move {
        held.save(&actor, over(&actor, F, "twice", base), &pdf("twice"))
            .await
    });
    pause.reached().await;
    let first = save(&env.files, &mira, F, base, "twice").await;
    env.store.fail_put.store(true, SeqCst);
    pause.release();
    assert_eq!(within(second).await.unwrap().unwrap(), first);
    env.drop_database().await;
}

/// A `Files` whose database connections run through a proxy, which cuts the
/// connection that sends the publishing COMMIT.
async fn cut_at_commit(env: &Env, cut: Cut) -> (Proxy, Files<Faults>) {
    let direct = options(&env.database);
    let server = format!("{}:{}", direct.get_host(), direct.get_port());
    let server = tokio::net::lookup_host(server).await.unwrap().next();
    let proxy = Proxy::start(server.unwrap()).await;
    let through = direct
        .host("127.0.0.1")
        .port(proxy.address.port())
        .ssl_mode(PgSslMode::Disable);
    let pool = sqlx::PgPool::connect_with(through).await.unwrap();
    let files = Files::open(
        pool,
        env.store.clone(),
        env.keys.clone(),
        env.clock.clone(),
        policy(),
    )
    .await
    .unwrap();
    let cutter = proxy.clone();
    let armed = Arc::new(move |point| {
        if point == "before_commit" {
            cutter.arm(cut);
        }
        Box::pin(async {}) as std::pin::Pin<Box<dyn Future<Output = ()> + Send>>
    });
    (proxy, files.with_probe(armed))
}

async fn send_through(cut: Cut) -> (Env, Proxy, Actor, i64, Result<Receipt, Error>) {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let (proxy, files) = cut_at_commit(&env, cut).await;
    let command = over(&mira, F, "cut", base);
    let result = within(files.save(&mira, command, &pdf("cut"))).await;
    assert!(proxy.fired(), "no COMMIT was cut");
    (env, proxy, mira, base, result)
}

#[tokio::test]
async fn a_commit_that_happened_unheard_is_reported_as_done() {
    let (env, _proxy, mira, base, result) = send_through(Cut::Delivered).await;
    let done = result.unwrap();
    assert_eq!(save(&env.files, &mira, F, base, "cut").await, done);
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 2);
}

#[tokio::test]
async fn a_commit_that_never_arrived_is_reported_as_failed() {
    let (env, _proxy, mira, base, result) = send_through(Cut::Dropped).await;
    assert_is!(result, Err(Error::Db(_)));
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 1);
    save(&env.files, &mira, F, base, "cut").await;
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 2);
}

#[tokio::test]
async fn a_commit_still_undecided_is_reported_as_unknown() {
    let (env, proxy, mira, base, result) = send_through(Cut::Held).await;
    assert_is!(result, Err(Error::Unknown));
    proxy.release();
    // The same save ID settles it.
    let done = within(save(&env.files, &mira, F, base, "cut")).await;
    assert_eq!(done.head, done.revision);
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 2);
}
