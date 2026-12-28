mod common;

use aulora_files::{Actor, Choice, Command, Error, Fork, Receipt, Side};
use common::*;

/// Two editors open one revision. `first` takes the head lock and is held
/// there until the other is seen waiting on it.
async fn race(env: &Env, file: &str, first: &Actor, second: &Actor) -> (i64, Receipt, Receipt) {
    let base = create(&env.files, first, file).await;
    let prepare = async |actor: &Actor| {
        let id = format!("{file}-{}", actor.member);
        let command = Command::Save(over(actor, file, &id, base));
        let stage = staged(&env.files, actor, &command, &pdf(&id)).await;
        (command, stage)
    };
    let one = prepare(first).await;
    let two = prepare(second).await;
    let pause = Pause::at("before_commit");
    let held = env.files.clone().with_probe(pause.probe());
    let publish = async |files: aulora_files::Files<Faults>,
                         actor: Actor,
                         (command, stage): (Command, aulora_files::Staged)| {
        files.publish(&actor, &command, Some(&stage)).await
    };
    let winner = tokio::spawn(publish(held, first.clone(), one));
    pause.reached().await;
    let loser = tokio::spawn(publish(env.files.clone(), second.clone(), two));
    env.blocked().await;
    pause.release();
    let winner = within(winner).await.unwrap().unwrap();
    let loser = within(loser).await.unwrap().unwrap();
    (base, winner, loser)
}

async fn check_race(env: &Env, file: &str, first: &Actor, second: &Actor) -> (i64, Receipt, i64) {
    let (base, won, lost) = race(env, file, first, second).await;
    assert!(!won.is_sibling() && lost.is_sibling());
    assert_eq!(lost.head, won.revision, "one head advance");
    let head = env.files.head(first, file).await.unwrap();
    assert_eq!(head.id, won.revision);
    let sibling = env
        .files
        .revision(first, file, lost.revision)
        .await
        .unwrap();
    assert_eq!((head.parents, sibling.parents), (vec![base], vec![base]));
    for (receipt, actor) in [(&won, first), (&lost, second)] {
        let expected = pdf(&format!("{file}-{}", actor.member));
        let stored = env.files.revision(first, file, receipt.revision).await;
        assert_eq!(
            stored.unwrap().digest,
            env.files.digests().content(&expected)
        );
        assert_eq!(
            bytes(&env.files, first, file, receipt.revision).await,
            expected
        );
    }
    let open = env.files.conflicts(first, file).await.unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!((open[0].base, open[0].tip), (base, lost.revision));
    let alerts = env.files.alerts(second).await.unwrap();
    let mine: Vec<_> = alerts.iter().filter(|a| a.file_id == file).collect();
    assert_eq!(mine.len(), 1, "one stale-editor alert");
    assert_eq!(mine[0].revision_id, lost.revision);
    let theirs = env.files.alerts(first).await.unwrap();
    assert!(theirs.iter().all(|a| a.file_id != file));
    (open[0].id, won, lost.revision)
}

async fn resolve_and_check(env: &Env, file: &str, actor: &Actor, at: At, run: usize) {
    let choice = [Choice::Head, Choice::Branch, Choice::Merged][run % 3].clone();
    let merged = matches!(choice, Choice::Merged).then(|| pdf("merged"));
    let expected = match choice {
        Choice::Head => bytes(&env.files, actor, file, at.head).await,
        Choice::Branch => bytes(&env.files, actor, file, at.tip).await,
        _ => pdf("merged"),
    };
    let command = resolution(actor, file, "resolve", at, choice);
    let done = env
        .files
        .resolve(actor, command, merged.as_deref())
        .await
        .unwrap();
    let head = env.files.head(actor, file).await.unwrap();
    assert_eq!(head.id, done.revision);
    let mut tips = vec![at.head, at.tip];
    tips.sort_unstable();
    assert_eq!(head.parents, tips, "both parents");
    assert_eq!(bytes(&env.files, actor, file, head.id).await, expected);
    assert!(env.files.conflicts(actor, file).await.unwrap().is_empty());
}

#[tokio::test]
async fn ten_forced_races_keep_both_versions() {
    let env = Env::new().await;
    let (mira, theo) = (env.actor("mira").await, env.actor("theo").await);
    for run in 0..10 {
        let file = format!("{run:032x}");
        // A first five times, B first five times.
        let (first, second) = if run % 2 == 0 {
            (&mira, &theo)
        } else {
            (&theo, &mira)
        };
        let (conflict, won, sibling) = check_race(&env, &file, first, second).await;
        resolve_and_check(
            &env,
            &file,
            first,
            At {
                conflict,
                head: won.revision,
                tip: sibling,
            },
            run,
        )
        .await;
    }
    env.consistent().await;
    env.drop_database().await;
}

/// A head, and a branch of two stale saves, as `(conflict, head, tip)`.
async fn diverged(env: &Env, actor: &Actor, file: &str) -> At {
    let base = create(&env.files, actor, file).await;
    let head = save(&env.files, actor, file, base, "on-head").await;
    let stale = save(&env.files, actor, file, base, "stale").await;
    let again = save(&env.files, actor, file, stale.revision, "stale-again").await;
    assert_eq!(again.conflict, stale.conflict, "the branch grows");
    assert_eq!(again.head, head.revision, "a sibling is never promoted");
    At {
        conflict: stale.conflict.unwrap(),
        head: head.revision,
        tip: again.revision,
    }
}

