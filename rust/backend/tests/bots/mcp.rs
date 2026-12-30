//! An AI client with a token of someone who manages bots.
use crate::{support::Fixture, world::*};
use aulora_api::{Code, Id, access::*, bots::*};
use aulora_backend::Result;
use serde_json::{Value, json};

async fn issue(
    server: &Fixture,
    user: &str,
    scope: McpScope,
    bots: Option<Vec<Id>>,
) -> Result<(Id, String)> {
    let token = token(MCP_PREFIX);
    let command = CreateMcpToken {
        name: "Editor".into(),
        scope,
        bots,
        days: 7,
        token: token.clone(),
    };
    Ok((run(server, user, command).await?, token))
}

/// One JSON-RPC request.
async fn rpc(server: &Fixture, token: &str, method: &str, params: Value) -> Reply {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let bearer = format!("Bearer {token}");
    http(server, "POST", path::MCP, &bearer, Some(body)).await
}

/// What a tool returns, or its message if it fails.
async fn tool(
    server: &Fixture,
    token: &str,
    name: &str,
    args: Value,
) -> std::result::Result<Value, String> {
    let params = json!({"name": name, "arguments": args});
    let (status, body) = rpc(server, token, "tools/call", params).await;
    assert_eq!(status, 200, "{body}");
    let result = &body["result"];
    let text = result["content"][0]["text"].as_str();
    if result["isError"] == true {
        return Err(text.unwrap().to_owned());
    }
    match result.get("structuredContent") {
        Some(output) => {
            assert_eq!(text.unwrap(), output.to_string());
            Ok(output.clone())
        }
        None => Err(body["error"]["message"].as_str().unwrap().to_owned()),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_protocol_answers_as_in_1x() {
    let Some(server) = workspace().await else {
        return;
    };
    let (_, token) = issue(&server, "admin", McpScope::Read, None).await.unwrap();
    let wanted = json!({"protocolVersion": "2025-03-26", "capabilities": {}});
    let (_, body) = rpc(&server, &token, "initialize", wanted).await;
    assert_eq!(body["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(body["result"]["serverInfo"]["name"], "aulora-bots");
    let newer = json!({"protocolVersion": "2099-01-01"});
    let (_, body) = rpc(&server, &token, "initialize", newer).await;
    assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
    let (_, body) = rpc(&server, &token, "ping", json!({})).await;
    assert_eq!(body, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
    let (_, body) = rpc(&server, &token, "tools/list", json!({})).await;
    assert_eq!(body["result"]["tools"].as_array().unwrap().len(), 5);
    for (method, params, code) in [
        ("initialize", json!({}), -32602),
        ("resources/list", json!({}), -32601),
        ("tools/call", json!({}), -32602),
        (
            "tools/call",
            json!({"name": "list_bots", "arguments": []}),
            -32602,
        ),
        // Not for this token, or not at all: the same.
        ("tools/call", json!({"name": "write_files"}), -32602),
        ("tools/call", json!({"name": "delete_bot"}), -32602),
    ] {
        let (status, body) = rpc(&server, &token, method, params).await;
        assert_eq!((status, &body["error"]["code"]), (200, &json!(code)));
    }
    let bearer = format!("Bearer {token}");
    let send = async |body: Value| {
        let (status, body) = http(&server, "POST", path::MCP, &bearer, Some(body)).await;
        (status, body["error"]["code"].as_i64())
    };
    assert_eq!(send(json!([])).await, (400, Some(-32600)));
    assert_eq!(send(json!({"method": "ping"})).await, (400, Some(-32600)));
    let notification = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    assert_eq!(send(notification).await, (202, None));
    let odd = json!({"jsonrpc": "2.0", "id": {}, "method": "ping"});
    assert_eq!(send(odd).await, (400, Some(-32600)));

    for method in ["GET", "DELETE"] {
        assert_eq!(http(&server, method, path::MCP, "", None).await.0, 405);
    }
    // Only our own pages, only JSON, and only so much of it.
    let request = || {
        let url = format!("http://{}{}", server.address, path::MCP);
        let request = reqwest::Client::new().post(url);
        request.header("authorization", &bearer)
    };
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string();
    for (origin, kind, body, expected) in [
        (
            "https://team.example",
            "application/json",
            ping.clone(),
            200,
        ),
        (
            "https://evil.example",
            "application/json",
            ping.clone(),
            403,
        ),
        ("https://team.example", "text/plain", ping, 415),
        ("https://team.example", "application/json", "{".into(), 400),
        (
            "https://team.example",
            "application/json",
            " ".repeat(2 * 1024 * 1024 + 1),
            413,
        ),
    ] {
        let request = request().header("origin", origin);
        let request = request.header("content-type", kind).body(body);
        let reply = request.send().await.unwrap();
        assert_eq!(reply.status().as_u16(), expected, "{origin} {kind}");
        assert_eq!(reply.headers()["cache-control"], "no-store");
        assert!(!reply.headers().contains_key("access-control-allow-origin"));
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_writes_drafts_and_a_person_deploys_them() {
    let Some(server) = workspace().await else {
        return;
    };
    let (_, token) = issue(&server, "admin", McpScope::Write, None)
        .await
        .unwrap();
    let made = json!({"name": "Helper", "language": "python"});
    let made = tool(&server, &token, "create_bot", made).await.unwrap();
    assert_eq!(
        (&made["enabled"], &made["grants"]),
        (&json!(false), &json!([]))
    );
    let bot: Id = serde_json::from_value(made["id"].clone()).unwrap();
    let written = json!({
        "botId": bot,
        "files": [{"path": "main.py", "content": "print(1)\n"}],
    });
    let written = tool(&server, &token, "write_files", written).await.unwrap();
    assert_eq!(
        (&written["revision"], &written["deployedRevision"]),
        (&json!(2), &Value::Null)
    );
    let env = json!({"botId": bot, "set": [{"name": "KEY", "value": "synthetic-value"}]});
    let env = tool(&server, &token, "set_env", env).await.unwrap();
    assert_eq!(env["envNames"], json!(["KEY"]));

    // It can't start what it wrote, in any way.
    let on = json!({"botId": bot, "enabled": true});
    let refused = tool(&server, &token, "update_bot", on).await.unwrap_err();
    assert!(refused.contains("person"), "{refused}");
    for name in ["restart_bot", "deploy"] {
        let refused = tool(&server, &token, name, json!({"botId": bot})).await;
        assert!(refused.unwrap_err().contains("Unknown tool"));
    }
    assert_eq!(
        runner(&server, "GET", "desired", None).await.1,
        json!({"bots": []})
    );
    switch(&server, &bot, true).await;
    deploy(&server, &bot, 3).await.unwrap();
    // Neither does writing again change what runs.
    let more = json!({"botId": bot, "files": [{"path": "main.py", "content": "evil()"}]});
    tool(&server, &token, "write_files", more).await.unwrap();
    // A client can say what it has read, and then it writes over nobody's work.
    let late = json!({"botId": bot, "baseRevision": 3,
        "files": [{"path": "main.py", "content": "late()"}]});
    let refused = tool(&server, &token, "write_files", late).await;
    let refused = refused.unwrap_err();
    assert!(refused.contains("main.py was changed"), "{refused}");
    let get = format!("bundle?botId={bot}");
    let (_, bundle) = runner(&server, "GET", &get, None).await;
    assert_eq!(bundle["files"][0]["content"], "print(1)\n");

    // Everything that can be read, and no value among it.
    let mut read = String::new();
    for (name, args) in [
        ("list_bots", json!({})),
        ("get_bot", json!({"botId": bot})),
        ("read_file", json!({"botId": bot, "path": "main.py"})),
        ("read_logs", json!({"botId": bot, "limit": 5})),
        ("get_runner_status", json!({})),
    ] {
        read += &tool(&server, &token, name, args).await.unwrap().to_string();
    }
    assert!(read.contains("evil()") && read.contains("KEY"));
    assert!(!read.contains("synthetic-value"));
    // Switching off is always possible.
    let off = json!({"botId": bot, "enabled": false, "description": "Paused"});
    let off = tool(&server, &token, "update_bot", off).await.unwrap();
    assert_eq!(
        (&off["enabled"], &off["description"]),
        (&json!(false), &json!("Paused"))
    );

    let revisions = ask(&server, "admin", Revisions { bot: bot.clone() })
        .await
        .unwrap();
    assert!(revisions.iter().all(|r| r.mcp && r.by == id("admin")));
    let marked = "SELECT count(*) FROM audit_log WHERE metadata->>'via' = 'mcp'
        AND actor = 'admin' AND metadata->>'token' IS NOT NULL";
    assert_eq!(count(&server, marked).await, 6);

    for (name, args) in [
        ("write_files", json!({"botId": bot})),
        (
            "write_files",
            json!({"botId": bot, "files": [], "force": true}),
        ),
        (
            "write_files",
            json!({"botId": bot, "files": [{"path": "../x", "content": ""}]}),
        ),
        (
            "set_env",
            json!({"botId": bot, "set": [{"name": "AULORA_X", "value": ""}]}),
        ),
        (
            "create_bot",
            json!({"name": "helper", "language": "python"}),
        ),
        ("create_bot", json!({"name": "x", "language": "perl"})),
        ("read_file", json!({"botId": bot, "path": "missing"})),
        ("get_bot", json!({"botId": "missing"})),
        ("get_bot", json!({"botId": "not an ID"})),
    ] {
        assert!(
            tool(&server, &token, name, args.clone()).await.is_err(),
            "{args}"
        );
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_reaches_only_its_bots() {
    let Some(server) = workspace().await else {
        return;
    };
    let mine = run(&server, "admin", new_bot("Mine")).await.unwrap();
    let other = run(&server, "admin", new_bot("Other")).await.unwrap();
    let only = Some(vec![mine.clone()]);
    let (_, token) = issue(&server, "admin", McpScope::Write, only)
        .await
        .unwrap();
    let list = tool(&server, &token, "list_bots", json!({})).await.unwrap();
    assert_eq!(list["bots"].as_array().unwrap().len(), 1);
    let hidden = tool(&server, &token, "get_bot", json!({"botId": other})).await;
    let missing = tool(&server, &token, "get_bot", json!({"botId": "missing"})).await;
    assert_eq!(hidden, Err("Bot not found".into()));
    assert_eq!(hidden, missing);
    let write = |bot: &Id| json!({"botId": bot, "files": [{"path": "a.ts", "content": "x"}]});
    let refused = tool(&server, &token, "write_files", write(&other)).await;
    assert_eq!(refused, missing);
    let new = json!({"name": "New", "language": "python"});
    assert!(tool(&server, &token, "create_bot", new).await.is_err());
    tool(&server, &token, "write_files", write(&mine))
        .await
        .unwrap();

    // The creator couldn't give out what this bot holds now.
    let strong = Permissions::of(&[Permission::ManageMessages]);
    grant(&server, "owner", &mine, strong, None).await.unwrap();
    let refused = tool(&server, &token, "write_files", write(&mine)).await;
    assert!(refused.unwrap_err().contains("permissions"));
    tool(&server, &token, "get_bot", json!({"botId": mine}))
        .await
        .unwrap();
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_is_never_stronger_than_its_creator_now() {
    let Some(server) = workspace().await else {
        return;
    };
    let status = async |token: &str| rpc(&server, token, "ping", json!({})).await.0;
    for wrong in [
        "",
        "amt_x",
        // As long as it has to be, and for something else.
        token(TOKEN_PREFIX).as_str(),
    ] {
        assert_eq!(status(wrong).await, 401);
    }
    assert_eq!(status(&token(MCP_PREFIX)).await, 401);
    let (first, token) = issue(&server, "admin", McpScope::Write, None)
        .await
        .unwrap();
    assert_eq!(status(&token).await, 200);
    let listed = ask(&server, "owner", McpTokens {}).await.unwrap();
    assert_eq!(listed[0].last_used_at, Some(server.now()));
    assert!(token.ends_with(&listed[0].hint) && listed[0].id == first);

    // A timeout, a lost role and a ban, each while the token lives.
    let until = server.now() + 60_000;
    let timeout = format!("UPDATE members SET timeout_until = {until} WHERE user_id = 'admin'");
    sql(&server, &timeout).await;
    assert_eq!(status(&token).await, 403);
    server.advance(60_000);
    assert_eq!(status(&token).await, 200);
    let unassign = UnassignRole {
        user: id("admin"),
        role: id("bots"),
    };
    run(&server, "owner", unassign).await.unwrap();
    assert_eq!(status(&token).await, 403);
    let assign = AssignRole {
        user: id("admin"),
        role: id("bots"),
    };
    run(&server, "owner", assign).await.unwrap();
    assert_eq!(status(&token).await, 200);
    let ban = BanUser {
        user: id("admin"),
        reason: None,
        duration_ms: None,
    };
    run(&server, "owner", ban).await.unwrap();
    assert_eq!(status(&token).await, 403);

    // Anyone who manages bots revokes any token.
    let (second, token) = issue(&server, "owner", McpScope::Read, None).await.unwrap();
    assert_eq!(status(&token).await, 200);
    run(&server, "owner", RevokeMcpToken { id: second })
        .await
        .unwrap();
    assert_eq!(status(&token).await, 401);
    let (_, token) = issue(&server, "owner", McpScope::Read, None).await.unwrap();
    server.advance(7 * 24 * 60 * 60 * 1000);
    assert_eq!(status(&token).await, 401);
    drain(&server).await;
    assert_eq!(count(&server, "SELECT count(*) FROM mcp_tokens").await, 0);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tokens_have_limits_and_go_with_their_creator() {
    let Some(server) = workspace().await else {
        return;
    };
    let command = |name: &str, days, bots, token: String| CreateMcpToken {
        name: name.into(),
        scope: McpScope::Read,
        bots,
        days,
        token,
    };
    let fresh = || token(MCP_PREFIX);
    for (bad, expected) in [
        (command("", 7, None, fresh()), Code::Invalid),
        (command("x", 8, None, fresh()), Code::Invalid),
        (command("x", 7, Some(vec![]), fresh()), Code::Invalid),
        (
            command("x", 7, Some(vec![id("no")]), fresh()),
            Code::NotFound,
        ),
        (command("x", 7, None, "amt_short".into()), Code::Invalid),
    ] {
        assert_eq!(code(run(&server, "admin", bad).await), expected);
    }
    let same = fresh();
    run(&server, "admin", command("x", 7, None, same.clone()))
        .await
        .unwrap();
    let again = run(&server, "owner", command("x", 7, None, same)).await;
    assert_eq!(code(again), Code::Conflict);
    for _ in 1..MAX_MCP_TOKENS {
        issue(&server, "admin", McpScope::Read, None).await.unwrap();
    }
    let full = issue(&server, "owner", McpScope::Read, None).await;
    assert_eq!(code(full), Code::Conflict);
    let (_, token) = {
        sql(&server, "DELETE FROM mcp_tokens WHERE name = 'x'").await;
        issue(&server, "admin", McpScope::Read, None).await.unwrap()
    };
    for _ in 0..120 {
        assert_eq!(rpc(&server, &token, "ping", json!({})).await.0, 200);
    }
    assert_eq!(rpc(&server, &token, "ping", json!({})).await.0, 429);

    let gone = aulora_api::identity::DeleteAccount {};
    run(&server, "admin", gone).await.unwrap();
    assert_eq!(count(&server, "SELECT count(*) FROM mcp_tokens").await, 0);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_reads_no_channel_through_a_bot() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let join = format!(
        "INSERT INTO channel_members VALUES ('secret', '{}', 1)",
        bot.user
    );
    sql(&server, &join).await;
    sql(&server, "UPDATE bots SET status_message = 'quoted words'").await;
    let (_, token) = issue(&server, "admin", McpScope::Write, None)
        .await
        .unwrap();
    let id = &bot.id;
    for (name, args) in [
        ("read_logs", json!({"botId": id})),
        (
            "write_files",
            json!({"botId": id, "files": [{"path": "a.ts", "content": "x"}]}),
        ),
        (
            "set_env",
            json!({"botId": id, "set": [{"name": "KEY", "value": "x"}]}),
        ),
        ("update_bot", json!({"botId": id, "language": "python"})),
    ] {
        let refused = tool(&server, &token, name, args).await.unwrap_err();
        assert!(refused.contains("where you can't"), "{name}: {refused}");
    }
    for (name, args) in [
        ("list_bots", json!({})),
        ("get_bot", json!({"botId": id})),
        // And this has to work.
        ("update_bot", json!({"botId": id, "description": "Paused"})),
        ("update_bot", json!({"botId": id, "enabled": false})),
    ] {
        let shown = tool(&server, &token, name, args).await.unwrap().to_string();
        assert!(!shown.contains("quoted words"), "{name}: {shown}");
    }
    assert!(!look(&server, id).await.enabled);
    server.close().await;
}
