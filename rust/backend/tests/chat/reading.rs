//! Windows, single messages, the archive and what is unread.
use crate::world::*;
use aulora_api::{Code, Id, access::*, chat::*};
use aulora_backend::run_next;
use std::collections::BTreeSet;

fn seqs(messages: &[Message]) -> Vec<i64> {
    messages.iter().map(|message| message.seq).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channels_head_moves_with_everything_that_can_be_found() {
    let Some(server) = workspace().await else {
        return;
    };
    let head = async |user: &str, channel: &str| {
        let heads = ask(&server, user, Heads {}).await.unwrap();
        let mut own = heads.into_iter().filter(|one| one.channel == id(channel));
        own.next().map(|one| one.head)
    };
    // Nothing was ever said there.
    assert_eq!(head("theo", "random").await, Some(0));
    let mut last = 0;
    let mut moved = async |what: &str| {
        let now = head("theo", "general").await.unwrap();
        assert!(now > last, "{what}: {now} after {last}");
        last = now;
    };
    let first = say(&server, "mira", "general", "one").await;
    moved("a message").await;
    let answer = run(&server, "theo", reply(&first, "two")).await.unwrap();
    moved("a reply").await;
    let edit = Edit {
        message: first.id.clone(),
        body: "three".into(),
    };
    run(&server, "mira", edit).await.unwrap();
    moved("an edit").await;
    run(&server, "theo", delete(&answer)).await.unwrap();
    moved("a deletion").await;
    // Whoever can't read a channel doesn't hear that something happens there.
    say(&server, "mira", "secret", "x").await;
    assert!(head("mira", "secret").await > Some(0));
    assert_eq!(head("theo", "secret").await, None);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn windows_fit_together_without_a_gap() {
    let Some(server) = workspace().await else {
        return;
    };
    // Replies take places too, and never show up between the others.
    let root = say(&server, "mira", "general", "1").await;
    for n in 2..=250 {
        if n % 10 == 0 {
            run(&server, "theo", reply(&root, "in the thread"))
                .await
                .unwrap();
        } else {
            say(&server, "mira", "general", &n.to_string()).await;
        }
    }
    let expected: Vec<i64> = (1..=250).filter(|n| n % 10 != 0).collect();
    let page = async |from, limit| {
        let question = History {
            limit,
            ..history("general", from)
        };
        ask(&server, "theo", question).await.unwrap()
    };
    // Back from the end.
    let mut window = page(Anchor::Newest, None).await;
    assert!(!window.newer);
    let mut found = seqs(&window.messages);
    assert_eq!(found.len(), 100);
    while window.older {
        window = page(Anchor::Before(found[0]), Some(40)).await;
        assert!(window.newer);
        let mut earlier = seqs(&window.messages);
        earlier.append(&mut found);
        found = earlier;
    }
    assert_eq!(found, expected);
    // Forward from the beginning.
    let mut window = page(Anchor::Oldest, Some(1)).await;
    assert!(!window.older);
    let mut found = seqs(&window.messages);
    assert_eq!(found, [1]);
    while window.newer {
        window = page(Anchor::After(*found.last().unwrap()), Some(1000)).await;
        assert!(window.older);
        found.extend(seqs(&window.messages));
    }
    assert_eq!(found, expected);
    // The divider before the first unread one.
    let window = page(Anchor::Around(101), Some(10)).await;
    assert_eq!(
        seqs(&window.messages),
        [95, 96, 97, 98, 99, 101, 102, 103, 104, 105]
    );
    assert!(window.older && window.newer);
    for edge in [i64::MIN, i64::MAX, 0, -1] {
        for from in [
            Anchor::Before(edge),
            Anchor::After(edge),
            Anchor::Around(edge),
        ] {
            page(from, Some(5)).await;
        }
    }
    let nothing = ask(&server, "theo", history("random", Anchor::Newest)).await;
    let nothing = nothing.unwrap();
    assert!(nothing.messages.is_empty() && !nothing.older && !nothing.newer);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_leads_to_a_message_and_what_surrounds_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut sent = Vec::new();
    for n in 0..60 {
        sent.push(say(&server, "mira", "general", &n.to_string()).await);
    }
    let answer = run(&server, "theo", reply(&sent[30], "yes")).await.unwrap();
    let locate = |message: &Sent| Locate {
        message: message.id.clone(),
    };
    let place = ask(&server, "theo", locate(&sent[30])).await.unwrap();
    assert_eq!(place.message.body.as_deref(), Some("30"));
    assert!(place.root.is_none());
    assert_eq!(place.window.messages.len(), 41);
    assert_eq!(place.window.messages[20].id, sent[30].id);
    // A reply leads to the first message of its thread.
    let place = ask(&server, "theo", locate(&answer)).await.unwrap();
    assert_eq!(place.message.body.as_deref(), Some("yes"));
    assert_eq!(place.root.unwrap().id, sent[30].id);
    assert_eq!(place.window.messages[20].id, sent[30].id);

    run(&server, "mira", delete(&sent[30])).await.unwrap();
    let refused = ask(&server, "theo", locate(&sent[30])).await;
    assert_eq!(code(refused), Code::NotFound);
    // What others said about it can still be read, and so it can be found too.
    let place = ask(&server, "theo", locate(&answer)).await.unwrap();
    assert_eq!(place.message.body.as_deref(), Some("yes"));
    let root = place.root.unwrap();
    assert_eq!((root.id, root.body), (sent[30].id.clone(), None));
    assert!(root.deleted_at.is_some());
    assert_eq!(place.window.messages[20].id, sent[30].id);
    run(&server, "theo", delete(&answer)).await.unwrap();
    let refused = ask(&server, "theo", locate(&answer)).await;
    assert_eq!(code(refused), Code::NotFound);
    let private = say(&server, "mira", "secret", "x").await;
    let refused = ask(&server, "theo", locate(&private)).await;
    assert_eq!(code(refused), Code::NotFound);

    // A search result is shown only to whoever may read it now.
    let wanted = MessagesById {
        messages: vec![
            private.id.clone(),
            sent[3].id.clone(),
            id("missing"),
            sent[1].id.clone(),
        ],
    };
    let found = ask(&server, "theo", wanted.clone()).await.unwrap();
    assert_eq!(bodies(&found), ["3", "1"]);
    let found = ask(&server, "mira", wanted).await.unwrap();
    assert_eq!(bodies(&found), ["x", "3", "1"]);
    let many = MessagesById {
        messages: vec![id("x"); MAX_MESSAGES + 1],
    };
    assert_eq!(code(ask(&server, "mira", many).await), Code::Invalid);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_archive_has_everything_that_a_search_index_needs() {
    let Some(server) = workspace().await else {
        return;
    };
    let root = say(&server, "mira", "general", "root").await;
    for n in 0..150 {
        run(&server, "theo", reply(&root, &n.to_string()))
            .await
            .unwrap();
    }
    let gone = say(&server, "mira", "general", "gone").await;
    run(&server, "mira", delete(&gone)).await.unwrap();
    let archive = |before| Archive {
        channel: id("general"),
        before,
    };
    let first = ask(&server, "mod", archive(None)).await.unwrap();
    assert_eq!(first.messages.len(), 100);
    // The marker tells an index what to forget.
    assert_eq!(first.messages[0].id, gone.id);
    assert!(first.messages[0].deleted_at.is_some());
    // Someone loses access between two pages.
    without(&server, &[Permission::ReadHistory]).await;
    let refused = ask(&server, "mod", archive(first.before)).await;
    assert_eq!(code(refused), Code::Denied);
    without(&server, &[]).await;
    let second = ask(&server, "mod", archive(first.before)).await.unwrap();
    assert_eq!((second.messages.len(), second.before), (52, None));
    let all: BTreeSet<i64> = first
        .messages
        .iter()
        .chain(&second.messages)
        .map(|message| message.seq)
        .collect();
    assert_eq!(all, (1..=152).collect());
    server.close().await;
}

/// Unread messages, mentions and mentions by `@everyone`.
async fn numbers(
    server: &crate::support::Fixture,
    user: &str,
    channel: &str,
) -> Option<(u32, u32, u32)> {
    let counts = unread(server, user, channel).await?;
    Some((counts.unread, counts.mentions, counts.mass_mentions))
}

#[tokio::test(flavor = "multi_thread")]
async fn counts_stay_right_whatever_happens_to_the_messages() {
    let Some(server) = workspace().await else {
        return;
    };
    let first = say(&server, "mira", "general", "one").await;
    let named = run(&server, "mira", naming("two", &["theo", "mira"]))
        .await
        .unwrap();
    let everyone = SendMessage {
        mentions: Mentions {
            everyone: true,
            users: ids(&["theo"]),
            ..Mentions::default()
        },
        ..text("general", "@everyone")
    };
    let called = run(&server, "mod", everyone).await.unwrap();
    // One's own don't count, replies have their own list, and a pin is quiet.
    say(&server, "theo", "general", "mine").await;
    run(&server, "mira", reply(&first, "aside")).await.unwrap();
    run(&server, "owner", pin(&first, true)).await.unwrap();
    assert_eq!(numbers(&server, "theo", "general").await, Some((3, 2, 0)));
    // The same call, for someone whom it doesn't name as well.
    assert_eq!(numbers(&server, "mira", "general").await, Some((2, 1, 1)));
    assert_eq!(numbers(&server, "mod", "general").await, Some((3, 0, 0)));

    run(&server, "mira", edit(&named, "nobody")).await.unwrap();
    assert_eq!(numbers(&server, "theo", "general").await, Some((3, 2, 0)));
    run(&server, "mira", delete(&named)).await.unwrap();
    assert_eq!(numbers(&server, "theo", "general").await, Some((2, 1, 0)));
    run(&server, "mod", delete(&called)).await.unwrap();
    assert_eq!(numbers(&server, "theo", "general").await, Some((1, 0, 0)));

    // The mark goes forward only, never past the end, and survives when the
    // message that it stands on is deleted.
    let mark = |seq| MarkRead {
        channel: id("general"),
        seq,
    };
    let last = say(&server, "mira", "general", "last").await;
    run(&server, "theo", mark(last.seq)).await.unwrap();
    assert_eq!(numbers(&server, "theo", "general").await, Some((0, 0, 0)));
    run(&server, "mira", delete(&last)).await.unwrap();
    for back in [first.seq, 0, -5, i64::MIN] {
        run(&server, "theo", mark(back)).await.unwrap();
    }
    assert_eq!(numbers(&server, "theo", "general").await, Some((0, 0, 0)));
    run(&server, "theo", mark(i64::MAX)).await.unwrap();
    say(&server, "mira", "general", "new").await;
    assert_eq!(numbers(&server, "theo", "general").await, Some((1, 0, 0)));

    // They saturate.
    for _ in 0..105 {
        run(&server, "mira", naming("again", &["theo"]))
            .await
            .unwrap();
    }
    assert_eq!(
        numbers(&server, "theo", "general").await,
        Some((MAX_COUNT, MAX_COUNT, 0))
    );
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn counts_belong_to_those_who_can_read() {
    let Some(server) = workspace().await else {
        return;
    };
    let call = |channel: &str| SendMessage {
        channel: id(channel),
        mentions: Mentions {
            everyone: true,
            ..Mentions::default()
        },
        ..text(channel, "@everyone")
    };
    say(&server, "mira", "secret", "x").await;
    run(&server, "owner", call("secret")).await.unwrap();
    run(&server, "owner", call("general")).await.unwrap();
    let all = UnreadCounts {
        channels: ids(&["secret", "general", "missing", "direct", "general"]),
    };
    let channels = async |user: &'static str| -> Vec<String> {
        let counts = ask(&server, user, all.clone()).await.unwrap();
        counts.iter().map(|c| c.channel.to_string()).collect()
    };
    assert_eq!(channels("mira").await, ["secret", "general", "direct"]);
    assert_eq!(channels("theo").await, ["general", "direct"]);
    assert_eq!(channels("mod").await, ["general"]);
    assert!(channels("stranger").await.is_empty());
    let guess = MarkRead {
        channel: id("secret"),
        seq: 1,
    };
    assert_eq!(code(run(&server, "theo", guess).await), Code::NotFound);

    // Whoever comes later wasn't called, in the workspace or in the channel.
    let now = server.now();
    sql(
        &server,
        &format!(
            "INSERT INTO channel_members VALUES ('secret', 'theo', {});
             UPDATE members SET joined_at = {} WHERE user_id = 'mod'",
            now + 1,
            now + 1
        ),
    )
    .await;
    assert_eq!(numbers(&server, "theo", "secret").await, Some((2, 0, 0)));
    assert_eq!(numbers(&server, "theo", "general").await, Some((1, 1, 1)));
    assert_eq!(numbers(&server, "mod", "general").await, Some((1, 0, 0)));

    let too_many: Vec<Id> = vec![id("general"); MAX_CHANNELS + 1];
    let refused = ask(&server, "mira", UnreadCounts { channels: too_many }).await;
    assert_eq!(code(refused), Code::Invalid);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_account_takes_its_reactions_and_marks_with_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let root = say(&server, "mira", "general", "root").await;
    let written = run(&server, "theo", reply(&root, "theirs")).await.unwrap();
    // Threads that begin only after they are gone: one of theirs, and one that names them.
    let begun = say(&server, "theo", "general", "my own").await;
    let named = run(&server, "mira", naming("@theo", &["theo"])).await;
    let named = named.unwrap();
    // More than one step of the job.
    let (theo, _) = server.sign_in("theo").await;
    for n in 0..130 {
        let sent = say(&server, "mira", "random", &n.to_string()).await;
        let command = react(&sent, "👍", true);
        let call = crate::support::call(&format!("r-{n}"), server.now(), &command);
        aulora_backend::execute(&server.state, &theo, &call)
            .await
            .unwrap();
        if n == 0 {
            run(&server, "mod", react(&sent, "👍", true)).await.unwrap();
        }
    }
    let mark = MarkRead {
        channel: id("random"),
        seq: 5,
    };
    run(&server, "theo", mark).await.unwrap();
    run(&server, "theo", aulora_api::identity::DeleteAccount {})
        .await
        .unwrap();
    // A worker takes the job and dies. Two others find it later.
    sql(
        &server,
        &format!(
            "UPDATE jobs SET state = 'running', lease = 'gone', attempts = 1, lease_until = {}
             WHERE kind = 'chat.forget'",
            server.now() + 60_000
        ),
    )
    .await;
    drain(&server).await;
    assert_eq!(count(&server, "SELECT count(*) FROM reactions").await, 131);
    server.advance(60_000);
    let (one, two) = tokio::join!(run_next(&server.state), run_next(&server.state));
    one.unwrap();
    two.unwrap();
    drain(&server).await;
    for (left, expected) in [
        ("SELECT count(*) FROM reactions", 1),
        ("SELECT count(*) FROM reaction_emojis", 1),
        ("SELECT count(*) FROM read_states", 0),
        ("SELECT count(*) FROM jobs WHERE kind = 'chat.forget'", 0),
    ] {
        assert_eq!(count(&server, left).await, expected, "{left}");
    }
    let follows = async |user: &str| {
        let sql = format!("SELECT count(*) FROM thread_participants WHERE user_id = '{user}'");
        count(&server, &sql).await
    };
    // Mira began that thread, and still follows it.
    assert_eq!((follows("theo").await, follows("mira").await), (0, 1));
    for root in [&root, &begun, &named] {
        run(&server, "mira", reply(root, "later")).await.unwrap();
    }
    assert_eq!((follows("theo").await, follows("mira").await), (0, 3));
    // What they said is part of what the others said.
    let seen = look(&server, "mira", &written).await.unwrap();
    assert_eq!(seen.body.as_deref(), Some("theirs"));
    assert_eq!(seen.author, id("theo"));
    server.close().await;
}
