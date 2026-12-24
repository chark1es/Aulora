mod common;

use aulora_files::{Choice, Event, EventKind, Fork, Side, Subscription};
use common::*;

/// Read until `count` events have arrived.
async fn take(
    mut stream: Subscription<Faults>,
    count: usize,
) -> (Subscription<Faults>, Vec<Event>) {
    let mut seen = Vec::new();
    while seen.len() < count {
        seen.extend(within(stream.next()).await.unwrap());
    }
    (stream, seen)
}

#[tokio::test]
async fn each_reader_sees_every_change_once() {
    let env = Env::new().await;
    let (mira, vera) = (env.actor("mira").await, env.actor("vera").await);
    let observer = env.actor("observer").await;
    let base = create(&env.files, &mira, F).await;
    // Subscribed before the changes: they arrive as they commit.
    let early = env.files.subscribe(&mira, F, 0).await.unwrap();
    let viewer = env.files.subscribe(&vera, F, 0).await.unwrap();
    denied(env.files.subscribe(&observer, F, 0).await);
    denied(env.files.subscribe(&observer, MISSING, 0).await);
    let readers = [tokio::spawn(take(early, 4)), tokio::spawn(take(viewer, 4))];
    let head = save(&env.files, &mira, F, base, "two").await;
    let stale = save(&env.files, &mira, F, base, "stale").await;
    let at = At {
        conflict: stale.conflict.unwrap(),
        head: head.revision,
        tip: stale.revision,
    };
    let command = resolution(&mira, F, "resolve", at, Choice::Branch);
    let resolved = env.files.resolve(&mira, command, None).await.unwrap();
    let expected = [
        (EventKind::Created, base),
        (EventKind::Head, head.revision),
        (EventKind::Conflict, stale.revision),
        (EventKind::Resolved, resolved.revision),
    ];
    for reader in readers {
        let (mut stream, seen) = within(reader).await.unwrap();
        let got: Vec<_> = seen.iter().map(|e| (e.kind, e.revision)).collect();
        assert_eq!(got, expected);
        let numbered: Vec<_> = seen.iter().map(|e| e.seq).collect();
        assert_eq!(numbered, [1, 2, 3, 4]);
        assert!(stream.drain().await.unwrap().is_empty(), "no repeats");
    }
    // Resuming after a cursor gives only what followed it.
    let resumed = env.files.subscribe(&vera, F, 2).await.unwrap();
    let (_, seen) = take(resumed, 2).await;
    assert_eq!(seen.iter().map(|e| e.seq).collect::<Vec<_>>(), [3, 4]);
    env.drop_database().await;
}

#[tokio::test]
async fn a_revoked_reader_stops() {
    let env = Env::new().await;
    let (mira, vera) = (env.actor("mira").await, env.actor("vera").await);
    let base = create(&env.files, &mira, F).await;
    let stream = env.files.subscribe(&vera, F, 0).await.unwrap();
    let (mut stream, _) = take(stream, 1).await;
    aulora_files::revoke_grant(&env.pool, F, "vera")
        .await
        .unwrap();
    save(&env.files, &mira, F, base, "after").await;
    denied(within(stream.next()).await);
    denied(env.files.subscribe(&vera, F, 0).await);
    env.drop_database().await;
}

#[tokio::test]
async fn keep_both_announces_each_file() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let head = save(&env.files, &mira, F, base, "two").await;
    let stale = save(&env.files, &mira, F, base, "stale").await;
    let fork = Fork {
        keep: Side::Head,
        // Sorts before the source, so its stream head is taken first.
        file: COPY.into(),
        name: "Copy.pdf".into(),
        access: shared(),
    };
    let at = At {
        conflict: stale.conflict.unwrap(),
        head: head.revision,
        tip: stale.revision,
    };
    let command = resolution(&mira, F, "both", at, Choice::KeepBoth(fork));
    env.files.resolve(&mira, command, None).await.unwrap();
    let copy = env.files.subscribe(&mira, COPY, 0).await.unwrap();
    let (_, seen) = take(copy, 1).await;
    assert_eq!(seen[0].kind, EventKind::Created);
    let source = env.files.subscribe(&mira, F, 3).await.unwrap();
    let (_, seen) = take(source, 1).await;
    assert_eq!(seen[0].kind, EventKind::Resolved);
    env.drop_database().await;
}

/// The listener must give its connection back, or a shutdown waits for ever.
#[tokio::test]
async fn closing_the_pool_is_not_held_up_by_the_listener() {
    let env = Env::new().await;
    let pool = sqlx::PgPool::connect_with(options(&env.database))
        .await
        .unwrap();
    let files = aulora_files::Files::open(
        pool.clone(),
        env.store.clone(),
        env.keys.clone(),
        env.clock.clone(),
        policy(),
    )
    .await
    .unwrap();
    within(pool.close()).await;
    drop(files);
    env.drop_database().await;
}
