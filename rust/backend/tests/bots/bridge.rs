//! What the published 1.x SDKs send, and what they read from the answers.
use crate::{support::Fixture, world::*};
use aulora_api::{access::*, bots::*, chat::*};
use serde_json::{Value, json};

struct Sdk<'a> {
    server: &'a Fixture,
    session: String,
}

impl Sdk<'_> {
    async fn raw(&self, kind: &str, function: &str, args: Value) -> Reply {
        // Exactly the address that both SDKs build, and the body of both.
        let path = format!("{}/api/{kind}", path::BRIDGE);
        let body = json!({"path": function, "args": args, "format": "json"});
        let bearer = format!("Bearer {}", self.session);
        http(self.server, "POST", &path, &bearer, Some(body)).await
    }
    async fn call(&self, kind: &str, function: &str, args: Value) -> Value {
        let (status, body) = self.raw(kind, function, args).await;
        assert_eq!(
            (status, &body["status"]),
            (200, &json!("success")),
            "{body}"
        );
        body["value"].clone()
    }
    async fn fail(&self, kind: &str, function: &str, args: Value) -> String {
        let (status, body) = self.raw(kind, function, args).await;
        assert_eq!((status, &body["status"]), (200, &json!("error")), "{body}");
        body["errorMessage"].as_str().unwrap().to_owned()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_1x_program_goes_on_as_before() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let sdk = Sdk {
        server: &server,
        session: sign_in(&server, &bot.id).await,
    };
    let poll = async |cursor: Value| {
        let args = json!({"cursor": cursor, "limit": 100});
        sdk.call("query", "botEvents:poll", args).await
    };
    let first = poll(Value::Null).await;
    assert_eq!(first["events"], json!([]));
    assert_eq!(first["me"], json!({"userId": bot.user, "name": "Helper"}));

    let named = SendMessage {
        mentions: Mentions {
            users: vec![bot.user.clone()],
            ..Mentions::default()
        },
        ..text("general", "@Helper !ping")
    };
    let sent = run(&server, "mira", named).await.unwrap();
    let next = poll(first["cursor"].clone()).await;
    let event = &next["events"][0];
    assert_eq!(event["type"], "message.created");
    assert_eq!(
        (&event["self"], &event["reaction"]),
        (&json!(false), &Value::Null)
    );
    let message = &event["message"];
    assert_eq!(message["id"], json!(sent.id));
    assert_eq!(message["body"], "@Helper !ping");
    assert_eq!(message["authorId"], "mira");
    assert_eq!(message["channelId"], "general");
    assert_eq!(message["threadRootId"], Value::Null);
    assert_eq!(message["createdAt"], server.now());
    // This is how the SDKs decide whether the bot is meant.
    assert_eq!(message["mentionUserIds"], json!([bot.user]));

    let reply = json!({"channelId": "general", "body": "pong", "replyToId": sent.id});
    let pong = sdk.call("mutation", "messages:send", reply).await;
    let mark = json!({"messageId": sent.id, "emoji": "👋"});
    for added in [true, false, true] {
        let toggled = sdk.call("mutation", "reactions:toggle", mark.clone()).await;
        assert_eq!(toggled, json!({"added": added}));
    }
    let edit = json!({"messageId": pong, "body": "pong!"});
    assert_eq!(
        sdk.call("mutation", "messages:edit", edit).await,
        Value::Null
    );
    let heard = poll(next["cursor"].clone()).await;
    let types: Vec<&str> = heard["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "message.created",
            "reaction.added",
            "reaction.removed",
            "reaction.added",
            "message.updated"
        ]
    );
    assert_eq!(heard["events"][1]["reaction"]["emoji"], "👋");
    assert_eq!(heard["events"][1]["self"], true);

    let first = json!({"numItems": 1, "cursor": null});
    let args = json!({"channelId": "general", "paginationOpts": first});
    let list = sdk.call("query", "messages:list", args).await;
    assert_eq!(list["page"][0]["body"], "pong!");
    assert_eq!(list["page"][0]["replyToId"], json!(sent.id));
    assert_eq!(list["isDone"], false);
    let more = json!({"numItems": 1, "cursor": list["continueCursor"]});
    let args = json!({"channelId": "general", "paginationOpts": more});
    let list = sdk.call("query", "messages:list", args).await;
    assert_eq!(list["page"][0]["id"], json!(sent.id));
    assert_eq!(list["isDone"], true);
    let remove = json!({"messageId": pong});
    assert_eq!(
        sdk.call("mutation", "messages:remove", remove).await,
        Value::Null
    );

    let page = json!({"paginationOpts": {"numItems": 100, "cursor": null}});
    let channels = sdk.call("query", "channels:list", page).await;
    let ids: Vec<&str> = channels["page"]
        .as_array()
        .unwrap()
        .iter()
        .map(|channel| channel["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        (ids, &channels["isDone"]),
        (vec!["general", "random"], &json!(true))
    );
    let members = sdk.call("query", "members:list", json!({})).await;
    let members = members.as_array().unwrap();
    assert_eq!(members.len(), 4);
    let me = members.iter().find(|m| m["userId"] == json!(bot.user));
    assert_eq!(me.unwrap()["isBot"], true);
    assert_eq!(me.unwrap()["accountName"], "Helper");
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_bridge_gives_no_more_than_the_bot_has() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let sdk = Sdk {
        server: &server,
        session: sign_in(&server, &bot.id).await,
    };
    let secret = json!({"channelId": "secret", "body": "x"});
    sdk.fail("mutation", "messages:send", secret).await;
    let sent = run(&server, "mira", text("general", "mine")).await.unwrap();
    let remove = json!({"messageId": sent.id});
    let refused = sdk.fail("mutation", "messages:remove", remove).await;
    assert!(refused.contains("permission"), "{refused}");
    // The escape hatch ends here, with a message that says so.
    for (kind, function) in [
        ("query", "server:publicConfig"),
        ("query", "messages:context"),
        ("mutation", "messages:pin"),
        ("mutation", "bots:create"),
        ("action", "files:download"),
        // A function of another kind.
        ("query", "messages:send"),
    ] {
        let refused = sdk.fail(kind, function, json!({})).await;
        assert!(refused.contains(function), "{refused}");
    }
    let odd = json!({"channelId": "general", "body": "x", "urgent": true});
    sdk.fail("mutation", "messages:send", odd).await;

    // Without a single right the lists are empty or closed, as before.
    grant(&server, "admin", &bot.id, Permissions::NONE, None)
        .await
        .unwrap();
    let channels = sdk.call("query", "channels:list", json!({})).await;
    assert_eq!(channels["page"], json!([]));
    sdk.fail("query", "members:list", json!({})).await;

    // The SDKs get a new session after this one status.
    switch(&server, &bot.id, false).await;
    let (status, body) = sdk.raw("query", "channels:list", json!({})).await;
    assert_eq!((status, &body["code"]), (401, &json!("unauthenticated")));
    // Not for people.
    let (_, session) = server.sign_in("mira").await;
    let person = Sdk {
        server: &server,
        session,
    };
    person.fail("query", "channels:list", json!({})).await;
    server.close().await;
}
