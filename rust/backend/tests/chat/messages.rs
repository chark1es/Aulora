//! Sending, editing, deleting, pinning and reacting.
use crate::{
    support::{Fixture, call},
    world::*,
};
use aulora_api::{Code, Id, access::*, chat::*};
use aulora_backend::{Caller, check, execute, query, start};
use serde_json::{Value, json};

#[tokio::test(flavor = "multi_thread")]
async fn a_text_is_stored_sealed_and_only_there() {
    let Some(server) = workspace().await else {
        return;
    };
    // Spaces at both ends belong to the text.
    let secret = " the fox is in the henhouse ";
    let sent = say(&server, "mira", "secret", secret).await;
    run(&server, "owner", react(&sent, "🦊", true))
        .await
        .unwrap();
    let seen = look(&server, "owner", &sent).await.unwrap();
    assert_eq!(seen.body.as_deref(), Some(secret));
    assert_eq!(
        (seen.author, seen.seq, seen.at),
        (id("mira"), 1, server.now())
    );
    assert_eq!(seen.reactions[0].emoji, "🦊");
    for sealed in [
        "SELECT count(*) FROM messages WHERE body LIKE 'aulora-sse-v1.%'",
        "SELECT count(*) FROM reaction_emojis WHERE emoji LIKE 'aulora-sse-v1.%'",
    ] {
        assert_eq!(count(&server, sealed).await, 1);
    }
    // Nothing that a command leaves behind repeats what people wrote.
    for table in [
        "messages",
        "reaction_emojis",
        "receipts",
        "stream_events",
        "jobs",
        "audit_log",
    ] {
        for word in ["henhouse", "🦊"] {
            let found = format!("SELECT count(*) FROM {table} t WHERE t::text LIKE '%{word}%'");
            assert_eq!(count(&server, &found).await, 0, "{table} {word}");
        }
    }
    // Sealed for its channel: a copy in another one can't be opened there, and
    // doesn't take the rest of that channel with it.
    let copy = say(&server, "mira", "general", "hello").await;
    say(&server, "mira", "general", "still here").await;
    let steal = format!(
        "UPDATE messages SET body = (SELECT body FROM messages WHERE id = '{}') WHERE id = '{}'",
        sent.id, copy.id
    );
    sql(&server, &steal).await;
    let window = ask(&server, "theo", history("general", Anchor::Newest))
        .await
        .unwrap();
    assert_eq!(bodies(&window.messages), ["-", "still here"]);
    assert_eq!(window.messages[0].deleted_at, None);
    server.close().await;
}

/// Runs everything that someone can do to messages in `general`, and returns why
/// each was refused. `None` worked.
async fn attempts(
    server: &Fixture,
    caller: &Caller,
    own: &Sent,
    other: &Sent,
) -> Vec<Option<Code>> {
    let commands = [
        ("chat.send", json!({"channel": "general", "body": "x"})),
        (
            "chat.send",
            json!({"channel": "general", "body": "x", "thread": other.id}),
        ),
        ("chat.edit", json!({"message": own.id, "body": "x"})),
        ("chat.edit", json!({"message": other.id, "body": "x"})),
        ("chat.delete", json!({"message": other.id})),
        ("chat.pin", json!({"message": other.id, "pinned": true})),
        (
            "chat.react",
            json!({"message": other.id, "emoji": "👍", "on": true}),
        ),
        ("chat.mark_read", json!({"channel": "general", "seq": 1})),
        ("chat.see_thread", json!({"thread": other.id, "seq": 1})),
        (
            "chat.follow_thread",
            json!({"thread": other.id, "following": true}),
        ),
    ];
    let mut codes = Vec::new();
    for (name, args) in commands {
        let call = aulora_api::Call {
            op: id(&format!("op-{}", rand::random::<u64>())),
            epoch: server.now(),
            name: name.into(),
            args,
        };
        let result = execute(&server.state, caller, &call).await;
        codes.push(result.err().map(|error| error.code()));
    }
    codes
}