#[tokio::test]
async fn resolution_is_guarded_by_both_tips() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let At {
        conflict,
        head,
        tip,
    } = diverged(&env, &mira, G).await;
    let moved = save(&env.files, &mira, G, head, "newer").await;
    let grown = save(&env.files, &mira, G, tip, "grown").await;
    for (save_id, at) in [
        (
            "old-head",
            At {
                conflict,
                head,
                tip: grown.revision,
            },
        ),
        (
            "old-tip",
            At {
                conflict,
                head: moved.revision,
                tip,
            },
        ),
    ] {
        let command = resolution(&mira, G, save_id, at, Choice::Branch);
        let refused = env.files.resolve(&mira, command, None).await;
        assert_is!(refused, Err(Error::Moved));
    }
    let at = At {
        conflict,
        head: moved.revision,
        tip: grown.revision,
    };
    let command = resolution(&mira, G, "now", at, Choice::Head);
    env.files
        .resolve(&mira, command.clone(), None)
        .await
        .unwrap();
    // The conflict is closed to any further resolution.
    let again = resolution(&mira, G, "twice", at, Choice::Head);
    let refused = env.files.resolve(&mira, again, None).await;
    assert_is!(refused, Err(Error::Moved));
    env.drop_database().await;
}

#[tokio::test]
async fn keep_both_forks_the_other_version() {
    let env = Env::new().await;
    let (mira, theo) = (env.actor("mira").await, env.actor("theo").await);
    let at = diverged(&env, &mira, F).await;
    let losing = bytes(&env.files, &mira, F, at.head).await;
    let kept = bytes(&env.files, &mira, F, at.tip).await;
    let fork = Fork {
        keep: Side::Branch,
        file: COPY.into(),
        name: "Copy.pdf".into(),
        access: vec![member("mira", true)],
    };
    let command = resolution(&mira, F, "keep-both", at, Choice::KeepBoth(fork));
    let done = env
        .files
        .resolve(&mira, command.clone(), None)
        .await
        .unwrap();
    let (file, first) = done.fork.clone().unwrap();
    assert_eq!(file, COPY);
    assert_eq!(bytes(&env.files, &mira, F, done.revision).await, kept);
    assert_eq!(bytes(&env.files, &mira, COPY, first).await, losing);
    let copy = env.files.head(&mira, COPY).await.unwrap();
    assert_eq!((copy.id, copy.parents), (first, vec![]));
    // Only the confirmed access carries over.
    denied(env.files.head(&theo, COPY).await);
    let puts = env.store.puts.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(env.files.resolve(&mira, command, None).await.unwrap(), done);
    assert_eq!(
        env.store.puts.load(std::sync::atomic::Ordering::SeqCst),
        puts
    );
    env.consistent().await;
    env.drop_database().await;
}

#[tokio::test]
async fn keep_both_refuses_a_taken_file_and_unconfirmed_access() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let at = diverged(&env, &mira, F).await;
    create(&env.files, &env.actor("theo").await, TAKEN).await;
    let cases = [
        (TAKEN, vec![member("mira", true)]),
        (COPY, vec![member("theo", true)]),
        (FREE, vec![member("mira", true), member("outsider", false)]),
    ];
    for (file, access) in cases {
        let fork = Fork {
            keep: Side::Head,
            file: file.into(),
            name: "Copy.pdf".into(),
            access,
        };
        let command = resolution(&mira, F, "fork", at, Choice::KeepBoth(fork));
        assert!(env.files.resolve(&mira, command, None).await.is_err());
    }
    // Nothing of a refused fork remains.
    assert_eq!(env.files.conflicts(&mira, F).await.unwrap().len(), 1);
    assert_eq!(env.count("SELECT count(*) FROM files").await, 2);
    env.drop_database().await;
}

/// A save off the head races the resolution of an older conflict. Whichever
/// takes the head lock first, the other sees its result.
#[tokio::test]
async fn a_save_and_a_resolution_serialize_per_file() {
    let env = Env::new().await;
    let (mira, theo) = (env.actor("mira").await, env.actor("theo").await);
    for (run, save_first) in [true, false].into_iter().enumerate() {
        let file = format!("{:032x}", 100 + run);
        let at = diverged(&env, &mira, &file).await;
        let save = Command::Save(over(&theo, &file, "racing", at.head));
        let stage = staged(&env.files, &theo, &save, &pdf("racing")).await;
        let close = Command::Resolve(resolution(&mira, &file, "close", at, Choice::Head));
        let mut order = [
            (theo.clone(), save, Some(stage)),
            (mira.clone(), close, None),
        ];
        if !save_first {
            order.reverse();
        }
        let [first, second] = order;
        let pause = Pause::at("before_commit");
        let held = env.files.clone().with_probe(pause.probe());
        let publish = async |files: aulora_files::Files<Faults>,
                             (actor, command, stage): (
            Actor,
            Command,
            Option<aulora_files::Staged>,
        )| files.publish(&actor, &command, stage.as_ref()).await;
        let winner = tokio::spawn(publish(held, first));
        pause.reached().await;
        let loser = tokio::spawn(publish(env.files.clone(), second));
        env.blocked().await;
        pause.release();
        within(winner).await.unwrap().unwrap();
        let loser = within(loser).await.unwrap();
        let open = env.files.conflicts(&mira, &file).await.unwrap();
        if save_first {
            // The head the resolver compared is gone.
            assert_is!(loser, Err(Error::Moved));
            assert_eq!(open.len(), 1);
        } else {
            // The save's base is no longer the head: a new sibling.
            assert!(loser.unwrap().is_sibling());
            assert_eq!((open.len(), open[0].base), (1, at.head));
        }
    }
    env.consistent().await;
    env.drop_database().await;
}
