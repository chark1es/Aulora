//! Messages and what people did with them, as the new server shows them.
use crate::{
    content::{account, keys, message, role, server, user, workspace},
    export::{Export, FROZEN, Root},
    support::KEY,
    world::{Server, World, real},
};
use aulora_api::{Id, Query, chat::*};
use aulora_backend::{import::Report, query};
use serde_json::json;

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

pub async fn moved(world: &World, export: &Export) -> Report {
    let digest = export.write(&world.directory);
    world.import(&real(&digest)).await.unwrap()
}

async fn ask<Q: Query>(server: &Server, user: &str, question: Q) -> Q::Output {
    let caller = server.caller(user).await;
    let args = serde_json::to_value(question).unwrap();
    let output = query(&server.state, &caller, Q::NAME, args).await.unwrap();
    serde_json::from_value(output).unwrap()
}

async fn history(server: &Server, user: &str, channel: &str) -> Vec<Message> {
    let question = History {
        channel: id(channel),
        from: Anchor::Newest,
        limit: None,
    };
    ask(server, user, question).await.messages
}

async fn unread(server: &Server, user: &str, channel: &str) -> Unread {
    let channels = vec![id(channel)];
    ask(server, user, UnreadCounts { channels }).await.remove(0)
}

fn names(messages: &[Message]) -> Vec<&str> {
    messages.iter().map(|message| message.id.as_str()).collect()
}

