//! Threads, and the list of those that someone follows.
use crate::{support::Fixture, world::*};
use aulora_api::{Code, access::*, chat::*};

async fn thread(server: &Fixture, user: &str, root: &Sent) -> ThreadView {
    let question = GetThread {
        thread: root.id.clone(),
        from: Anchor::Oldest,
        limit: None,
    };
    ask(server, user, question).await.unwrap()
}

/// The first messages of the threads that someone follows, with a star for a
/// mention that they haven't seen.
async fn list(server: &Fixture, user: &str) -> Vec<String> {
    let page = ask(server, user, Threads { before: None }).await.unwrap();
    assert!(page.next.is_none());
    page.items
        .into_iter()
        .map(|item| {
            let star = if item.mentioned { "*" } else { "" };
            format!("{}{star}", item.root.body.unwrap_or("-".into()))
        })
        .collect()
}

async fn badge(server: &Fixture, user: &str) -> u32 {
    unread(server, user, "general").await.unwrap().threads
}

fn calling(root: &Sent, body: &str, user: &str) -> SendMessage {
    SendMessage {
        thread: Some(root.id.clone()),
        ..naming(body, &[user])
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_counts_its_replies_and_its_people() {
    let Some(server) = workspace().await else {
        return;
    };
    let root = say(&server, "mira", "general", "root").await;
    sql(
        &server,
        "INSERT INTO users (id, created_at) VALUES ('ann', 1);
         INSERT INTO members (user_id, joined_at) VALUES ('ann', 1)",
    )
    .await;
    let mut replies = Vec::new();
    for user in ["mira", "theo", "mod", "owner", "ann", "theo"] {
        server.advance(1);
        replies.push(run(&server, user, reply(&root, user)).await.unwrap());
    }
    let seen = thread(&server, "mod", &root).await;
    assert_eq!(
        bodies(&seen.replies.messages),
        ["mira", "theo", "mod", "owner", "ann", "theo"]
    );
    let counts = seen.root.replies.unwrap();
    assert_eq!((counts.count, counts.last_at), (6, server.now()));
    assert_eq!(counts.people, ids(&["theo", "ann", "owner", "mod"]));
    assert!(seen.following);
    // Not in the channel itself.
    let window = ask(&server, "mod", history("general", Anchor::Newest))
        .await
        .unwrap();
    assert_eq!(bodies(&window.messages), ["root"]);

    // Replies that go at the same time leave the right numbers behind.
    let (one, two, three) = tokio::join!(
        run(&server, "theo", delete(&replies[5])),
        run(&server, "ann", delete(&replies[4])),
        run(&server, "mira", reply(&root, "late"))
    );
    one.unwrap();
    two.unwrap();
    let late = three.unwrap();
    let counts = thread(&server, "mod", &root).await.root.replies.unwrap();
    assert_eq!((counts.count, counts.last_at), (5, late.at));
    assert_eq!(counts.people, ids(&["mira", "owner", "mod", "theo"]));

    let elsewhere = say(&server, "mira", "random", "elsewhere").await;
    for (target, expected) in [
        // One level only, in this channel only, and never under nothing.
        (&replies[0], Code::Invalid),
        (&elsewhere, Code::NotFound),
    ] {
        let refused = run(&server, "mira", reply(target, "x")).await;
        assert_eq!(code(refused), expected);
    }
    run(&server, "mira", delete(&root)).await.unwrap();
    let refused = run(&server, "theo", reply(&root, "x")).await;
    assert_eq!(code(refused), Code::NotFound);
    // What the others said can still be read.
    let seen = thread(&server, "theo", &root).await;
    assert!(seen.root.deleted_at.is_some());
    assert_eq!(seen.replies.messages.len(), 7);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_first_reply_needs_the_right_to_start_a_thread() {
    let Some(server) = workspace().await else {
        return;
    };
    let root = say(&server, "mira", "general", "root").await;
    without(&server, &[Permission::CreateThreads]).await;
    assert_eq!(
        code(run(&server, "theo", reply(&root, "x")).await),
        Code::Denied
    );
    run(&server, "owner", reply(&root, "x")).await.unwrap();
    run(&server, "theo", reply(&root, "x")).await.unwrap();
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_has_the_threads_that_concern_someone() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut roots = Vec::new();
    for name in ["a", "b", "c"] {
        roots.push(say(&server, "mira", "general", name).await);
    }
    // Writing the first message or being named in it makes no thread yet.
    let named = run(&server, "mira", naming("d", &["theo"])).await.unwrap();
    assert!(list(&server, "mira").await.is_empty());
    assert!(list(&server, "theo").await.is_empty());

    for (root, message) in [
        (&roots[0], reply(&roots[0], "x")),
        (&roots[1], reply(&roots[1], "x")),
    ] {
        server.advance(1);
        run(&server, "theo", message).await.unwrap();
        assert!(thread(&server, "theo", root).await.following);
    }
    server.advance(1);
    run(&server, "mod", calling(&roots[0], "@theo", "theo"))
        .await
        .unwrap();
    server.advance(1);
    run(&server, "mod", reply(&roots[1], "later"))
        .await
        .unwrap();
    server.advance(1);
    run(&server, "mod", reply(&roots[2], "x")).await.unwrap();
    // A mention comes first, and then the latest reply.
    assert_eq!(list(&server, "theo").await, ["a*", "b"]);
    assert_eq!(list(&server, "mod").await, ["c", "b", "a"]);
    // Whoever began a thread follows it from the first reply on.
    assert_eq!(list(&server, "mira").await, ["c", "b", "a"]);
    assert_eq!(badge(&server, "mira").await, 0);
    assert_eq!(badge(&server, "theo").await, 1);
    // The first reply brings in whoever the first message named.
    server.advance(1);
    run(&server, "mod", reply(&named, "x")).await.unwrap();
    assert_eq!(list(&server, "theo").await, ["d*", "a*", "b"]);
    assert_eq!(badge(&server, "theo").await, 2);

    // What came after one looked stays unseen.
    let looked = look(&server, "theo", &roots[0]).await.unwrap();
    let until = looked.replies.unwrap().last_at;
    run(&server, "theo", SeeThreads { until }).await.unwrap();
    assert_eq!(list(&server, "theo").await, ["d*", "b", "a"]);
    let see = |seq| SeeThread {
        thread: named.id.clone(),
        seq,
    };
    run(&server, "theo", see(named.seq - 1)).await.unwrap();
    assert_eq!(badge(&server, "theo").await, 1);
    // Looking ahead doesn't hide the next mention.
    run(&server, "theo", see(i64::MAX)).await.unwrap();
    assert_eq!(badge(&server, "theo").await, 0);
    let again = run(&server, "mod", calling(&named, "@theo", "theo"))
        .await
        .unwrap();
    assert_eq!(badge(&server, "theo").await, 1);
    // A mention that is taken back was never one.
    run(&server, "mod", delete(&again)).await.unwrap();
    assert_eq!(badge(&server, "theo").await, 0);
    assert_eq!(list(&server, "theo").await, ["d", "b", "a"]);

    let follow = |root: &Sent, following| FollowThread {
        thread: root.id.clone(),
        following,
    };
    run(&server, "theo", follow(&roots[1], false))
        .await
        .unwrap();
    run(&server, "theo", follow(&roots[2], true)).await.unwrap();
    assert_eq!(list(&server, "theo").await, ["d", "c", "a"]);
    run(&server, "mod", reply(&roots[1], "without theo"))
        .await
        .unwrap();
    assert_eq!(list(&server, "theo").await.len(), 3);
    server.advance(1);
    run(&server, "theo", reply(&roots[1], "back"))
        .await
        .unwrap();
    assert_eq!(list(&server, "theo").await[0], "b");
    // Only the first message stands for a thread.
    assert_eq!(
        code(run(&server, "theo", follow(&again, true)).await),
        Code::NotFound
    );

    // Whoever loses the channel loses its threads, and gets them back with it.
    run(&server, "mod", calling(&roots[0], "@theo", "theo"))
        .await
        .unwrap();
    without(&server, &[Permission::ReadHistory]).await;
    assert!(list(&server, "theo").await.is_empty());
    let refused = run(&server, "theo", see(1)).await;
    assert_eq!(code(refused), Code::Denied);
    without(&server, &[]).await;
    assert_eq!(list(&server, "theo").await.len(), 4);
    assert_eq!(badge(&server, "theo").await, 1);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_leaves_a_thread_isnt_brought_back_by_a_reply_that_goes() {
    let Some(server) = workspace().await else {
        return;
    };
    let root = run(&server, "mira", naming("root", &["theo"]))
        .await
        .unwrap();
    let only = run(&server, "mod", reply(&root, "one")).await.unwrap();
    assert_eq!(list(&server, "theo").await, ["root*"]);
    let leave = FollowThread {
        thread: root.id.clone(),
        following: false,
    };
    run(&server, "theo", leave).await.unwrap();
    assert!(list(&server, "theo").await.is_empty());
    run(&server, "mod", delete(&only)).await.unwrap();
    // Again the first one, and not about them.
    run(&server, "mod", reply(&root, "two")).await.unwrap();
    assert!(!thread(&server, "theo", &root).await.following);
    assert!(list(&server, "theo").await.is_empty());
    assert_eq!(badge(&server, "theo").await, 0);
    // Whoever is named in a reply is.
    run(&server, "mod", calling(&root, "@theo", "theo"))
        .await
        .unwrap();
    assert_eq!(list(&server, "theo").await, ["root*"]);
    server.close().await;
}

/// What someone else says in a thread that the reader has nothing to do with.
#[tokio::test(flavor = "multi_thread")]
async fn replies_in_other_threads_can_be_asked_for() {
    let Some(server) = workspace().await else {
        return;
    };
    let loose = async |after: Option<i64>| {
        let channel = id("general");
        let found = ask(&server, "theo", GetLooseReplies { channel, after }).await?;
        let texts = bodies(&found.messages).join(" ");
        Ok::<_, aulora_backend::Error>((texts, found.seq))
    };
    let nothing = |seq| (String::new(), seq);
    assert_eq!(loose(None).await.unwrap(), nothing(0));
    let root = say(&server, "mira", "general", "root").await;
    let own = say(&server, "theo", "general", "own").await;
    run(&server, "mod", reply(&root, "one")).await.unwrap();
    // This one they follow.
    run(&server, "mod", reply(&own, "to theo")).await.unwrap();
    let gone = run(&server, "mod", reply(&root, "oops")).await.unwrap();
    run(&server, "mod", delete(&gone)).await.unwrap();
    let last = run(&server, "mira", reply(&root, "two")).await.unwrap();
    let all = ("one two".to_owned(), last.seq);
    assert_eq!(loose(Some(0)).await.unwrap(), all);
    // The first question only says where to begin.
    assert_eq!(loose(None).await.unwrap(), nothing(last.seq));
    assert_eq!(loose(Some(last.seq)).await.unwrap(), nothing(last.seq));
    // Nothing of a thread that they left.
    let leave = FollowThread {
        thread: root.id.clone(),
        following: false,
    };
    run(&server, "theo", leave).await.unwrap();
    assert!(loose(Some(0)).await.unwrap().0.is_empty());
    without(&server, &[Permission::ReadHistory]).await;
    assert_eq!(code(loose(Some(0)).await), Code::Denied);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_list_comes_in_pages() {
    let Some(server) = workspace().await else {
        return;
    };
    for n in 0..120 {
        let root = say(&server, "mira", "general", &n.to_string()).await;
        // Several have the same time.
        if n % 3 == 0 {
            server.advance(1);
        }
        let message = if n % 4 == 0 {
            calling(&root, "@theo", "theo")
        } else {
            reply(&root, "x")
        };
        run(&server, "mod", message).await.unwrap();
        if n % 4 != 0 {
            let follow = FollowThread {
                thread: root.id.clone(),
                following: true,
            };
            run(&server, "theo", follow).await.unwrap();
        }
    }
    let mut found = Vec::new();
    let mut before = None;
    loop {
        let page = ask(&server, "theo", Threads { before }).await.unwrap();
        assert!(page.items.len() <= 50);
        found.extend(page.items.into_iter().map(|item| {
            let at = item.root.replies.unwrap().last_at;
            (item.mentioned, at, item.root.id.to_string())
        }));
        before = page.next;
        if before.is_none() {
            break;
        }
    }
    assert_eq!(found.len(), 120);
    assert_eq!(found.iter().filter(|thread| thread.0).count(), 30);
    let mut sorted = found.clone();
    sorted.sort_by_key(|thread| std::cmp::Reverse((thread.0, thread.1)));
    let order = |list: &[(bool, i64, String)]| -> Vec<(bool, i64)> {
        list.iter().map(|thread| (thread.0, thread.1)).collect()
    };
    assert_eq!(order(&found), order(&sorted));
    found.sort();
    found.dedup();
    assert_eq!(found.len(), 120);
    server.close().await;
}
