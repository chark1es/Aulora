//! Bots and webhooks after the move: what goes on working, and what stands still.
use crate::{
    chat::{moved, small, why},
    content::{secret, workspace},
    world::{Server, World},
};
use aulora_api::{Command, Id, Query, bots::*, chat::SendMessage, webhooks::WebhookNames};
use aulora_backend::{execute, query};
use serde_json::{Value, json};

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

async fn ask<Q: Query>(server: &Server, user: &str, question: Q) -> Q::Output {
    let caller = server.caller(user).await;
    let args = serde_json::to_value(question).unwrap();
    let output = query(&server.state, &caller, Q::NAME, args).await.unwrap();
    serde_json::from_value(output).unwrap()
}

async fn run<C: Command>(server: &Server, user: &str, command: C) -> aulora_backend::Result<Value> {
    let caller = server.caller(user).await;
    let call = aulora_api::Call::new(id("op"), server.state.now(), &command).unwrap();
    execute(&server.state, &caller, &call).await
}

async fn post(server: &Server, path: &str, authorization: &str, body: Value) -> (u16, Value) {
    let reply = reqwest::Client::new()
        .post(format!("http://{}{path}", server.address))
        .header("content-type", "application/json")
        .header("authorization", authorization)
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    let status = reply.status().as_u16();
    let text = reply.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread")]
async fn tokens_and_addresses_go_on_and_no_program_starts() {
    let Some(mut world) = World::new().await else {
        return;
    };
    world.set("AULORA_HOSTED_BOTS", "true");
    world.set("BOT_RUNNER_TOKEN", "synthetic-runner-token");
    let export = workspace();
    let report = moved(&world, &export).await;
    let named = why(&report, "noted", "bots", "b1");
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(named[0].contains("Helper") && named[0].contains("revision 7"));
    assert!(why(&report, "noted", "bots", "b2").is_empty());
    for (kind, table, id, part) in [
        ("left", "botFiles", "bf3", "gone"),
        ("left", "botMcpTokens", "mt3", "none of its bots"),
        ("left", "botMcpTokens", "mt4", "expired"),
        ("left", "botMcpTokens", "mt5", "gone"),
        ("unresolved", "botMcpTokens", "mt2", "gone"),
        ("unresolved", "webhooks", "w3", "posts nowhere"),
    ] {
        let found = why(&report, kind, table, id);
        assert!(
            found.iter().any(|why| why.contains(part)),
            "{table} {id}: {found:?}"
        );
    }
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    // Neither secrets nor their digests, and no code or value.
    let told = format!("{report} {}", serde_json::to_string(&report).unwrap());
    let mut hidden = vec!["kkkk".to_owned(), "synthetic-value".into(), "print(".into()];
    for prefix in ["abt_", "amt_", "awh_"] {
        hidden.push(crate::export::sha256(secret(prefix).as_bytes()));
    }
    for hidden in hidden {
        assert!(!told.contains(&hidden), "{hidden}");
    }

    let server = world.serve().await.unwrap();
    let bots = ask(&server, "owner", Bots {}).await;
    let helper = bots.iter().find(|bot| bot.id == id("b1")).unwrap();
    assert!(helper.enabled && helper.deployed.is_none());
    let still = |bots: &[Bot]| {
        let still = bots.iter().filter(|bot| bot.stands_still);
        still.map(|bot| bot.id.to_string()).collect::<Vec<_>>()
    };
    assert_eq!(still(&bots), ["b1"]);
    assert_eq!((helper.revision, helper.status), (7, Status::Stopped));
    assert_eq!(helper.token_hint.as_deref(), Some("kkkk"));
    let question = GetGrants { bot: id("b1") };
    let granted = ask(&server, "owner", question).await;
    assert_eq!(granted.channels, Some(vec![id("c1")]));
    let runner = "Bearer synthetic-runner-token";
    let desired = reqwest::Client::new()
        .get(format!("http://{}/bots/runner/desired", server.address))
        .header("authorization", runner)
        .send()
        .await
        .unwrap();
    let desired: Value = serde_json::from_str(&desired.text().await.unwrap()).unwrap();
    assert_eq!(desired, json!({"bots": []}));

    let question = GetSource {
        bot: id("b1"),
        revision: None,
    };
    let source = ask(&server, "owner", question).await;
    let files: Vec<(&str, &str)> = source
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.content.as_str()))
        .collect();
    assert_eq!(files, [("lib/util.py", ""), ("main.py", "print('é')\n")]);
    assert_eq!(source.env[0].name, "KEY");
    let logs = Logs {
        bot: id("b1"),
        limit: None,
    };
    let logs = ask(&server, "owner", logs).await;
    let logs: Vec<&str> = logs.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(logs, ["first", "second", "third"]);
    // Whoever deploys it gets exactly what 1.x had.
    let deploy = Deploy {
        bot: id("b1"),
        revision: 7,
    };
    run(&server, "owner", deploy).await.unwrap();
    assert!(still(&ask(&server, "owner", Bots {}).await).is_empty());

    // The old token gives a session, with the old rights.
    let bot = format!("Bot {}", secret("abt_"));
    let (status, access) = post(&server, path::TOKEN, &bot, Value::Null).await;
    assert_eq!((status, &access["name"]), (200, &json!("Helper")));
    let session = format!("Bearer {}", access["token"].as_str().unwrap());
    let send = SendMessage {
        channel: id("c1"),
        body: "still here".into(),
        thread: None,
        reply_to: None,
        attachments: vec![],
        mentions: Default::default(),
    };
    let call = aulora_api::Call::new(id("send"), server.state.now(), &send).unwrap();
    let call = serde_json::to_value(call).unwrap();
    let sent = post(&server, aulora_api::COMMAND, &session, call).await;
    assert_eq!(sent.0, 200, "{sent:?}");

    let hook = format!("/api/webhooks/w1/{}", secret("awh_"));
    let posted = post(&server, &hook, "", json!({"content": "build 5"})).await;
    assert_eq!(posted.0, 200, "{posted:?}");
    let author = "messages WHERE author_id = 'webhook_w1' AND deleted_at IS NULL";
    assert_eq!(world.count(author).await, 2);
    let names = ask(&server, "mira", WebhookNames {}).await;
    let hook = names.iter().find(|name| name.user == id("webhook_w2"));
    assert_eq!(hook.unwrap().name, "Hook w2");

    let client = format!("Bearer {}", secret("amt_"));
    let tool = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "read_file", "arguments": {"botId": "b1", "path": "main.py"}}});
    let (status, answer) = post(&server, path::MCP, &client, tool).await;
    assert_eq!(status, 200);
    let file = &answer["result"]["structuredContent"];
    assert_eq!(file["content"], "print('é')\n");

    let shown = "profiles WHERE (user_id, bot_name) IN
        (('bot_b1', 'Helper'), ('bot_b2', 'Elsewhere'))";
    assert_eq!(world.count(shown).await, 2);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_bot_can_still_be_repaired() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mut export, root) = small();
    let wrong = root.seal("2", "bot.env", "another", "{}");
    for (id, extra) in [
        ("b1", json!({"envCiphertext": wrong})),
        ("b2", json!({"tokenHash": "not a digest"})),
        // From before anything was sealed.
        ("b3", json!({"envCiphertext": r#"{"KEY":"plain-value"}"#})),
    ] {
        let mut row = json!({
            "userId": format!("bot_{id}"), "name": id, "language": "python", "enabled": false,
            "grants": 0, "createdBy": "owner", "createdAt": 7.0, "revision": 1.0,
            "restartNonce": 0.0, "status": "stopped", "statusAt": 8.0,
        });
        let fields = extra.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(fields);
        export.row("bots", id, row);
    }
    for (id, bot, path, text) in [
        ("bf1", "b1", "main.py", "print(1)".to_owned()),
        (
            "bf2",
            "b1",
            "torn.py",
            root.seal("2", "bot.file", "b9", "x"),
        ),
        ("bf3", "b1", "main.py", "print(2)".to_owned()),
    ] {
        let row = json!({"botId": bot, "path": path, "contentCiphertext": text});
        export.row("botFiles", id, row);
    }
    for (id, text) in [
        ("bl1", "an old line".to_owned()),
        ("bl2", root.seal("2", "bot.log", "b9", "x")),
    ] {
        let row = json!({"botId": "b1", "stream": "stdout", "textCiphertext": text, "at": 1.0});
        export.row("botLogs", id, row);
    }
    let report = moved(&world, &export).await;
    for (kind, table, id, part) in [
        ("unresolved", "bots", "b1", "set again"),
        ("rejected", "bots", "b2", "damaged"),
        ("rejected", "botFiles", "bf2", "can't be opened"),
        ("rejected", "botFiles", "bf3", "bot_files_newest"),
        ("left", "botLogs", "bl2", "can't be opened"),
    ] {
        let found = why(&report, kind, table, id);
        assert!(
            found.iter().any(|why| why.contains(part)),
            "{table} {id}: {found:?}"
        );
    }
    let report = world.verify(3).await.unwrap();
    assert!(report.verified, "{report}");
    for open in [
        "bot_files WHERE content NOT LIKE 'aulora-sse-v1.%'",
        "bot_logs WHERE line NOT LIKE 'aulora-sse-v1.%'",
        "bot_revisions WHERE env NOT LIKE 'aulora-sse-v1.%'",
    ] {
        assert_eq!(world.count(open).await, 0, "{open}");
    }
    let server = world.serve().await.unwrap();
    let env = SetEnv {
        bot: id("b1"),
        set: vec![Setting {
            name: "KEY".into(),
            value: "x".into(),
        }],
        remove: vec![],
    };
    assert_eq!(run(&server, "owner", env).await.unwrap(), json!(2));
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn verification_notices_every_change_to_a_bot() {
    let Some(world) = World::new().await else {
        return;
    };
    moved(&world, &workspace()).await;
    assert!(world.verify(0).await.unwrap().verified);
    for (change, undo) in [
        (
            "UPDATE bots SET deployed = 7 WHERE id = 'b1'",
            "UPDATE bots SET deployed = NULL WHERE id = 'b1'",
        ),
        (
            "UPDATE bots SET token_hash = sha256('x') WHERE id = 'b1'",
            "UPDATE bots SET token_hash = (SELECT token_hash FROM kept_bots WHERE id = 'b1')
             WHERE id = 'b1'",
        ),
        (
            "UPDATE profiles SET bot_name = 'x' WHERE user_id = 'bot_b1'",
            "UPDATE profiles SET bot_name = 'Helper' WHERE user_id = 'bot_b1'",
        ),
        (
            "UPDATE bot_files SET path = 'x.py' WHERE id = 'bf1'",
            "UPDATE bot_files SET path = 'main.py' WHERE id = 'bf1'",
        ),
        (
            "UPDATE bot_logs SET at = 11 WHERE at = 10",
            "UPDATE bot_logs SET at = 10 WHERE at = 11",
        ),
        (
            "UPDATE mcp_tokens SET bots = NULL WHERE id = 'mt2'",
            "UPDATE mcp_tokens SET bots = '{b1}' WHERE id = 'mt2'",
        ),
        (
            "UPDATE webhooks SET channel_id = 'c2' WHERE id = 'w1'",
            "UPDATE webhooks SET channel_id = 'c1' WHERE id = 'w1'",
        ),
        (
            "UPDATE webhooks SET deleted_at = NULL WHERE id = 'w2'",
            "UPDATE webhooks SET deleted_at = 7 WHERE id = 'w2'",
        ),
    ] {
        world
            .sql("CREATE TABLE IF NOT EXISTS kept_bots AS TABLE bots")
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