/// The last three of [`attempts`] only move the caller's own marks.
const MARKS: usize = 3;

fn questions(message: &Sent) -> Vec<(&'static str, Value)> {
    let from = json!({"type": "newest"});
    vec![
        ("chat.history", json!({"channel": "general", "from": from})),
        ("chat.thread", json!({"thread": message.id, "from": from})),
        ("chat.locate", json!({"message": message.id})),
        ("chat.archive", json!({"channel": "general"})),
        ("chat.pins", json!({"channel": "general"})),
        (
            "chat.reactors",
            json!({"message": message.id, "emoji": "👍"}),
        ),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_works_without_the_right_for_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let own = say(&server, "mira", "general", "mine").await;
    let other = say(&server, "theo", "general", "theirs").await;
    let (mira, _) = server.sign_in("mira").await;
    let (stranger, _) = server.sign_in("stranger").await;

    // Whoever isn't a member learns nothing.
    let codes = attempts(&server, &stranger, &own, &other).await;
    assert_eq!(codes, vec![Some(Code::NotFound); codes.len()]);
    for (name, args) in questions(&other) {
        let refused = query(&server.state, &stranger, name, args).await;
        assert_eq!(code(refused), Code::NotFound, "{name}");
    }

    // A member who sees the channel and may do nothing else in it.
    without(&server, &EVERYONE_MAY[1..]).await;
    let codes = attempts(&server, &mira, &other, &other).await;
    assert_eq!(codes, vec![Some(Code::Denied); codes.len()]);
    for (name, args) in questions(&other) {
        let refused = query(&server.state, &mira, name, args).await;
        assert_eq!(code(refused), Code::Denied, "{name}");
    }
    assert!(look(&server, "mira", &other).await.is_none());
    assert_eq!(unread(&server, "mira", "general").await, None);

    // Without seeing the channel there is no channel.
    without(&server, &[Permission::ViewChannel]).await;
    let codes = attempts(&server, &mira, &own, &other).await;
    assert_eq!(codes, vec![Some(Code::NotFound); codes.len()]);

    // Each right for itself.
    let with_file = SendMessage {
        attachments: ids(&["a"]),
        ..text("general", "x")
    };
    for (missing, message) in [
        (Permission::SendInThreads, reply(&other, "x")),
        (Permission::CreateThreads, reply(&other, "x")),
        (Permission::AttachFiles, with_file),
    ] {
        without(&server, &[missing]).await;
        let refused = run(&server, "mira", message).await;
        assert_eq!(code(refused), Code::Denied, "{missing:?}");
    }

    // Not even an owner reads a conversation or a private channel of others.
    without(&server, &[]).await;
    let hidden = say(&server, "theo", "direct", "between us").await;
    assert!(look(&server, "owner", &hidden).await.is_none());
    let peek = ask(&server, "owner", history("direct", Anchor::Newest)).await;
    assert_eq!(code(peek), Code::NotFound);
    let meddle = run(&server, "owner", delete(&hidden)).await;
    assert_eq!(code(meddle), Code::NotFound);
    let intrude = run(&server, "theo", text("secret", "x")).await;
    assert_eq!(code(intrude), Code::NotFound);
    // Of all this only what was allowed is there.
    assert_eq!(count(&server, "SELECT count(*) FROM messages").await, 3);
    assert_eq!(count(&server, "SELECT count(*) FROM reactions").await, 0);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_timeout_leaves_reading_and_an_archive_takes_nothing_new() {
    let Some(server) = workspace().await else {
        return;
    };
    let own = say(&server, "mira", "general", "mine").await;
    let other = say(&server, "theo", "general", "theirs").await;
    let (mira, _) = server.sign_in("mira").await;
    let until = server.now() + 60_000;
    let timeout = format!("UPDATE members SET timeout_until = {until} WHERE user_id = 'mira'");
    sql(&server, &timeout).await;
    let codes = attempts(&server, &mira, &own, &other).await;
    let (writes, marks) = codes.split_at(codes.len() - MARKS);
    assert_eq!(writes, vec![Some(Code::Denied); writes.len()]);
    assert_eq!(marks, [None; MARKS]);
    let withdraw = run(&server, "mira", delete(&own)).await;
    assert_eq!(code(withdraw), Code::Denied);
    ask(&server, "mira", history("general", Anchor::Newest))
        .await
        .unwrap();
    server.advance(60_000);
    say(&server, "mira", "general", "back again").await;

    run(&server, "mod", pin(&other, true)).await.unwrap();
    sql(
        &server,
        "UPDATE channels SET archived = true WHERE id = 'general'",
    )
    .await;
    // Not for moderators or owners either.
    for user in ["mira", "mod", "owner"] {
        let (caller, _) = server.sign_in(user).await;
        for message in [text("general", "x"), reply(&other, "x")] {
            assert_eq!(code(run(&server, user, message).await), Code::Denied);
        }
        assert_eq!(
            code(run(&server, user, react(&other, "👍", true)).await),
            Code::Denied
        );
        for (name, args) in questions(&other) {
            query(&server.state, &caller, name, args).await.unwrap();
        }
    }
    assert_eq!(
        code(run(&server, "mira", edit(&own, "x")).await),
        Code::Denied
    );
    assert_eq!(
        code(run(&server, "mod", pin(&own, true)).await),
        Code::Denied
    );
    // What is there can still be read, moderated and taken back.
    run(&server, "mod", pin(&other, false)).await.unwrap();
    run(&server, "mod", delete(&other)).await.unwrap();
    run(&server, "mira", delete(&own)).await.unwrap();
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_has_text_or_attachments_and_an_end() {
    let Some(server) = workspace().await else {
        return;
    };
    // The limit counts as JavaScript does: a fox is two.
    let foxes = "🦊".repeat(MAX_BODY / 2);
    let long = say(&server, "mira", "general", &foxes).await;
    let too_long = format!("{foxes}x");
    for body in ["", "  \n\t", "\u{feff}", too_long.as_str()] {
        let refused = run(&server, "mira", text("general", body)).await;
        assert_eq!(code(refused), Code::Invalid, "{body:?}");
        let refused = run(&server, "mira", edit(&long, body)).await;
        assert_eq!(code(refused), Code::Invalid, "{body:?}");
    }

    sql(
        &server,
        "INSERT INTO uploads SELECT 'u' || n, 'mira' FROM generate_series(1, 12) n;
         INSERT INTO uploads VALUES ('t1', 'theo')",
    )
    .await;
    let attach = |body: &str, files: &[&str]| SendMessage {
        attachments: ids(files),
        ..text("general", body)
    };
    let many: Vec<String> = (1..=11).map(|n| format!("u{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    for (files, expected) in [
        (&many[..], Code::Invalid),
        (&["u1", "u1"][..], Code::Invalid),
        // Someone else's, one that doesn't exist, and a good one beside it.
        (&["u1", "t1"][..], Code::NotFound),
        (&["u1", "missing"][..], Code::NotFound),
    ] {
        let refused = run(&server, "mira", attach("", files)).await;
        assert_eq!(code(refused), expected, "{files:?}");
    }
    let taken = "SELECT count(*) FROM uploads WHERE message IS NOT NULL";
    assert_eq!(count(&server, taken).await, 0);
    // Files alone are enough, and keep their order. The text can go later.
    let sent = run(&server, "mira", attach("", &["u2", "u1"]))
        .await
        .unwrap();
    let seen = look(&server, "theo", &sent).await.unwrap();
    assert_eq!(seen.attachments, ids(&["u2", "u1"]));
    run(&server, "mira", edit(&sent, "look")).await.unwrap();
    run(&server, "mira", edit(&sent, "")).await.unwrap();
    let again = run(&server, "mira", attach("again", &["u1"])).await;
    assert_eq!(code(again), Code::NotFound);
    run(&server, "mira", delete(&sent)).await.unwrap();
    let gone = "SELECT count(*) FROM uploads WHERE message = 'gone'";
    assert_eq!(count(&server, gone).await, 2);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_is_sent_once_whatever_happens_to_the_answer() {
    let Some(server) = workspace().await else {
        return;
    };
    let (mira, _) = server.sign_in("mira").await;
    let state = &server.state;
    let sent = "SELECT count(*) FROM messages";
    // Two workers at once.
    let once = call("one", server.now(), &text("general", "once"));
    let (one, two) = tokio::join!(execute(state, &mira, &once), execute(state, &mira, &once));
    let output = one.unwrap();
    assert_eq!(output, two.unwrap());
    assert_eq!(count(&server, sent).await, 1);

    // The answer is lost, and the server is another one when the client asks.
    let settings = state.settings().clone();
    let (_, second) = start(state.pool().clone(), settings, with_uploads())
        .await
        .unwrap();
    server.advance(60_000);
    let later = call("one", server.now(), &text("general", "once"));
    assert_eq!(
        check(&second, &mira, &later).await.unwrap(),
        Some(output.clone())
    );
    assert_eq!(execute(&second, &mira, &later).await.unwrap(), output);
    assert_eq!(count(&server, sent).await, 1);
    let heard = "SELECT count(*) FROM happenings";
    assert_eq!(count(&server, heard).await, 1);

    // Two servers at once, with different messages of many people.
    let mut tasks = Vec::new();
    for n in 0..60 {
        let (caller, _) = server.sign_in(["mira", "theo", "mod"][n % 3]).await;
        let state = [state, &second][n % 2].clone();
        let channel = ["general", "random"][n / 2 % 2];
        let message = call(&format!("many-{n}"), server.now(), &text(channel, "x"));
        tasks.push(tokio::spawn(async move {
            execute(&state, &caller, &message).await
        }));
    }
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    // Every place is taken once, without a hole.
    for (channel, expected) in [("general", 31), ("random", 30)] {
        let places: (i64, i64, i64) = sqlx::query_as(
            "SELECT count(DISTINCT seq), min(seq), max(seq) FROM messages WHERE channel_id = $1",
        )
        .bind(channel)
        .fetch_one(state.pool())
        .await
        .unwrap();
        assert_eq!(places, (expected, 1, expected));
    }

    // A feature that refuses takes the whole message back.
    let refused = run(&server, "mira", text("general", "refuse this")).await;
    assert_eq!(code(refused), Code::Conflict);
    assert_eq!(count(&server, sent).await, 61);
    assert_eq!(count(&server, heard).await, 61);
    server.close().await;
}

/// The clocks of two servers can differ, and a command can be slow.
#[tokio::test(flavor = "multi_thread")]
async fn places_and_times_give_the_same_order() {
    let Some(server) = workspace().await else {
        return;
    };
    let first = say(&server, "mira", "general", "first").await;
    server.advance(-5_000);
    let second = say(&server, "theo", "general", "second").await;
    assert!(second.seq > first.seq);
    assert_eq!(second.at, first.at);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sending_has_a_limit_that_operators_can_set() {
    let Some(server) = workspace_with(|env| env.clone()).await else {
        return;
    };
    for n in 0..30 {
        say(&server, "mira", "general", &n.to_string()).await;
    }
    let refused = run(&server, "mira", text("general", "x")).await;
    assert_eq!(code(refused), Code::RateLimited);
    // The others have their own.
    say(&server, "theo", "general", "x").await;
    server.advance(1_000);
    for _ in 0..3 {
        say(&server, "mira", "general", "x").await;
    }
    let refused = run(&server, "mira", text("general", "x")).await;
    assert_eq!(code(refused), Code::RateLimited);
    server.close().await;

    let strict = |env: &aulora_backend::Env| {
        env.with("SEND_RATE_LIMIT", "2")
            .with("SEND_RATE_WINDOW_MS", "60000")
    };
    let server = workspace_with(strict).await.unwrap();
    for _ in 0..2 {
        say(&server, "mira", "general", "x").await;
    }
    server.advance(29_000);
    let refused = run(&server, "mira", text("general", "x")).await;
    assert_eq!(code(refused), Code::RateLimited);
    server.advance(1_000);
    say(&server, "mira", "general", "x").await;
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_changes_the_text_and_a_moderators_is_logged() {
    let Some(server) = workspace().await else {
        return;
    };
    let sent = run(&server, "mira", naming("hello @theo", &["theo"]))
        .await
        .unwrap();
    server.advance(10);
    run(&server, "mira", edit(&sent, "hello")).await.unwrap();
    let logged = "SELECT count(*) FROM audit_log";
    assert_eq!(count(&server, logged).await, 0);
    let seen = look(&server, "theo", &sent).await.unwrap();
    assert_eq!(seen.body.as_deref(), Some("hello"));
    assert_eq!(seen.edited_at, Some(server.now()));
    assert_eq!((seen.at, seen.seq), (sent.at, sent.seq));
    // Nobody is named again, and nobody is forgotten.
    assert!(seen.mentions_me);
    assert_eq!(
        unread(&server, "theo", "general").await.unwrap().mentions,
        1
    );

    assert_eq!(
        code(run(&server, "theo", edit(&sent, "x")).await),
        Code::Denied
    );
    run(&server, "mod", edit(&sent, "[removed]")).await.unwrap();
    let entry: (String, String, String, Value) =
        sqlx::query_as("SELECT actor, action, target, metadata FROM audit_log")
            .fetch_one(server.state.pool())
            .await
            .unwrap();
    assert_eq!(entry.0, "mod");
    assert_eq!(entry.1, "message.edit");
    assert_eq!(entry.2, sent.id.as_str());
    assert_eq!(entry.3, json!({"author": "mira", "channel": "general"}));

    run(&server, "mira", delete(&sent)).await.unwrap();
    assert_eq!(
        code(run(&server, "mira", edit(&sent, "x")).await),
        Code::Conflict
    );
    assert_eq!(
        strings(&server, "SELECT what FROM happenings ORDER BY n").await,
        [
            "posted hello @theo theo",
            "edited hello",
            "edited [removed]",
            "deleted 1"
        ]
    );
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_of_an_older_text_goes_over_nothing() {
    let Some(server) = workspace().await else {
        return;
    };
    let sent = say(&server, "mira", "general", "We met at 10").await;
    // The laptop and the phone both show the text as it was sent.
    run(&server, "mira", correct(&sent, 0, "We meet at 11"))
        .await
        .unwrap();
    let late = run(&server, "mira", correct(&sent, 0, "We meet at 10")).await;
    assert_eq!(code(late), Code::Conflict);
    // A moderator's is no exception.
    let late = run(&server, "mod", correct(&sent, 0, "[removed]")).await;
    assert_eq!(code(late), Code::Conflict);
    let now = look(&server, "theo", &sent).await.unwrap();
    assert_eq!(now.body.as_deref(), Some("We meet at 11"));
    // The same words again change nothing, such as after an answer that got lost.
    run(&server, "mira", correct(&sent, 0, "We meet at 11"))
        .await
        .unwrap();
    let again = look(&server, "theo", &sent).await.unwrap();
    assert_eq!(again.revision(), now.revision());

    // Whoever has seen the newer text can change it, and no time passes on this clock.
    run(&server, "mod", correct(&sent, now.revision(), "At noon"))
        .await
        .unwrap();
    let last = look(&server, "theo", &sent).await.unwrap();
    assert_eq!(last.body.as_deref(), Some("At noon"));
    assert!(last.revision() > now.revision());
    let late = run(&server, "mira", correct(&sent, now.revision(), "At one")).await;
    assert_eq!(code(late), Code::Conflict);
    // A program that says nothing of it changes its message as before.
    run(&server, "mira", edit(&sent, "At two")).await.unwrap();
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_message_leaves_only_its_marker() {
    let Some(server) = workspace().await else {
        return;
    };
    let sent = run(&server, "mira", naming("private matter", &["theo"]))
        .await
        .unwrap();
    let quoting = SendMessage {
        reply_to: Some(sent.id.clone()),
        ..text("general", "what?")
    };
    let answer = run(&server, "theo", quoting).await.unwrap();
    let quote = look(&server, "mod", &answer).await.unwrap().reply_to;
    let quote = quote.unwrap();
    assert_eq!(quote.author, id("mira"));
    assert_eq!(quote.excerpt.as_deref(), Some("private matter"));
    run(&server, "theo", react(&sent, "👍", true))
        .await
        .unwrap();
    run(&server, "mod", pin(&sent, true)).await.unwrap();

    assert_eq!(
        code(run(&server, "theo", delete(&sent)).await),
        Code::Denied
    );
    // Two moderators at once are one deletion.
    let (one, two) = tokio::join!(
        run(&server, "mod", delete(&sent)),
        run(&server, "owner", delete(&sent))
    );
    one.unwrap();
    two.unwrap();
    let logged = "SELECT count(*) FROM audit_log WHERE action = 'message.delete'";
    assert_eq!(count(&server, logged).await, 1);
    let seen = look(&server, "theo", &sent).await.unwrap();
    assert_eq!(seen.deleted_at, Some(server.now()));
    assert_eq!((seen.body, seen.pinned_at), (None, None));
    assert_eq!(seen.mentions, Mentions::default());
    assert!(!seen.mentions_me && seen.reactions.is_empty());
    // It is really gone, and not only hidden.
    for left in [
        "SELECT count(*) FROM messages WHERE deleted_at IS NOT NULL AND body IS NOT NULL",
        "SELECT count(*) FROM reactions",
        "SELECT count(*) FROM reaction_emojis",
        "SELECT count(*) FROM message_mentions",
    ] {
        assert_eq!(count(&server, left).await, 0, "{left}");
    }
    let quote = look(&server, "mod", &answer).await.unwrap().reply_to;
    assert_eq!(quote.unwrap().excerpt, None);
    for refused in [
        run(&server, "theo", react(&sent, "👍", true)).await,
        run(&server, "mod", pin(&sent, true)).await,
    ] {
        assert_eq!(code(refused), Code::Conflict);
    }
    // One's own needs no entry in the log.
    run(&server, "theo", delete(&answer)).await.unwrap();
    assert_eq!(count(&server, logged).await, 1);

    let elsewhere = say(&server, "mira", "random", "elsewhere").await;
    let quoting = SendMessage {
        reply_to: Some(elsewhere.id),
        ..text("general", "x")
    };
    assert_eq!(code(run(&server, "mira", quoting).await), Code::NotFound);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pin_is_announced_once_and_listed_newest_first() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut sent = Vec::new();
    for n in 0..60 {
        sent.push(say(&server, "mira", "general", &n.to_string()).await);
    }
    assert_eq!(
        code(run(&server, "mira", pin(&sent[0], true)).await),
        Code::Denied
    );
    let (one, two) = tokio::join!(
        run(&server, "mod", pin(&sent[0], true)),
        run(&server, "owner", pin(&sent[0], true))
    );
    one.unwrap();
    two.unwrap();
    let lines = "SELECT count(*) FROM messages WHERE system_kind = 'pin'";
    assert_eq!(count(&server, lines).await, 1);
    let window = ask(&server, "theo", history("general", Anchor::Newest))
        .await
        .unwrap();
    let line = window.messages.last().unwrap();
    let pinned = System {
        kind: "pin".into(),
        target: Some(sent[0].id.clone()),
    };
    assert_eq!(line.system, Some(pinned));
    assert_eq!(line.body.as_deref(), Some(""));
    let line = Sent {
        id: line.id.clone(),
        seq: line.seq,
        at: line.at,
    };
    for user in ["mod", "owner"] {
        // Whoever pinned it can't put words into the line.
        let written = run(&server, user, edit(&line, "x")).await;
        assert_eq!(code(written), Code::Invalid);
        let pinned = run(&server, user, pin(&line, true)).await;
        assert_eq!(code(pinned), Code::Invalid);
    }
    // Unpinning is quiet.
    run(&server, "mod", pin(&sent[0], false)).await.unwrap();
    assert_eq!(count(&server, lines).await, 1);

    for message in &sent {
        server.advance(1);
        run(&server, "mod", pin(message, true)).await.unwrap();
    }
    run(&server, "mira", delete(&sent[58])).await.unwrap();
    let mut found = Vec::new();
    let mut before = None;
    loop {
        let question = Pins {
            channel: id("general"),
            before,
        };
        let page = ask(&server, "theo", question).await.unwrap();
        found.extend(page.items.into_iter().map(|message| message.id));
        before = page.next;
        if before.is_none() {
            break;
        }
    }
    let expected: Vec<Id> = sent
        .iter()
        .rev()
        .map(|message| message.id.clone())
        .filter(|message| *message != sent[58].id)
        .collect();
    assert_eq!(found, expected);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reaction_counts_once_for_each_person() {
    let Some(server) = workspace().await else {
        return;
    };
    let sent = say(&server, "mira", "general", "ship it").await;
    let people = ["mira", "theo", "mod", "owner"];
    // All at once, and each of them twice.
    let mut tasks = Vec::new();
    for user in people.iter().chain(&people) {
        let (caller, _) = server.sign_in(user).await;
        let op = format!("op-{}", rand::random::<u64>());
        let call = call(&op, server.now(), &react(&sent, "👍", true));
        let state = server.state.clone();
        tasks.push(tokio::spawn(async move {
            execute(&state, &caller, &call).await
        }));
    }
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    server.advance(1);
    run(&server, "theo", react(&sent, "❤️", true))
        .await
        .unwrap();
    let rows = "SELECT count(*) FROM reaction_emojis";
    assert_eq!(count(&server, rows).await, 2);
    let seen = look(&server, "mira", &sent).await.unwrap().reactions;
    assert_eq!((seen[0].emoji.as_str(), seen[0].count), ("👍", 4));
    assert!(seen[0].mine && seen[0].users.len() == 3);
    assert_eq!((seen[1].emoji.as_str(), seen[1].count), ("❤️", 1));
    assert!(!seen[1].mine);
    let question = Reactors {
        message: sent.id.clone(),
        emoji: "👍".into(),
        after: None,
    };
    let mut reactors = ask(&server, "mira", question).await.unwrap().items;
    reactors.sort();
    assert_eq!(reactors, ids(&["mira", "mod", "owner", "theo"]));

    // Taking back twice is the same as once, and only one's own goes.
    for _ in 0..2 {
        run(&server, "theo", react(&sent, "👍", false))
            .await
            .unwrap();
        run(&server, "theo", react(&sent, "❤️", false))
            .await
            .unwrap();
    }
    let seen = look(&server, "theo", &sent).await.unwrap().reactions;
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].count, seen[0].mine), (3, false));
    let heard = "SELECT count(*) FROM happenings WHERE what LIKE 'reacted theo%'";
    assert_eq!(count(&server, heard).await, 4);

    for bad in ["", "a b", "a\n", &"x".repeat(65)] {
        let refused = run(&server, "mira", react(&sent, bad, true)).await;
        assert_eq!(code(refused), Code::Invalid, "{bad:?}");
    }
    for n in 0..49 {
        run(&server, "mira", react(&sent, &format!("e{n}"), true))
            .await
            .unwrap();
    }
    let refused = run(&server, "mira", react(&sent, "one-more", true)).await;
    assert_eq!(code(refused), Code::Conflict);
    // Joining one that is there still works.
    run(&server, "theo", react(&sent, "e7", true))
        .await
        .unwrap();
    server.close().await;
}
