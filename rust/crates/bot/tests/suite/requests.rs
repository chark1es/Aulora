//! Sessions, refusals and what happens when an answer gets lost.
use crate::fake::{Fake, NOW, failure, id, message};
use aulora_bot::{
    Bot, Code, Error,
    api::{COMMAND, QUERY, bots::path},
};
use serde_json::{Value, json};

fn sent() -> Value {
    json!({"id": "m1", "seq": 7, "at": NOW})
}

#[tokio::test]
async fn a_message_is_sent_once_however_often_it_takes() {
    let fake = Fake::start().await;
    fake.will_say(COMMAND, 502, "<html>a proxy</html>");
    fake.will(COMMAND, 503, failure("unavailable"));
    fake.will(COMMAND, 200, sent());
    let bot = fake.bot();
    let message = bot.send(&id("general"), "hi").await.unwrap();
    assert_eq!((message.id.as_str(), message.text()), ("m1", "hi"));
    assert_eq!((message.author.as_str(), message.seq), ("bot_b1", 7));
    let seen = fake.seen(COMMAND);
    assert_eq!(seen.len(), 3);
    for copy in &seen {
        // The server recognizes a repeat by these.
        for field in ["op", "name", "args"] {
            assert_eq!(copy.body[field], seen[0].body[field]);
        }
        // By the server's clock, which this machine doesn't share.
        let epoch = copy.body["epoch"].as_i64().unwrap();
        assert!((epoch - NOW).abs() < 60_000, "{epoch}");
        assert_eq!(copy.authorization, "Bearer session-1");
    }
    assert_eq!(seen[0].body["name"], "chat.send");
    assert_eq!(seen[0].body["args"]["body"], "hi");
    assert_eq!(fake.seen(path::TOKEN)[0].authorization, "Bot abt_synthetic");

    // Another message is another operation.
    fake.will(COMMAND, 200, sent());
    bot.send(&id("general"), "hi").await.unwrap();
    assert_ne!(fake.seen(COMMAND)[3].body["op"], seen[0].body["op"]);
}

#[tokio::test]
async fn it_gives_up_after_a_while() {
    let fake = Fake::start().await;
    for _ in 0..4 {
        fake.will(COMMAND, 503, failure("unavailable"));
    }
    let error = fake.bot().delete(&id("m1")).await.unwrap_err();
    assert_eq!(error.code(), Some(Code::Unavailable));
    assert_eq!(fake.seen(COMMAND).len(), 4);

    let nobody = Bot::new("http://127.0.0.1:1", "abt_synthetic").unwrap();
    let error = nobody.me().await.unwrap_err();
    assert!(matches!(error, Error::Unreachable(_)), "{error:?}");
    // The reason is among the causes.
    assert!(error.to_string().contains("refused"), "{error}");
}

#[tokio::test]
async fn a_no_is_a_no() {
    let fake = Fake::start().await;
    fake.will(COMMAND, 403, failure("denied"));
    let bot = fake.bot();
    let error = bot.react(&id("m1"), "👍").await.unwrap_err();
    assert_eq!(error.code(), Some(Code::Denied));
    assert_eq!(error.to_string(), "because of denied");
    assert!(!error.is_final());
    assert_eq!(fake.seen(COMMAND).len(), 1);
}

#[tokio::test]
async fn it_waits_when_it_was_too_fast() {
    let fake = Fake::start().await;
    let mut slow = failure("rate_limited");
    slow["retryAfterMs"] = 400.into();
    fake.will(COMMAND, 429, slow);
    fake.will(COMMAND, 200, Value::Null);
    let start = std::time::Instant::now();
    fake.bot().unreact(&id("m1"), "👍").await.unwrap();
    assert!(start.elapsed().as_millis() >= 400);
    assert_eq!(fake.seen(COMMAND)[1].body["args"]["on"], false);
}

#[tokio::test]
async fn many_requests_share_one_session_and_renew_it_once() {
    let fake = Fake::start().await;
    let page = json!({"me": null, "channels": [], "more": false});
    let channels = format!("{QUERY}/access.channels");
    for _ in 0..10 {
        fake.will(&channels, 200, page.clone());
    }
    let bot = fake.bot();
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..10 {
        let bot = bot.clone();
        tasks.spawn(async move { bot.channels().await });
    }
    while let Some(done) = tasks.join_next().await {
        done.unwrap().unwrap();
    }
    assert_eq!(fake.seen(path::TOKEN).len(), 1);

    fake.will(&channels, 401, failure("sign_in_required"));
    fake.will(&channels, 200, page);
    bot.channels().await.unwrap();
    let seen = fake.seen(&channels);
    assert_eq!(seen.last().unwrap().authorization, "Bearer session-2");
    // A new session that isn't taken either is no reason to go on forever.
    for _ in 0..2 {
        fake.will(&channels, 401, failure("sign_in_required"));
    }
    let error = bot.channels().await.unwrap_err();
    assert_eq!(error.code(), Some(Code::SignInRequired));
}

#[tokio::test]
async fn a_refused_token_says_why() {
    let fake = Fake::start().await;
    fake.will(path::TOKEN, 403, json!({"error": "bot_disabled"}));
    fake.will(path::TOKEN, 401, json!({"error": "invalid_token"}));
    let bot = fake.bot();
    let error = bot.me().await.unwrap_err();
    assert_eq!(error, Error::Token("bot_disabled".into()));
    assert!(!error.is_final());
    let error = bot.run(|_| async { Ok(()) }).await.unwrap_err();
    assert_eq!(error, Error::Token("invalid_token".into()));
    // Someone switched it on again.
    assert_eq!(bot.me().await.unwrap().name, "Helper");
}

#[test]
fn settings_are_checked_and_the_token_stays_hidden() {
    for (url, token) in [
        ("team.example", "abt_x"),
        ("ftp://team.example", "abt_x"),
        ("https://team.example", " "),
        ("https://team.example", "abt x"),
    ] {
        let error = Bot::new(url, token).unwrap_err();
        assert!(error.is_final(), "{url} {token}");
    }
    let bot = Bot::new("https://team.example/", "abt_hidden").unwrap();
    assert_eq!(format!("{bot:?}"), "Bot(https://team.example)");
}

#[tokio::test]
async fn lists_go_on_to_their_last_page() {
    let fake = Fake::start().await;
    let channel = |name: &str| {
        json!({"id": name, "kind": "text", "category": null, "name": name, "topic": null,
            "position": 0, "private": false, "archived": false, "joined": false,
            "permissions": "0", "people": []})
    };
    let channels = format!("{QUERY}/access.channels");
    let first = json!({"me": null, "channels": [channel("a"), channel("b")], "more": true});
    fake.will(&channels, 200, first);
    let second = json!({"me": null, "channels": [channel("c")], "more": false});
    fake.will(&channels, 200, second);
    assert_eq!(fake.bot().channels().await.unwrap().len(), 3);
    assert_eq!(fake.seen(&channels)[1].body, json!({"after": "b"}));

    let history = format!("{QUERY}/chat.history");
    let window = json!({"messages": [message("m1", "one", None)], "older": true, "newer": false});
    fake.will(&history, 200, window);
    let list = fake.bot().messages(&id("general"), 5).await.unwrap();
    assert_eq!(list[0].text(), "one");
    assert_eq!(fake.seen(&history)[0].body["limit"], 5);
}
