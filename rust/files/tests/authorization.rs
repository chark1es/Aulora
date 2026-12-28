mod common;

use aulora_files::{Actor, Choice, Command, Error, Fork, Hold, Side};
use common::*;

/// A file with an open conflict, and `(conflict, head, tip)`.
async fn conflicted(env: &Env, mira: &Actor) -> At {
    let base = create(&env.files, mira, F).await;
    let head = save(&env.files, mira, F, base, "two").await;
    let stale = save(&env.files, mira, F, base, "stale").await;
    At {
        conflict: stale.conflict.unwrap(),
        head: head.revision,
        tip: stale.revision,
    }
}

/// Every operation that changes something is refused.
async fn writes_denied(env: &Env, actor: &Actor, file: &str, at: At) {
    let files = &env.files;
    let save = over(actor, file, "intruder", at.head);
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
    assert_eq!(env.count("SELECT count(*) FROM file_revisions").await, 3);
    assert_eq!(env.count("SELECT count(*) FROM file_receipts").await, 3);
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
        for file in [F, MISSING] {
            reads_denied(&env, &actor, file, at.head).await;
            writes_denied(&env, &actor, file, at).await;
        }
        assert!(env.files.alerts(&actor).await.unwrap().is_empty());
        // Replaying a real save ID tells nothing either.
        let replay = over(&actor, F, "two", at.head);
        denied(env.files.save(&actor, replay, &pdf("two")).await);
        // Nor does trying to create over it.
        let mut create = new_file(&actor, F);
        create.access = vec![member(name, true)];
        create.save = "take".into();
        denied(env.files.create(&actor, create, &pdf("take")).await);
    }
    // Stages for the refused creates are all that was added.
    assert_eq!(env.count("SELECT count(*) FROM file_revisions").await, 3);
    assert_eq!(env.count("SELECT count(*) FROM files").await, 1);
    env.drop_database().await;
}

#[tokio::test]
async fn a_viewer_reads_and_changes_nothing() {
    let env = Env::new().await;
    let (mira, vera) = (env.actor("mira").await, env.actor("vera").await);
    let at = conflicted(&env, &mira).await;
    assert_eq!(env.files.head(&vera, F).await.unwrap().id, at.head);
    assert_eq!(bytes(&env.files, &vera, F, at.tip).await, pdf("stale"));
    assert_eq!(env.files.conflicts(&vera, F).await.unwrap().len(), 1);
    writes_denied(&env, &vera, F, at).await;
    untouched(&env).await;
    env.drop_database().await;
}

#[tokio::test]
async fn access_revoked_between_staging_and_publishing_stops_the_save() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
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
        let command = Command::Save(over(&theo, F, name, base));
        let stage = staged(&env.files, &theo, &command, &pdf(name)).await;
        sqlx::query(revoke).execute(&env.pool).await.unwrap();
        let publish = env.files.publish(&theo, &command, Some(&stage)).await;
        denied(publish);
        sqlx::raw_sql("UPDATE file_grants SET revoked_at=NULL; UPDATE members SET revoked_at=NULL")
            .execute(&env.pool)
            .await
            .unwrap();
    }
    assert_eq!(env.count("SELECT count(*) FROM file_revisions").await, 1);
    env.drop_database().await;
}

#[tokio::test]
async fn a_revocation_during_a_commit_waits_or_wins() {
    let env = Env::new().await;
    let (mira, theo) = (env.actor("mira").await, env.actor("theo").await);
    let base = create(&env.files, &mira, F).await;
    let pause = Pause::at("before_commit");
    let held = env.files.clone().with_probe(pause.probe());
    let save = over(&theo, F, "held", base);
    let (actor, command) = (theo.clone(), save.clone());
    let saving = tokio::spawn(async move { held.save(&actor, command, &pdf("held")).await });
    pause.reached().await;
    let pool = env.pool.clone();
    let revoking = tokio::spawn(async move { aulora_files::revoke_grant(&pool, F, "theo").await });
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
        .create(&mira, new_file(&mira, F), &large)
        .await
        .unwrap()
        .revision;
    let mut stream = env.files.bytes(&vera, F, revision).await.unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().len(), 64 * 1024);
    aulora_files::revoke_grant(&env.pool, F, "vera")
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
    create(&env.files, &mira, F).await;
    sqlx::query("UPDATE sessions SET expires=clock_timestamp() WHERE member='mira'")
        .execute(&env.pool)
        .await
        .unwrap();
    denied(Actor::authenticate(&env.pool, &token).await);
    denied(env.files.head(&mira, F).await);
    env.drop_database().await;
}

