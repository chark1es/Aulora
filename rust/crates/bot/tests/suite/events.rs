//! What a bot hears, and what its messages can do.
use crate::fake::{Fake, NOW, access, failure, id, message};
use aulora_bot::{
    Code, Error, Event, Events,
    api::{COMMAND, bots::path},
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

fn event(seq: i64, own: bool, what: Value) -> Value {
    json!({"seq": seq, "at": NOW, "channel": "general", "own": own, "what": what})
}

fn posted(name: &str, body: &str, thread: Option<&str>) -> Value {
    json!({"type": "posted", "message": message(name, body, thread)})
}

fn page(cursor: i64, missed: bool, events: Vec<Value>) -> Value {
    json!({"version": 1, "events": events, "cursor": cursor, "missed": missed})
}

fn listen(fake: &Fake) -> Events {
    fake.bot().listen().every(Duration::from_millis(5))
}

#[tokio::test]
async fn events_come_in_order_and_unknown_ones_are_skipped() {
    let fake = Fake::start().await;
    fake.will(path::EVENTS, 200, page(5, false, vec![]));
    let gone = json!({"type": "deleted", "message": message("m1", "", None)});
    let reacted = json!({"type": "reacted", "message": "m1", "user": "mira", "emoji": "👍",
        "added": false});
    let events = vec![
        event(6, false, posted("m1", "one", None)),
        event(7, false, json!({"type": "somethingNew", "of": 1})),
        event(8, true, posted("m2", "my own", None)),
        event(9, false, gone),
        event(10, false, reacted),
    ];
    fake.will(path::EVENTS, 200, page(12, true, events));
    let mut events = listen(&fake);
    let Event::Ready(me) = events.next().await.unwrap() else {
        panic!()
    };
    assert_eq!((me.user.as_str(), me.name.as_str()), ("bot_b1", "Helper"));
    assert_eq!(events.cursor(), Some(5));
    assert!(matches!(events.next().await.unwrap(), Event::Missed));
    let Event::Message(first) = events.next().await.unwrap() else {
        panic!()
    };
    assert_eq!(first.text(), "one");
    // Whoever starts again here hears the rest, and nothing twice.
    assert_eq!(events.cursor(), Some(6));
    let deleted = events.next().await.unwrap();
    assert!(matches!(deleted, Event::MessageDelete(_)));
    let Event::ReactionRemove(reaction) = events.next().await.unwrap() else {
        panic!()
    };
    assert_eq!(reaction.user, id("mira"));
    assert_eq!(events.cursor(), Some(12));
    let asked = fake.seen(path::EVENTS);
    assert_eq!(asked[0].body["cursor"], Value::Null);
    assert_eq!(asked[1].body["cursor"], 5);
}

#[tokio::test]
async fn nothing_is_lost_while_the_server_is_away() {
    let fake = Fake::start().await;
    for _ in 0..4 {
        fake.will(path::EVENTS, 503, failure("unavailable"));
    }
    let own = event(43, true, posted("m1", "back", None));
    fake.will(path::EVENTS, 200, page(43, false, vec![own]));
    let bot = fake.bot();
    let mut events = bot.listen_from(Some(42)).every(Duration::from_millis(5));
    events = events.with_own();
    let error = events.next().await.unwrap_err();
    assert_eq!(error.code(), Some(Code::Unavailable));
    assert_eq!(events.cursor(), Some(42));
    assert!(matches!(events.next().await.unwrap(), Event::Ready(_)));
    assert!(matches!(events.next().await.unwrap(), Event::Message(_)));
    for asked in fake.seen(path::EVENTS) {
        assert_eq!(asked.body["cursor"], 42);
    }
}

#[tokio::test]
async fn a_newer_contract_is_refused() {
    let fake = Fake::start().await;
    let newer = json!({"version": 2, "events": [], "cursor": 1, "missed": false});
    fake.will(path::EVENTS, 200, newer);
    let error = listen(&fake).next().await.unwrap_err();
    assert!(error.to_string().contains("newer version"), "{error}");
}

#[tokio::test]
async fn a_message_can_be_answered_where_it_was_written() {
    let fake = Fake::start().await;
    let events = vec![event(1, false, posted("m1", "!ping", Some("root")))];
    fake.will(path::EVENTS, 200, page(1, false, events));
    let mut events = listen(&fake);
    events.next().await.unwrap();
    let Event::Message(message) = events.next().await.unwrap() else {
        panic!()
    };
    fake.will(COMMAND, 200, json!({"id": "m2", "seq": 2, "at": NOW}));
    for _ in 0..3 {
        fake.will(COMMAND, 200, Value::Null);
    }
    let mut pong = message.reply("pong").await.unwrap();
    let quote = pong.reply_to.as_ref().unwrap();
    assert_eq!((&quote.id, &quote.author), (&message.id, &message.author));
    assert_eq!(quote.excerpt.as_deref(), Some("!ping"));
    message.react("👍").await.unwrap();
    pong.edit("pong!").await.unwrap();
    assert_eq!(pong.text(), "pong!");
    pong.delete().await.unwrap();
    let sent = fake.seen(COMMAND);
    let args = &sent[0].body["args"];
    assert_eq!(
        (&args["thread"], &args["replyTo"]),
        (&json!("root"), &json!("m1"))
    );
    let names: Vec<&str> = sent
        .iter()
        .map(|s| s.body["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["chat.send", "chat.react", "chat.edit", "chat.delete"]
    );
    assert_eq!(sent[2].body["args"]["message"], "m2");
}

/// One handler that fails doesn't cost the others anything. Only a token that was
/// replaced ends the program.
#[tokio::test]
async fn a_bot_runs_until_its_token_is_replaced() {
    let fake = Fake::start().await;
    fake.will(path::TOKEN, 200, access(1));
    fake.will(path::TOKEN, 401, json!({"error": "invalid_token"}));
    let events = vec![
        event(1, false, posted("m1", "fail", None)),
        event(2, false, posted("m2", "work", None)),
    ];
    fake.will(path::EVENTS, 200, page(2, false, events));
    fake.will(path::EVENTS, 401, failure("sign_in_required"));
    let heard = Arc::new(Mutex::new(Vec::new()));
    let bot = fake.bot();
    let ended = bot.run(|event| {
        let heard = heard.clone();
        async move {
            if let Event::Message(message) = event {
                if message.text() == "fail" {
                    return Err(Error::other("a reason of its own"));
                }
                heard.lock().unwrap().push(message.text().to_owned());
            }
            Ok(())
        }
    });
    let error = ended.await.unwrap_err();
    assert_eq!(error, Error::Token("invalid_token".into()));
    assert_eq!(*heard.lock().unwrap(), ["work"]);
}