pub fn why<'a>(report: &'a Report, kind: &str, table: &str, id: &str) -> Vec<&'a str> {
    report
        .of_kind(kind)
        .filter(|note| note.table == table && note.id == id)
        .map(|note| note.message.as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn people_find_their_conversations_as_they_left_them() {
    let Some(world) = World::new().await else {
        return;
    };
    let report = moved(&world, &workspace()).await;
    for (kind, table, id, part) in [
        ("left", "messages", "msg11", "gone"),
        ("unresolved", "messages", "msg8", "quotes is gone"),
        ("unresolved", "messages", "msg9", "stands in the channel"),
        ("left", "reactions", "x4", "already"),
        ("left", "reactions", "x5", "deleted"),
        ("left", "reactions", "x6", "gone"),
        ("left", "readStates", "rs2", "marks no message"),
        ("left", "readStates", "rs3", "marks no message"),
        ("left", "readStates", "rs4", "gone"),
        ("left", "readStates", "rs6", "another channel"),
        ("left", "threadParticipants", "tp4", "gone"),
        ("left", "threadParticipants", "tp5", "gone"),
        ("left", "threadParticipants", "tp6", "start a thread"),
    ] {
        let found = why(&report, kind, table, id);
        assert!(
            found.iter().any(|why| why.contains(part)),
            "{table} {id}: {found:?}"
        );
    }
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    let server = world.serve().await.unwrap();

    let list = history(&server, "mira", "c1").await;
    assert_eq!(
        names(&list),
        [
            "msg1", "msg2", "msg3", "msg6", "msg7", "msg8", "msg9", "msg10", "msg13"
        ]
    );
    let of = |name: &str| list.iter().find(|m| m.id.as_str() == name).unwrap();
    let first = of("msg1");
    assert_eq!(first.body.as_deref(), Some("Ship it on Friday"));
    assert_eq!((first.seq, first.pinned_at), (1, Some(77)));
    let replies = first.replies.as_ref().unwrap();
    assert_eq!(replies.count, 2);
    assert_eq!(replies.last_at, FROZEN - 186_000);
    assert_eq!(replies.people, [id("theo"), id("sam")]);

    let second = of("msg2");
    let thumbs: Vec<(&str, u32, bool)> = second
        .reactions
        .iter()
        .map(|r| (r.emoji.as_str(), r.count, r.mine))
        .collect();
    assert_eq!(thumbs, [("👍", 2, true), ("🎉", 1, false)]);

    // Of someone whose account 1.x had deleted.
    let third = of("msg3");
    assert_eq!(third.author, id("deleted"));
    assert_eq!(third.body.as_deref(), Some("msg3"));
    assert_eq!(third.at, FROZEN - 197_000);
    assert_eq!(third.edited_at, Some(80));
    assert_eq!(third.attachments, [id("f1")]);
    assert_eq!(
        third.mentions,
        Mentions {
            users: vec![id("mira"), id("deleted"), id("sam")],
            channels: vec![id("c2")],
            categories: vec![id("k1")],
            ..Mentions::default()
        }
    );
    assert!(third.mentions_me);
    let quote = third.reply_to.as_ref().unwrap();
    assert_eq!(quote.id, id("msg1"));
    assert_eq!(quote.excerpt.as_deref(), Some("Ship it on Friday"));

    let line = System {
        kind: "pin".into(),
        target: Some(id("msg1")),
    };
    assert_eq!(of("msg6").system, Some(line));
    let everyone = &of("msg7").mentions;
    assert!(everyone.everyone && !everyone.here);
    assert_eq!(everyone.users, [id("mira")]);
    assert!(of("msg8").reply_to.is_none() && of("msg9").thread.is_none());
    assert_eq!(of("msg13").author, id("webhook_w1"));

    // Of a deleted message only the marker comes along.
    let erased = of("msg10");
    assert_eq!((erased.deleted_at, erased.pinned_at), (Some(81), None));
    assert!(erased.body.is_none() && !erased.mentions.here);
    let nothing = "messages WHERE id = 'msg5' AND body IS NULL AND attachments = '{}'
        AND mention_users = '{}' AND reply_to IS NULL AND edited_at IS NULL
        AND thread_id = 'msg1' AND deleted_at = 79";
    assert_eq!(world.count(nothing).await, 1);
    let thread = GetThread {
        thread: id("msg1"),
        from: Anchor::Newest,
        limit: None,
    };
    let thread = ask(&server, "mira", thread).await;
    assert_eq!(names(&thread.replies.messages), ["msg4", "msg5", "msg14"]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_someone_has_not_read_stays_unread_and_nothing_else_lights_up() {
    let Some(world) = World::new().await else {
        return;
    };
    moved(&world, &workspace()).await;
    assert!(world.verify(0).await.unwrap().verified);
    let server = world.serve().await.unwrap();
    // After `msg2`: 3, 7, 8, 9 and 13. The pin and the deleted one are quiet.
    let mira = unread(&server, "mira", "c1").await;
    assert_eq!((mira.read, mira.unread), (2, 5));
    assert_eq!((mira.mentions, mira.mass_mentions, mira.threads), (2, 0, 1));
    // `owner` had read up to a reply that is deleted now.
    let owner = unread(&server, "owner", "c1").await;
    assert_eq!((owner.read, owner.unread), (5, 4));
    assert_eq!(
        (owner.mentions, owner.mass_mentions, owner.threads),
        (1, 1, 0)
    );
    // `sam` had no mark, so everything of others is new.
    let sam = unread(&server, "sam", "c1").await;
    assert_eq!((sam.read, sam.unread, sam.mentions), (0, 4, 1));
    assert_eq!(unread(&server, "mira", "c4").await.unread, 1);

    for (user, mentioned, replied) in [
        ("mira", true, false),
        ("owner", false, true),
        ("sam", false, true),
        ("theo", false, true),
    ] {
        let threads = ask(&server, user, Threads { before: None }).await.items;
        assert_eq!(threads.len(), 1, "{user}");
        assert_eq!(threads[0].root.id, id("msg1"));
        assert_eq!(
            (threads[0].mentioned, threads[0].replied),
            (mentioned, replied),
            "{user}"
        );
    }
    let former = "thread_participants WHERE user_id = 'deleted'";
    assert_eq!(world.count(former).await, 0);
    let former = "message_mentions WHERE user_id = 'deleted'";
    assert_eq!(world.count(former).await, 0);
    world.close().await;
}

/// The least that a server can have.
pub fn small() -> (Export, Root) {
    let mut export = Export::empty();
    export.versions = vec![("2", "active")];
    export.active = "2";
    user(&mut export, "owner", "owner@example.com", json!({}));
    account(&mut export, "a1", "owner", "credential", "owner");
    server(&mut export, &["owner"]);
    role(&mut export, "r0", Some("@everyone"), 0, 1);
    keys(&mut export);
    let root = Root::key(KEY);
    for channel in ["c1", "c2"] {
        let row = json!({
            "kind": "text", "overrides": [], "archived": false,
            "nameCiphertext": root.seal("2", "channel.name", "", channel),
        });
        export.row("channels", channel, row);
    }
    (export, root)
}

/// The export has no order that one could rely on. Convex orders by the exact
/// time, and several messages can fall into one millisecond.
#[tokio::test(flavor = "multi_thread")]
async fn places_follow_the_exact_time_across_batches() {
    let Some(world) = World::new().await else {
        return;
    };
    const COUNT: i64 = 1100;
    let (mut export, root) = small();
    // The newest first, so each reply comes before the message it belongs to.
    for number in (0..COUNT).rev() {
        let channel = ["c1", "c2"][usize::from(number % 2 == 1)];
        // Four in each millisecond.
        let at = (FROZEN - 100_000) as f64 + number as f64 / 4.0;
        let extra = match number {
            0 | 1 => json!({}),
            _ if number % 10 == 0 => json!({"threadRootId": "n0000", "replyToId": "n0002"}),
            _ => json!({"replyToId": format!("n{:04}", number % 2)}),
        };
        let name = format!("n{number:04}");
        message(&mut export, &root, (&name, channel, "owner"), at, extra);
    }
    moved(&world, &export).await;
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    assert_eq!(report.of_kind("unresolved").count(), 0, "{report}");
    for expected in [
        // Two channels take turns, so a place is half of the number.
        "messages WHERE seq = substr(id, 2)::bigint / 2 + 1",
        "messages WHERE id = 'n0000' OR reply_to IS NOT NULL OR id = 'n0001'",
    ] {
        assert_eq!(world.count(expected).await, COUNT, "{expected}");
    }
    let root = "messages WHERE id = 'n0000' AND reply_count = 109 AND repliers = '{owner}'";
    assert_eq!(world.count(root).await, 1);
    assert_eq!(world.count("messages WHERE thread_id = 'n0000'").await, 109);
    let places = "chat_channels WHERE last_seq = 550";
    assert_eq!(world.count(places).await, 2);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn damage_costs_only_what_1x_couldnt_show_either() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mut export, root) = small();
    let at = |number: i64| (FROZEN - 100_000 + number) as f64;
    let mut add = |id: &str, number: i64, extra| {
        message(&mut export, &root, (id, "c1", "owner"), at(number), extra);
    };
    // From before texts were sealed. 1.x still shows it.
    add("plain", 1, json!({"ciphertext": "an old text"}));
    let moved_text = root.seal("2", "message", "c2", "of another channel");
    add("torn", 2, json!({"ciphertext": moved_text}));
    add("odd", 3, json!({"mentionUserIds": ["owner", "not an ID"]}));
    add("half", 4, json!({"ciphertext": null}));
    add("answer", 5, json!({"threadRootId": "half"}));
    add("inner", 6, json!({"threadRootId": "reply"}));
    add("reply", 7, json!({"threadRootId": "plain"}));
    for (id, emoji) in [
        ("x1", "👍".to_owned()),
        ("x2", root.seal("2", "reaction", "torn", "🎉")),
    ] {
        let row = json!({"messageId": "plain", "userId": "owner", "emojiCiphertext": emoji});
        export.row("reactions", id, row);
    }
    let report = moved(&world, &export).await;
    assert_eq!(report.rejected(), 1, "{report}");
    assert_eq!(why(&report, "rejected", "messages", "half").len(), 1);
    assert!(why(&report, "noted", "messages", "torn")[0].contains("can't be opened"));
    assert!(why(&report, "left", "reactions", "x2")[0].contains("can't be opened"));
    assert!(why(&report, "unresolved", "messages", "odd")[0].contains("valid ID"));
    for lost in ["answer", "inner"] {
        assert_eq!(why(&report, "unresolved", "messages", lost).len(), 1);
    }
    let report = world.verify(1).await.unwrap();
    assert!(report.verified, "{report}");
    assert!(!report.to_string().contains("an old text"));
    let open = "messages WHERE body NOT LIKE 'aulora-sse-v1.%'";
    assert_eq!(world.count(open).await, 0);
    let open = "reaction_emojis WHERE emoji NOT LIKE 'aulora-sse-v1.%'";
    assert_eq!(world.count(open).await, 0);

    let server = world.serve().await.unwrap();
    let list = history(&server, "owner", "c1").await;
    assert_eq!(names(&list), ["plain", "torn", "odd", "answer", "inner"]);
    assert_eq!(list[0].body.as_deref(), Some("an old text"));
    assert_eq!(list[0].reactions[0].emoji, "👍");
    assert_eq!(list[1].body, None);
    assert_eq!(list[2].mentions.users, [id("owner")]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn verification_notices_every_change_to_a_conversation() {
    let Some(world) = World::new().await else {
        return;
    };
    moved(&world, &workspace()).await;
    assert!(world.verify(0).await.unwrap().verified);
    for (change, undo) in [
        (
            "UPDATE messages m SET body = o.body FROM messages o
             WHERE m.id = 'msg1' AND o.id = 'msg3'",
            "UPDATE messages m SET body = o.body FROM kept o WHERE m.id = 'msg1' AND o.id = m.id",
        ),
        (
            "UPDATE messages SET author_id = 'sam' WHERE id = 'msg2'",
            "UPDATE messages SET author_id = 'mira' WHERE id = 'msg2'",
        ),
        (
            "UPDATE messages SET mention_everyone = false WHERE id = 'msg7'",
            "UPDATE messages SET mention_everyone = true WHERE id = 'msg7'",
        ),
        (
            "UPDATE messages SET reply_to = NULL WHERE id = 'msg3'",
            "UPDATE messages SET reply_to = 'msg1' WHERE id = 'msg3'",
        ),
        (
            "UPDATE messages SET thread_id = 'msg2' WHERE id = 'msg14'",
            "UPDATE messages SET thread_id = 'msg1' WHERE id = 'msg14'",
        ),
        (
            "UPDATE messages SET reply_count = 3 WHERE id = 'msg1'",
            "UPDATE messages SET reply_count = 2 WHERE id = 'msg1'",
        ),
        (
            "UPDATE messages SET seq = 99 WHERE id = 'msg3'",
            "UPDATE messages SET seq = 3 WHERE id = 'msg3'",
        ),
        (
            "UPDATE chat_channels SET last_seq = 5 WHERE channel_id = 'c1'",
            "UPDATE chat_channels SET last_seq = 12 WHERE channel_id = 'c1'",
        ),
        (
            "DELETE FROM message_mentions WHERE message_id = 'msg3' AND user_id = 'sam'",
            "INSERT INTO message_mentions VALUES ('msg3', 'sam', 'c1', 3, 'msg3')",
        ),
        (
            "INSERT INTO message_imports SELECT 'late', 'c1', 1, NULL, NULL, 'sam', 1, 'x',
                '{}', '{}', '{}', '{}', false, false",
            "DELETE FROM message_imports",
        ),
        (
            "UPDATE read_states SET seq = 1 WHERE user_id = 'mira'",
            "UPDATE read_states SET seq = 2 WHERE user_id = 'mira'",
        ),
        (
            "UPDATE thread_participants SET following = false WHERE user_id = 'mira'",
            "UPDATE thread_participants SET following = true WHERE user_id = 'mira'",
        ),
        (
            "UPDATE reactions SET emoji_id = 'x2' WHERE id = 'x3'",
            "UPDATE reactions SET emoji_id = 'x1' WHERE id = 'x3'",
        ),
    ] {
        world
            .sql("CREATE TABLE IF NOT EXISTS kept AS TABLE messages")
            .await;
        world.sql(change).await;
        let report = world.verify(0).await.unwrap();
        assert!(!report.verified, "{change}");
        assert!(report.of_kind("difference").count() > 0, "{change}");
        world.sql(undo).await;
    }
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}
