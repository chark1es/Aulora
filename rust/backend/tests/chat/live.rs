//! What arrives on a socket, in which order, and when it stops.
use crate::{
    support::{Fixture, Socket, call, server_with},
    world::*,
};
use aulora_api::{Client, Code, Server, access::*, chat::*};
use aulora_api_client::News;
use aulora_backend::{execute, start};
use aulora_client_chat::Track;
use aulora_conversation::{Conversation, Now};
use serde_json::{Value, json};
use std::time::Duration;

const MOMENT: Duration = Duration::from_millis(400);

/// Reads events until this place. Returns each message once, with its latest
/// text, in the order in which they came, and checks that no place is missing or repeated.
async fn follow(socket: &mut Socket, from: i64, until: i64) -> Vec<Message> {
    let mut messages: Vec<Message> = Vec::new();
    for expected in from + 1..=until {
        let (seq, data) = event(socket).await;
        assert_eq!(seq, expected);
        if let Some(data) = data {
            let message: Message = serde_json::from_value(data).unwrap();
            messages.retain(|other| other.id != message.id);
            messages.push(message);
        }
    }
    messages
}

async fn head(server: &Fixture, stream: &str) -> i64 {
    let head = format!("SELECT head FROM stream_heads WHERE stream = '{stream}'");
    count(server, &head).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reader_who_comes_back_misses_nothing_and_gets_nothing_twice() {
    let Some(server) = workspace().await else {
        return;
    };
    say(&server, "mira", "general", "before").await;
    let mut theo = connect(&server, "theo").await;
    let (snapshot, cursor) = open::<ChannelSnapshot>(&mut theo, "chat:general").await;
    assert_eq!(bodies(&snapshot.window.messages), ["before"]);
    assert!(!snapshot.window.older && !snapshot.window.newer);
    assert_eq!(snapshot.read, 0);

    // Many people write at once, through two servers on one database.
    let settings = server.state.settings().clone();
    let (_, second) = start(server.state.pool().clone(), settings, with_uploads())
        .await
        .unwrap();
    let storm = async |round: usize| {
        let mut tasks = Vec::new();
        for n in 0..30 {
            let (caller, _) = server.sign_in(["mira", "mod", "owner"][n % 3]).await;
            let state = [&server.state, &second][n % 2].clone();
            let message = text("general", &format!("{round}-{n}"));
            let message = call(&format!("{round}-{n}"), server.now(), &message);
            tasks.push(tokio::spawn(async move {
                execute(&state, &caller, &message).await
            }));
        }
        for task in tasks {
            task.await.unwrap().unwrap();
        }
    };
    storm(1).await;
    let first = head(&server, "chat:general").await;
    let seen = follow(&mut theo, cursor, first).await;
    assert_eq!(seen.len(), 30);
    assert!(seen.is_sorted_by_key(|message| message.seq));
    drop(theo);
    storm(2).await;
    let edited = seen[0].id.clone();
    let author = seen[0].author.to_string();
    let change = Edit {
        message: edited.clone(),
        body: "changed".into(),
    };
    run(&server, &author, change).await.unwrap();
    let last = Delete {
        message: seen[1].id.clone(),
    };
    let author = seen[1].author.to_string();
    run(&server, &author, last).await.unwrap();

    let mut theo = connect(&server, "theo").await;
    theo.subscribe("chat:general", Some(first)).await;
    let until = head(&server, "chat:general").await;
    let missed = follow(&mut theo, first, until).await;
    assert_eq!(missed.len(), 32);
    assert!(missed[..30].is_sorted_by_key(|message| message.seq));
    assert_eq!(missed[30].id, edited);
    assert_eq!(missed[30].body.as_deref(), Some("changed"));
    assert!(missed[31].deleted_at.is_some() && missed[31].body.is_none());
    let ready = Server::Ready {
        stream: "chat:general".into(),
        cursor: until,
    };
    assert_eq!(theo.next().await, Some(ready));
    // What arrived live is what a new reader finds.
    let window = ask(&server, "theo", history("general", Anchor::After(1)))
        .await
        .unwrap();
    assert_eq!(window.messages.len(), 60);
    for message in missed {
        assert!(window.messages.contains(&message), "{message:?}");
    }
    server.close().await;
}

/// Whoever has a list of threads doesn't have all of their channels open.
#[tokio::test(flavor = "multi_thread")]
async fn a_changed_message_with_replies_moves_the_counts_on() {
    let Some(server) = workspace().await else {
        return;
    };
    let root = say(&server, "mira", "general", "root").await;
    let plain = say(&server, "mira", "general", "plain").await;
    run(&server, "mod", reply(&root, "one")).await.unwrap();
    let before = head(&server, "activity:general").await;
    run(&server, "mira", edit(&plain, "changed")).await.unwrap();
    assert_eq!(head(&server, "activity:general").await, before);
    run(&server, "mira", edit(&root, "changed")).await.unwrap();
    assert_eq!(head(&server, "activity:general").await, before + 1);
    server.close().await;
}

/// The frames go into the clients as they come: into the line of messages that the web shows,
/// and into the whole conversation of the apps.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_was_away_has_every_message_also_one_that_was_changed_since() {
    let Some(server) = workspace().await else {
        return;
    };
    let first = say(&server, "mira", "general", "first").await;
    let mut theo = connect(&server, "theo").await;
    let (snapshot, cursor) = open::<ChannelSnapshot>(&mut theo, "chat:general").await;
    drop(theo);
    let now = Now {
        ticks: 0,
        server: server.now(),
    };
    let (mut native, _) = Conversation::new(id("general"), id("theo"));
    native.opened(None, now);
    let found = News::Snapshot {
        stream: "chat:general".into(),
        head: cursor,
        data: serde_json::to_value(&snapshot).unwrap(),
    };
    native.hear(&found, now);
    let mut web = Track::new(None, snapshot.window);

    let one = say(&server, "mira", "general", "one").await;
    let two = say(&server, "mira", "general", "two").await;
    let like = react(&one, "👍", true);
    run(&server, "mod", like).await.unwrap();
    run(&server, "mod", reply(&two, "aside")).await.unwrap();
    say(&server, "mod", "general", "three").await;
    run(&server, "mira", edit(&one, "one, changed"))
        .await
        .unwrap();
    run(&server, "mira", edit(&first, "first, changed"))
        .await
        .unwrap();

    let mut theo = connect(&server, "theo").await;
    theo.subscribe("chat:general", Some(cursor)).await;
    loop {
        let news = match theo.next().await {
            Some(Server::Event {
                stream,
                seq,
                kind,
                data,
            }) => {
                if let Some(data) = &data {
                    web.receive(&serde_json::from_value(data.clone()).unwrap());
                }
                News::Event {
                    stream,
                    seq,
                    kind,
                    data,
                }
            }
            Some(Server::Ready { .. }) => break,
            other => panic!("no event but {other:?}"),
        };
        native.hear(&news, now);
    }
    let window = ask(&server, "theo", history("general", Anchor::Newest))
        .await
        .unwrap();
    let expected = ["first, changed", "one, changed", "two", "three"];
    assert_eq!(bodies(&window.messages), expected);
    assert!(web.messages().iter().eq(&window.messages));
    let line = native.messages();
    let shown = (0..line.len()).filter_map(|at| Some(line.row(at)?.message));
    assert!(shown.eq(&window.messages));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_burst_about_one_message_is_read_once() {
    let Some(server) = workspace().await else {
        return;
    };
    let sent = say(&server, "mira", "general", "one").await;
    for body in ["two", "three"] {
        run(&server, "mira", edit(&sent, body)).await.unwrap();
    }
    // Another feature adds a kind of its own.
    sql(
        &server,
        "INSERT INTO stream_events VALUES ('chat:general', 4, 'card', '{\"id\": \"x\"}', 1);
         UPDATE stream_heads SET head = 4 WHERE stream = 'chat:general'",
    )
    .await;
    let mut theo = connect(&server, "theo").await;
    theo.subscribe("chat:general", Some(0)).await;
    let (_, data) = event(&mut theo).await;
    assert_eq!(data.unwrap()["body"], "three");
    assert_eq!(event(&mut theo).await, (2, None));
    assert_eq!(event(&mut theo).await, (3, None));
    assert_eq!(event(&mut theo).await, (4, Some(json!({"id": "x"}))));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_full_of_long_texts_still_opens() {
    let Some(server) = workspace().await else {
        return;
    };
    // The worst that a message can be in JSON: six bytes for each character.
    let body = "\u{1}".repeat(MAX_BODY);
    let (mira, _) = server.sign_in("mira").await;
    for n in 0..100 {
        let message = call(&format!("op-{n}"), server.now(), &text("general", &body));
        execute(&server.state, &mira, &message).await.unwrap();
    }
    let mut theo = connect(&server, "theo").await;
    let (snapshot, _) = open::<ChannelSnapshot>(&mut theo, "chat:general").await;
    let window = snapshot.window;
    assert!((50..100).contains(&window.messages.len()));
    assert!(window.older);
    // The newest ones are there, and the others follow from the first of them.
    assert_eq!(window.messages.last().unwrap().seq, 100);
    let before = Anchor::Before(window.messages[0].seq);
    let rest = ask(&server, "theo", history("general", before))
        .await
        .unwrap();
    assert_eq!(rest.messages.len() + window.messages.len(), 100);
    server.close().await;
}

/// The next frame has to end this stream.
async fn closed(socket: &mut Socket, stream: &str, code: Code) {
    match socket.next().await {
        Some(Server::Closed {
            stream: name,
            error,
        }) => {
            assert_eq!((name.as_str(), error.code), (stream, code));
        }
        other => panic!("{stream} is still open: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_arrives_once_access_is_lost() {
    let Some(server) = workspace().await else {
        return;
    };
    sql(
        &server,
        "INSERT INTO channel_members VALUES ('secret', 'theo', 1);
         UPDATE roles SET permissions = permissions | 2 WHERE id = 'mods';
         INSERT INTO channel_members VALUES ('secret', 'mod', 1)",
    )
    .await;
    let mut theo = connect(&server, "theo").await;
    let mut cursors = Vec::new();
    for stream in ["chat:secret", "activity:secret"] {
        cursors.push(open::<Value>(&mut theo, stream).await.1);
    }
    // People go on writing while someone is put out.
    let writing = tokio::spawn({
        let state = server.state.clone();
        let (mira, _) = server.sign_in("mira").await;
        let now = server.now();
        async move {
            for n in 0..200 {
                let message = call(&format!("w-{n}"), now, &text("secret", &format!("w{n}")));
                execute(&state, &mira, &message).await.unwrap();
            }
        }
    });
    let remove = RemoveChannelMember {
        channel: id("secret"),
        user: id("theo"),
    };
    run(&server, "mod", remove).await.unwrap();
    // The command has answered. Everything that was still allowed is on the
    // way already, and ends with both streams closed.
    let marker = say(&server, "mira", "secret", "after theo left").await;
    let mut open_streams = 2;
    while open_streams > 0 {
        match theo.next().await.unwrap() {
            Server::Closed { error, .. } => {
                assert_eq!(error.code, Code::NotFound);
                open_streams -= 1;
            }
            Server::Event { data, .. } => {
                let text = data.unwrap_or_default().to_string();
                assert!(!text.contains(marker.id.as_str()), "{text}");
            }
            other => panic!("{other:?}"),
        }
    }
    writing.await.unwrap();
    assert!(theo.quiet(MOMENT).await);
    // Not by coming back with a cursor either, and not by asking.
    for (stream, cursor) in ["chat:secret", "activity:secret"].iter().zip(cursors) {
        theo.subscribe(stream, Some(cursor)).await;
        closed(&mut theo, stream, Code::NotFound).await;
    }
    assert!(look(&server, "theo", &marker).await.is_none());

    // A right that a role loses ends the content and the counts.
    let mut theo = connect(&server, "theo").await;
    open::<Value>(&mut theo, "chat:general").await;
    open::<Value>(&mut theo, "activity:general").await;
    let set = SetRolePermissions {
        role: id("everyone"),
        permissions: Permissions::of(&[Permission::ViewChannel, Permission::SendMessages]),
        before: None,
    };
    run(&server, "owner", set).await.unwrap();
    // Both end at once, and which of them is first says nothing.
    let mut ended = Vec::new();
    for _ in 0..2 {
        match theo.next().await {
            Some(Server::Closed { stream, error }) => ended.push((stream, error.code)),
            other => panic!("a stream is still open: {other:?}"),
        }
    }
    ended.sort_by(|a, b| a.0.cmp(&b.0));
    let both = ["activity:general", "chat:general"].map(|name| (name.to_owned(), Code::Denied));
    assert_eq!(ended, both);
    say(&server, "theo", "general", "into the dark").await;
    assert!(theo.quiet(MOMENT).await);

    // Streams that never were anyone's business.
    for stream in ["chat:direct", "chat:", "chat:missing", "activity:direct"] {
        let mut owner = connect(&server, "owner").await;
        owner.subscribe(stream, None).await;
        closed(&mut owner, stream, Code::NotFound).await;
    }
    server.close().await;
}

fn typing(stream: &str, data: Value) -> Client {
    Client::Signal {
        stream: stream.into(),
        kind: "typing".into(),
        data,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn typing_reaches_the_others_and_is_never_stored() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut mira = connect(&server, "mira").await;
    let mut theo = connect(&server, "theo").await;
    for socket in [&mut mira, &mut theo] {
        open::<Value>(socket, "chat:general").await;
    }
    // From here on, every statement that could write leaves a trace.
    sql(
        &server,
        "CREATE TABLE written (name text);
         CREATE FUNCTION trace() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN INSERT INTO written VALUES (TG_TABLE_NAME); RETURN NULL; END $$;
         DO $$ DECLARE t text; BEGIN
            FOR t IN SELECT tablename FROM pg_tables
                WHERE schemaname = current_schema() AND tablename <> 'written' LOOP
                EXECUTE format('CREATE TRIGGER trace AFTER INSERT OR UPDATE OR DELETE ON %I
                    FOR EACH STATEMENT EXECUTE FUNCTION trace()', t);
            END LOOP; END $$;",
    )
    .await;
    let written = "SELECT count(*) FROM written";
    let on = json!({"typing": true, "thread": null});
    mira.send(&typing("chat:general", on.clone())).await;
    let expected = |until: i64| {
        Some(Server::Signal {
            stream: "chat:general".into(),
            kind: "typing".into(),
            data: json!({"user": "mira", "thread": null, "until": until}),
        })
    };
    assert_eq!(theo.next().await, expected(server.now() + TYPING_MS));
    let off = json!({"typing": false});
    mira.send(&typing("chat:general", off)).await;
    assert_eq!(theo.next().await, expected(server.now()));
    assert!(mira.quiet(MOMENT).await);
    assert_eq!(count(&server, written).await, 0);

    // Nonsense, and people who can't write, are ignored. They can still read.
    let timeout = "UPDATE members SET timeout_until = 9000000000000 WHERE user_id = 'mira'";
    for (change, back, data) in [
        (
            "SELECT 1",
            "SELECT 1",
            json!({"typing": true, "user": "owner"}),
        ),
        (
            timeout,
            "UPDATE members SET timeout_until = NULL",
            on.clone(),
        ),
        (
            "UPDATE channels SET archived = true",
            "UPDATE channels SET archived = false",
            on.clone(),
        ),
    ] {
        sql(&server, change).await;
        mira.send(&typing("chat:general", data)).await;
        assert!(theo.quiet(MOMENT).await, "{change}");
        sql(&server, back).await;
        // The trace works, or nothing above would mean anything.
        assert!(count(&server, written).await > 0 || change == "SELECT 1");
        let sent = say(&server, "theo", "general", "still there?").await;
        for socket in [&mut mira, &mut theo] {
            let (_, data) = event(socket).await;
            assert_eq!(data.unwrap()["id"], sent.id.as_str(), "{change}");
        }
    }
    // Nobody types into a channel that they don't follow.
    mira.send(&typing("chat:direct", on)).await;
    assert!(theo.quiet(MOMENT).await);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_of_channels_follows_counts_without_content() {
    let Some(server) = workspace().await else {
        return;
    };
    say(&server, "mira", "general", "one").await;
    let counts = unread(&server, "theo", "general").await.unwrap();
    assert_eq!((counts.unread, counts.cursor), (1, 1));
    // From the counts to the stream without a gap.
    say(&server, "mira", "general", "two").await;
    let mut theo = connect(&server, "theo").await;
    theo.subscribe("activity:general", Some(counts.cursor))
        .await;
    let counted = |data: Option<Value>| serde_json::from_value::<Unread>(data.unwrap()).unwrap();
    let (seq, data) = event(&mut theo).await;
    assert_eq!((seq, counted(data).unread), (2, 2));
    assert!(matches!(theo.next().await, Some(Server::Ready { .. })));

    let sent = run(&server, "mira", naming("hi", &["theo"])).await.unwrap();
    let data = event(&mut theo).await.1;
    assert!(!data.as_ref().unwrap().to_string().contains("hi\""));
    let now = counted(data);
    assert_eq!((now.unread, now.mentions), (3, 1));
    assert_eq!(now.last_author, Some(id("mira")));
    assert_eq!(now.last_seq, Some(sent.seq));
    run(&server, "mira", delete(&sent)).await.unwrap();
    let now = counted(event(&mut theo).await.1);
    assert_eq!((now.unread, now.mentions, now.cursor), (2, 0, 4));
    // What changes no count is no news here.
    let kept = say(&server, "theo", "random", "x").await;
    run(&server, "mira", react(&kept, "👍", true))
        .await
        .unwrap();
    assert!(theo.quiet(MOMENT).await);

    // Reading on one device reaches the other one.
    open::<Value>(&mut theo, "user:theo").await;
    let mark = MarkRead {
        channel: id("general"),
        seq: 2,
    };
    run(&server, "theo", mark).await.unwrap();
    let mark = json!({"id": "general", "seq": 2});
    assert_eq!(event(&mut theo).await.1, Some(mark));
    server.close().await;
}

/// The same without the test's own feature, as the product starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_travels_over_one_socket() {
    let Some(server) = server_with(aulora_backend::modules(), |_| {}).await else {
        return;
    };
    let everyone = Permissions::of(EVERYONE_MAY).bits();
    for user in ["mira", "theo"] {
        server.sign_in(user).await;
    }
    sql(
        &server,
        &format!(
            "INSERT INTO roles (id, name, position, permissions)
                VALUES ('everyone', 'everyone', 0, {everyone});
             INSERT INTO members (user_id, joined_at) VALUES ('mira', 1), ('theo', 1);
             INSERT INTO channels (id, kind, created_at) VALUES ('general', 'text', 1)"
        ),
    )
    .await;
    let mut mira = connect(&server, "mira").await;
    let mut theo = connect(&server, "theo").await;
    open::<Value>(&mut theo, "chat:general").await;
    let send = call("op", mira.epoch, &text("general", "hello"));
    mira.send(&Client::Command(send.clone())).await;
    let Some(Server::Done { output, .. }) = mira.next().await else {
        panic!("not sent");
    };
    let sent: Sent = serde_json::from_value(output.clone()).unwrap();
    let (_, data) = event(&mut theo).await;
    let message: Message = serde_json::from_value(data.unwrap()).unwrap();
    assert_eq!((message.id, message.body), (sent.id, Some("hello".into())));
    // The connection breaks before the answer. The next one asks what became
    // of it, and gets the same answer.
    drop(mira);
    let mut mira = connect(&server, "mira").await;
    mira.send(&Client::Check(send)).await;
    let done = Server::Done {
        op: id("op"),
        output,
    };
    assert_eq!(mira.next().await, Some(done));
    server.close().await;
}