#[tokio::test]
async fn an_unknown_base_is_refused() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    create(&env.files, &mira, F).await;
    let other = create(&env.files, &mira, G).await;
    // Another file's revision is not a base here.
    let save = over(&mira, F, "foreign", other);
    let refused = env.files.save(&mira, save, &pdf("foreign")).await;
    assert_is!(refused, Err(Error::Invalid(_)));
    denied(env.files.revision(&mira, F, other).await);
    env.drop_database().await;
}

#[tokio::test]
async fn alerts_follow_the_same_policy_as_reads() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    conflicted(&env, &mira).await;
    assert_eq!(env.files.alerts(&mira).await.unwrap().len(), 1);
    sqlx::query("UPDATE members SET workspace='elsewhere' WHERE name='mira'")
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(env.files.alerts(&mira).await.unwrap(), []);
    denied(env.files.head(&mira, F).await);
    env.drop_database().await;
}

/// What a job may still do for somebody, who has no session there.
#[tokio::test]
async fn a_member_reads_and_edits_only_while_everything_still_stands() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    create(&env.files, &mira, F).await;
    let may = async |member: &str, file: &str| {
        let host = env.files.host();
        let mut db = env.pool.acquire().await.unwrap();
        let reads = host.reads(&mut db, file, member).await.unwrap();
        (reads, host.edits(&mut db, file, member).await.unwrap())
    };
    let grant = "UPDATE file_grants SET editor=false WHERE member='theo'";
    sqlx::query(grant).execute(&env.pool).await.unwrap();
    assert_eq!(may("mira", F).await, (true, true));
    assert_eq!(may("theo", F).await, (true, false));
    for (member, file) in [("observer", F), ("outsider", F), ("mira", MISSING)] {
        assert_eq!(may(member, file).await, (false, false), "{member} {file}");
    }
    for (change, back) in [
        (
            "UPDATE members SET workspace='elsewhere' WHERE name='mira'",
            "UPDATE members SET workspace='w' WHERE name='mira'",
        ),
        (
            "UPDATE members SET revoked_at=now() WHERE name='mira'",
            "UPDATE members SET revoked_at=NULL WHERE name='mira'",
        ),
        (
            "UPDATE file_grants SET revoked_at=now() WHERE member='mira'",
            "UPDATE file_grants SET revoked_at=NULL WHERE member='mira'",
        ),
    ] {
        sqlx::query(change).execute(&env.pool).await.unwrap();
        assert_eq!(may("mira", F).await, (false, false), "{change}");
        assert_eq!(may("theo", F).await, (true, false), "{change}");
        sqlx::query(back).execute(&env.pool).await.unwrap();
        assert_eq!(may("mira", F).await, (true, true), "{back}");
    }
    env.drop_database().await;
}

#[tokio::test]
async fn an_unauthorized_replay_reveals_no_receipt() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    save(&env.files, &mira, F, base, "used").await;
    for name in ["observer", "vera"] {
        let actor = env.actor(name).await;
        for epoch in [actor.epoch, actor.epoch - 1] {
            for id in ["used", "unused"] {
                let mut command = over(&actor, F, id, base);
                command.epoch = epoch;
                denied(env.files.save(&actor, command, &pdf("x")).await);
            }
        }
    }
    // Nor does creating over a taken ID, whatever the save ID or epoch.
    let observer = env.actor("observer").await;
    for epoch in [observer.epoch, observer.epoch - 1] {
        for id in [format!("create-{F}"), "unused".into()] {
            let mut command = new_file(&observer, F);
            command.access = vec![member("observer", true)];
            (command.save, command.epoch) = (id, epoch);
            denied(env.files.create(&observer, command, &pdf(F)).await);
        }
    }
    env.drop_database().await;
}

/// The answer to a bad access list is the same for a taken and a free ID.
#[tokio::test]
async fn member_errors_come_before_the_file() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    create(&env.files, &mira, F).await;
    let theo = env.actor("theo").await;
    let cases = [
        vec![member("theo", true), member("nobody", false)],
        vec![member("theo", true), member("outsider", false)],
        vec![member("theo", true), member("theo", false)],
        vec![member("theo", false)],
    ];
    for access in cases {
        let mut answers = Vec::new();
        for file in [F, G] {
            let mut command = new_file(&theo, file);
            command.save = "probe".into();
            command.access = access.clone();
            let refused = env.files.create(&theo, command, &pdf("x")).await;
            assert_is!(refused, Err(Error::Invalid(_)));
            answers.push(format!("{refused:?}"));
        }
        assert_eq!(answers[0], answers[1]);
    }
    let mut command = new_file(&theo, F);
    command.save = "probe".into();
    denied(env.files.create(&theo, command, &pdf("x")).await);
    env.drop_database().await;
}

