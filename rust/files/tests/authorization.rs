mod common;

use aulora_files::{Actor, Choice, Command, Error};
use common::*;

/// A file with an open conflict, and `(conflict, head, tip)`.
async fn conflicted(env: &Env, mira: &Actor) -> (i64, i64, i64) {
    let base = create(&env.files, mira, "f").await;
    let head = save(&env.files, mira, "f", base, "two").await;
    let stale = save(&env.files, mira, "f", base, "stale").await;
    (stale.conflict.unwrap(), head.revision, stale.revision)
}

/// Every operation that changes something is refused.
async fn writes_denied(env: &Env, actor: &Actor, file: &str, at: (i64, i64, i64)) {
    let files = &env.files;
    let save = over(actor, file, "intruder", at.1);
    denied(files.save(actor, save.clone(), &pdf("intruder")).await);
    let command = Command::Save(save);
    denied(files.stage(actor, &command, &pdf("intruder")).await);
    denied(files.publish(actor, &command, None).await);
    for choice in [Choice::Head, Choice::Branch] {
        let command = resolution(actor, file, "intruder", at, choice);
        denied(files.resolve(actor, command, None).await);
    }
    let merge = resolution(actor, file, "merge", at, Choice::Merged);
    denied(files.resolve(actor, merge, Some(&pdf("merge"))).await);
}

async fn reads_denied(env: &Env, actor: &Actor, file: &str, revision: i64) {
    let files = &env.files;
    denied(files.head(actor, file).await);
    denied(files.revision(actor, file, revision).await);
    denied(files.history(actor, file, 0).await);
    denied(files.conflicts(actor, file).await);
    denied(files.bytes(actor, file, revision).await);
    denied(files.subscribe(actor, file, 0).await);
}

async fn untouched(env: &Env) {
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 3);
    assert_eq!(env.count("SELECT count(*) FROM save_receipts").await, 3);
    assert_eq!(env.stored().await.len(), 3);
}

#[tokio::test]
async fn outsiders_learn_nothing() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let at = conflicted(&env, &mira).await;
    for name in ["observer", "outsider"] {
        let actor = env.actor(name).await;
        // The same answers for a real file and a missing one.
        for file in ["f", "missing"] {
            reads_denied(&env, &actor, file, at.1).await;
            writes_denied(&env, &actor, file, at).await;
        }
        assert!(env.files.alerts(&actor).await.unwrap().is_empty());
        // Replaying a real save ID tells nothing either.
        let replay = over(&actor, "f", "two", at.1);
        denied(env.files.save(&actor, replay, &pdf("two")).await);
        // Nor does trying to create over it.
        let mut create = new_file(&actor, "f");
        create.access = vec![member(name, true)];
        create.save = "take".into();
        denied(env.files.create(&actor, create, &pdf("take")).await);
    }
    // Stages for the refused creates are all that was added.
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 3);
    assert_eq!(env.count("SELECT count(*) FROM files").await, 1);
    env.drop_database().await;
}

#[tokio::test]
async fn a_viewer_reads_and_changes_nothing() {
    let env = Env::new().await;
    let (mira, vera) = (env.actor("mira").await, env.actor("vera").await);
    let at = conflicted(&env, &mira).await;
    assert_eq!(env.files.head(&vera, "f").await.unwrap().id, at.1);
    assert_eq!(bytes(&env.files, &vera, "f", at.2).await, pdf("stale"));
    assert_eq!(env.files.conflicts(&vera, "f").await.unwrap().len(), 1);
    writes_denied(&env, &vera, "f", at).await;
    untouched(&env).await;
    env.drop_database().await;
}

#[tokio::test]
async fn access_revoked_between_staging_and_publishing_stops_the_save() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, "f").await;
    for (name, revoke) in [
        (
            "grant",
            "UPDATE file_grants SET revoked_at=now() WHERE member='theo'",
        ),
        ("member", "CALL revoke_access('theo','member')"),
        (
            "session",
            "UPDATE sessions SET revoked_at=now() WHERE member='theo'",
        ),
    ] {
        let theo = env.actor("theo").await;
        let command = Command::Save(over(&theo, "f", name, base));
        let stage = staged(&env.files, &theo, &command, &pdf(name)).await;
        sqlx::query(revoke).execute(&env.pool).await.unwrap();
        let publish = env.files.publish(&theo, &command, Some(&stage)).await;
        denied(publish);
        sqlx::raw_sql("UPDATE file_grants SET revoked_at=NULL; UPDATE members SET revoked_at=NULL")
            .execute(&env.pool)
            .await
            .unwrap();
    }
    assert_eq!(env.count("SELECT count(*) FROM revisions").await, 1);
    env.drop_database().await;
}

#[tokio::test]
async fn a_revocation_during_a_commit_waits_or_wins() {
    let env = Env::new().await;
    let (mira, theo) = (env.actor("mira").await, env.actor("theo").await);
    let base = create(&env.files, &mira, "f").await;
    let pause = Pause::at("before_commit");
    let held = env.files.clone().with_probe(pause.probe());
    let save = over(&theo, "f", "held", base);
    let (actor, command) = (theo.clone(), save.clone());
    let saving = tokio::spawn(async move { held.save(&actor, command, &pdf("held")).await });
    pause.reached().await;
    let pool = env.pool.clone();
    let revoking =
        tokio::spawn(async move { aulora_files::revoke_grant(&pool, "f", "theo").await });
    // The commit holds the grant, so the revocation lines up behind it.
    env.blocked().await;
    pause.release();
    within(saving).await.unwrap().unwrap();
    within(revoking).await.unwrap().unwrap();
    // A replay after revocation returns nothing.
    denied(env.files.save(&theo, save, &pdf("held")).await);
    env.drop_database().await;
}

#[tokio::test]
async fn a_byte_stream_rechecks_access() {
    let env = Env::new().await;
    let (mira, vera) = (env.actor("mira").await, env.actor("vera").await);
    let large = pdf(&"x".repeat(200_000));
    let revision = env
        .files
        .create(&mira, new_file(&mira, "f"), &large)
        .await
        .unwrap()
        .revision;
    let mut stream = env.files.bytes(&vera, "f", revision).await.unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().len(), 64 * 1024);
    aulora_files::revoke_grant(&env.pool, "f", "vera")
        .await
        .unwrap();
    denied(stream.next().await);
    env.drop_database().await;
}

#[tokio::test]
async fn an_unknown_or_expired_session_is_no_actor() {
    let env = Env::new().await;
    denied(Actor::authenticate(&env.pool, "unknown").await);
    let token = session(&env.pool, "mira").await;
    let mira = Actor::authenticate(&env.pool, &token).await.unwrap();
    create(&env.files, &mira, "f").await;
    sqlx::query("UPDATE sessions SET expires=clock_timestamp() WHERE member='mira'")
        .execute(&env.pool)
        .await
        .unwrap();
    denied(Actor::authenticate(&env.pool, &token).await);
    denied(env.files.head(&mira, "f").await);
    env.drop_database().await;
}

#[tokio::test]
async fn an_unknown_base_is_refused() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    create(&env.files, &mira, "f").await;
    let other = create(&env.files, &mira, "g").await;
    // Another file's revision is not a base here.
    let save = over(&mira, "f", "foreign", other);
    let refused = env.files.save(&mira, save, &pdf("foreign")).await;
    assert!(matches!(refused, Err(Error::Invalid(_))));
    denied(env.files.revision(&mira, "f", other).await);
    env.drop_database().await;
}