#[tokio::test]
async fn a_former_editor_can_neither_renew_nor_upload() {
    let env = Env::new().await;
    let (mira, theo) = (env.actor("mira").await, env.actor("theo").await);
    let base = create(&env.files, &mira, F).await;
    let command = Command::Save(over(&theo, F, "next", base));
    let stage = env
        .files
        .stage(&theo, &command, &pdf("next"))
        .await
        .unwrap();
    sqlx::query("UPDATE file_grants SET editor=false WHERE member='theo'")
        .execute(&env.pool)
        .await
        .unwrap();
    denied(env.files.renew(&theo, &stage).await);
    denied(env.files.upload(&theo, &stage, &pdf("next")).await);
    assert_eq!(env.stored().await.len(), 1);
    env.drop_database().await;
}

/// A fork's stage belongs to the new file but needs the source's grant.
#[tokio::test]
async fn a_fork_stage_needs_the_source_grant() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let at = conflicted(&env, &mira).await;
    let fork = Fork {
        keep: Side::Head,
        file: COPY.into(),
        name: "Copy.pdf".into(),
        access: vec![member("mira", true)],
    };
    let command = Command::Resolve(resolution(&mira, F, "both", at, Choice::KeepBoth(fork)));
    let stage = env
        .files
        .stage(&mira, &command, &pdf("stale"))
        .await
        .unwrap();
    env.files.renew(&mira, &stage).await.unwrap();
    aulora_files::revoke_grant(&env.pool, F, "mira")
        .await
        .unwrap();
    denied(env.files.renew(&mira, &stage).await);
    denied(env.files.upload(&mira, &stage, &pdf("stale")).await);
    env.drop_database().await;
}

#[tokio::test]
async fn a_closed_gate_stops_every_change() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let command = Command::Save(over(&mira, F, "next", base));
    let files = &env.files;
    let stage = files.stage(&mira, &command, &pdf("next")).await.unwrap();
    let backup = files.begin_backup().await.unwrap();
    sqlx::query("UPDATE file_gate SET writes_open=false")
        .execute(&env.pool)
        .await
        .unwrap();
    let closed = [
        files.stage(&mira, &command, &pdf("next")).await.map(drop),
        files.upload(&mira, &stage, &pdf("next")).await,
        files.renew(&mira, &stage).await,
        files.publish(&mira, &command, Some(&stage)).await.map(drop),
        files.expire().await.map(drop),
        files.collect().await.map(drop),
        files.sweep().await.map(drop),
        files.hold(F, base, Hold::OpenGap, "gap").await,
        files.release(base, Hold::OpenGap, "gap").await,
        files.begin_backup().await.map(drop),
        files.finish_backup(backup).await,
    ];
    for (operation, result) in closed.iter().enumerate() {
        assert!(
            matches!(result, Err(Error::Closed)),
            "{operation}: {result:?}"
        );
    }
    env.drop_database().await;
}

/// Every Create of an existing file that `actor` may try: a used or unused save
/// ID, a good or bad access list, sent whole or published.
async fn creates_over(env: &Env, actor: &Actor) -> Vec<String> {
    let lists = [
        vec![member(&actor.member, true)],
        vec![member(&actor.member, false)],
        vec![member(&actor.member, true), member("nobody", false)],
    ];
    let mut answers = Vec::new();
    for access in lists {
        for save in [format!("create-{F}"), "unused".into()] {
            let mut command = new_file(actor, F);
            (command.save, command.access) = (save.clone(), access.clone());
            let whole = env.files.create(actor, command.clone(), &pdf(F)).await;
            let command = Command::Create(command);
            let published = env.files.publish(actor, &command, None).await;
            for (path, result) in [("create", whole), ("publish", published)] {
                if !matches!(result, Err(Error::Denied)) {
                    answers.push(format!("{path} {save} {access:?}: {result:?}"));
                }
            }
        }
    }
    answers
}

#[tokio::test]
async fn a_create_over_a_file_tells_a_non_editor_nothing() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    create(&env.files, &mira, F).await;
    for name in ["outsider", "observer", "vera"] {
        let actor = env.actor(name).await;
        let told = creates_over(&env, &actor).await;
        assert!(told.is_empty(), "{name}: {told:#?}");
    }
    env.drop_database().await;
}

#[tokio::test]
async fn a_creators_replay_outlives_a_listed_member() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let done = create(&env.files, &mira, F).await;
    sqlx::query("UPDATE members SET revoked_at=now() WHERE name='theo'")
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(create(&env.files, &mira, F).await, done);
    let command = Command::Create(new_file(&mira, F));
    let stage = staged(&env.files, &mira, &command, &pdf(F)).await;
    let published = env.files.publish(&mira, &command, Some(&stage)).await;
    assert_eq!(published.unwrap().revision, done);
    env.drop_database().await;
}
