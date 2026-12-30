//! Incoming webhooks through their commands and their public address.
mod support;

use aulora_api::{Code, Command, Id, Query, access::*, chat::*, people::MAX_LOOKUP, webhooks::*};
use aulora_backend::{Result, execute, modules, query};
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use support::{Fixture, ORIGIN, call, server_with};

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

fn secret() -> String {
    let random: String = (0..43)
        .map(|_| char::from(b'a' + rand::random_range(0..26u8)))
        .collect();
    format!("{TOKEN_PREFIX}{random}")
}

async fn sql(server: &Fixture, text: &str) {
    sqlx::raw_sql(AssertSqlSafe(text))
        .execute(server.state.pool())
        .await
        .unwrap();
}

async fn count(server: &Fixture, text: &str) -> i64 {
    sqlx::query_scalar(AssertSqlSafe(text))
        .fetch_one(server.state.pool())
        .await
        .unwrap()
}

/// `admin` manages webhooks, `mira` doesn't. `secret` belongs to `owner`.
async fn workspace() -> Option<Fixture> {
    let server = server_with(modules(), |_| {}).await?;
    for name in ["owner", "admin", "mira", "stranger"] {
        server.sign_in(name).await;
    }
    let everyone = Permissions::of(&[Permission::ViewChannel, Permission::ReadHistory]).bits();
    let hooks = Permissions::of(&[Permission::ManageWebhooks]).bits();
    sql(
        &server,
        &format!(
            "UPDATE workspace SET id = 'w', claimed_at = 1;
             INSERT INTO roles (id, name, position, permissions) VALUES
                ('everyone', 'everyone', 0, {everyone}), ('hooks', 'hooks', 1, {hooks});
             INSERT INTO members (user_id, owner, joined_at) VALUES
                ('owner', true, 1), ('admin', false, 2), ('mira', false, 3);
             INSERT INTO member_roles VALUES ('admin', 'hooks');
             INSERT INTO channels (id, kind, private, archived, dm_key, created_at) VALUES
                ('general', 'text', false, false, NULL, 1),
                ('news', 'announcement', false, false, NULL, 1),
                ('voice', 'voice', false, false, NULL, 1),
                ('old', 'text', false, true, NULL, 1),
                ('secret', 'text', true, false, NULL, 1),
                ('direct', 'dm', false, false, 'dm:admin:mira', 1);
             INSERT INTO channel_members VALUES ('secret', 'owner', 1),
                ('direct', 'admin', 1), ('direct', 'mira', 1);"
        ),
    )
    .await;
    Some(server)
}

async fn run<C: Command>(server: &Fixture, user: &str, command: C) -> Result<C::Output> {
    let (caller, _) = server.sign_in(user).await;
    let op = format!("op-{}", rand::random::<u64>());
    let output = execute(&server.state, &caller, &call(&op, server.now(), &command)).await?;
    Ok(serde_json::from_value(output)?)
}

async fn ask<Q: Query>(server: &Fixture, user: &str, question: Q) -> Result<Q::Output> {
    let (caller, _) = server.sign_in(user).await;
    let args = serde_json::to_value(question)?;
    let output = query(&server.state, &caller, Q::NAME, args).await?;
    Ok(serde_json::from_value(output)?)
}

/// Those on the first page.
async fn list(server: &Fixture, user: &str) -> Result<Vec<Webhook>> {
    let page = ask(server, user, Webhooks { before: None }).await?;
    Ok(page.items)
}

fn create(channel: &str, name: &str, token: &str) -> CreateWebhook {
    CreateWebhook {
        channel: id(channel),
        name: name.into(),
        token: token.into(),
    }
}

/// The path of the address that a person copies.
fn at(webhook: &Id, token: &str) -> String {
    let address = address(ORIGIN, webhook, token);
    address.strip_prefix(ORIGIN).unwrap().to_owned()
}

async fn post(server: &Fixture, path: &str, body: String) -> (u16, Value) {
    let url = format!("http://{}{path}", server.address);
    let request = reqwest::Client::new().post(url).body(body);
    let reply = request.send().await.unwrap();
    let status = reply.status().as_u16();
    let text = reply.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn say(server: &Fixture, path: &str, text: &str) -> (u16, Value) {
    post(server, path, json!({"content": text}).to_string()).await
}

async fn history(server: &Fixture, channel: &str) -> Vec<Message> {
    let question = History {
        channel: id(channel),
        from: Anchor::Newest,
        limit: None,
    };
    ask(server, "owner", question).await.unwrap().messages
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_who_change_a_webhook_do_not_undo_each_other() {
    let Some(server) = workspace().await else {
        return;
    };
    let hook = run(&server, "admin", create("general", "CI", &secret()))
        .await
        .unwrap();
    // What somebody wants, and what they saw.
    let rename = |name: &str, seen: &str| UpdateWebhook {
        webhook: hook.clone(),
        name: Some(name.into()),
        before_name: Some(seen.into()),
        channel: None,
        before_channel: None,
    };
    let send_to = |channel: &str, seen: &str| UpdateWebhook {
        webhook: hook.clone(),
        name: None,
        before_name: None,
        channel: Some(id(channel)),
        before_channel: Some(id(seen)),
    };
    let now = async || {
        let one = list(&server, "admin").await.unwrap().remove(0);
        (one.name, one.channel.as_str().to_owned())
    };
    run(&server, "owner", rename("Builds", "CI")).await.unwrap();
    // The other field is nobody's business.
    run(&server, "admin", send_to("news", "general"))
        .await
        .unwrap();
    assert_eq!(now().await, ("Builds".into(), "news".into()));

    let late = run(&server, "admin", rename("Deploys", "CI")).await;
    assert_eq!(code(late), Code::Conflict);
    let late = run(&server, "owner", send_to("secret", "general")).await;
    assert_eq!(code(late), Code::Conflict);
    assert_eq!(now().await, ("Builds".into(), "news".into()));
    // Both want the same, and whoever has looked again may change it.
    run(&server, "admin", rename("Builds", "CI")).await.unwrap();
    run(&server, "admin", rename("Deploys", "Builds"))
        .await
        .unwrap();
    assert_eq!(now().await, ("Deploys".into(), "news".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_whoever_manages_a_channels_webhooks_can_touch_them() {
    let Some(server) = workspace().await else {
        return;
    };
    let hook = run(&server, "admin", create("general", " CI ", &secret()))
        .await
        .unwrap();
    let hidden = run(&server, "owner", create("secret", "Plans", &secret()))
        .await
        .unwrap();
    let update = |webhook: &Id, channel: Option<&str>| UpdateWebhook {
        webhook: webhook.clone(),
        name: Some("x".into()),
        before_name: None,
        channel: channel.map(id),
        before_channel: None,
    };
    let rotate = |webhook: &Id| SetWebhookToken {
        webhook: webhook.clone(),
        token: secret(),
    };
    let delete = |webhook: &Id| DeleteWebhook {
        webhook: webhook.clone(),
    };
    for (user, webhook, expected) in [
        ("mira", &hook, Code::Denied),
        ("stranger", &hook, Code::NotFound),
        ("admin", &hidden, Code::NotFound),
    ] {
        let refused = [
            run(&server, user, update(webhook, None)).await,
            run(&server, user, rotate(webhook)).await,
            run(&server, user, delete(webhook)).await,
        ];
        for refused in refused {
            assert_eq!(code(refused), expected, "{user}");
        }
    }
    assert_eq!(code(list(&server, "mira").await), Code::Denied);
    let mine = list(&server, "admin").await.unwrap();
    assert_eq!((mine.len(), mine[0].name.as_str()), (1, "CI"));
    assert_eq!(mine[0].user.as_str(), format!("webhook_{hook}"));
    assert_eq!(list(&server, "owner").await.unwrap().len(), 2);

    for (channel, name, expected) in [
        ("voice", "x", Code::Invalid),
        ("direct", "x", Code::Invalid),
        ("old", "x", Code::Conflict),
        ("secret", "x", Code::NotFound),
        ("missing", "x", Code::NotFound),
        ("general", " ", Code::Invalid),
        ("general", "x\ny", Code::Invalid),
    ] {
        let refused = run(&server, "admin", create(channel, name, &secret())).await;
        assert_eq!(code(refused), expected, "{channel} {name:?}");
    }
    let weak = run(&server, "admin", create("general", "x", "awh_short")).await;
    assert_eq!(code(weak), Code::Invalid);
    // Moving asks for the right in the other channel too.
    let refused = run(&server, "admin", update(&hook, Some("secret"))).await;
    assert_eq!(code(refused), Code::NotFound);
    for (channel, expected) in [("old", Code::Conflict), ("voice", Code::Invalid)] {
        let refused = run(&server, "admin", update(&hook, Some(channel))).await;
        assert_eq!(code(refused), expected);
    }
    for _ in 1..MAX_PER_CHANNEL {
        run(&server, "admin", create("general", "x", &secret()))
            .await
            .unwrap();
    }
    let news = |name: &str| create("news", name, &secret());
    let (one, two) = tokio::join!(
        run(&server, "admin", create("general", "x", &secret())),
        run(&server, "admin", news("elsewhere"))
    );
    assert_eq!(code(one), Code::Conflict);
    let refused = run(&server, "admin", update(&two.unwrap(), Some("general"))).await;
    assert_eq!(code(refused), Code::Conflict);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_posts_texts_and_names_nobody() {
    let Some(server) = workspace().await else {
        return;
    };
    let token = secret();
    let hook = run(&server, "admin", create("general", "CI", &token))
        .await
        .unwrap();
    let path = at(&hook, &token);
    assert_eq!(path, format!("/api/webhooks/{hook}/{token}"));
    let (status, body) = say(&server, &path, " @everyone the build is red ").await;
    assert_eq!(status, 200);
    let slack = json!({"text": "from Slack", "username": "x"}).to_string();
    assert_eq!(post(&server, &path, slack).await.0, 200);
    let messages = history(&server, "general").await;
    assert_eq!(messages.len(), 2);
    assert_eq!(json!(messages[0].id), body["id"]);
    let first = &messages[0];
    assert_eq!(first.body.as_deref(), Some("@everyone the build is red"));
    assert_eq!(first.author.as_str(), format!("webhook_{hook}"));
    assert_eq!(first.mentions, Mentions::default());
    let other = run(&server, "admin", create("general", "Newer", &secret())).await;
    other.unwrap();
    // Only the one that somebody asks about, however many there are.
    let users = vec![first.author.clone()];
    let names = ask(&server, "mira", WebhookNames { users }).await.unwrap();
    assert_eq!(names.len(), 1);
    assert_eq!(
        (names[0].name.as_str(), &names[0].user),
        ("CI", &first.author)
    );
    let users = vec![first.author.clone(); MAX_LOOKUP + 1];
    let many = ask(&server, "mira", WebhookNames { users }).await;
    assert_eq!(code(many), Code::Invalid);
    // People moderate it like any other message.
    let delete = Delete {
        message: first.id.clone(),
    };
    run(&server, "owner", delete).await.unwrap();
    let users = vec![first.author.clone()];
    let outsider = ask(&server, "stranger", WebhookNames { users }).await;
    assert_eq!(code(outsider), Code::Denied);

    let unknown = (404, json!({"error": "unknown_webhook"}));
    for wrong in [
        at(&hook, &secret()),
        at(&id("other"), &token),
        at(&hook, "x"),
    ] {
        assert_eq!(say(&server, &wrong, "x").await, unknown, "{wrong}");
    }
    let long = json!({"content": "x".repeat(MAX_BODY + 1)}).to_string();
    let huge = json!({"content": "x", "pad": "x".repeat(MAX_BODY_BYTES)}).to_string();
    for (body, status, name) in [
        ("{".to_owned(), 400, "invalid_json"),
        ("{}".to_owned(), 400, "invalid_payload"),
        (json!({"content": " "}).to_string(), 400, "invalid_payload"),
        (long, 400, "content_too_long"),
        (huge, 413, "payload_too_large"),
    ] {
        let refused = post(&server, &path, body).await;
        assert_eq!(refused, (status, json!({"error": name})));
    }
    assert_eq!(history(&server, "general").await.len(), 2);
    for table in ["webhooks", "audit_log", "receipts", "messages"] {
        for hidden in [token.as_str(), "from Slack"] {
            let found = format!("SELECT count(*) FROM {table} t WHERE t::text LIKE '%{hidden}%'");
            assert_eq!(count(&server, &found).await, 0, "{table}");
        }
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_address_works_until_it_is_changed_or_deleted() {
    let Some(server) = workspace().await else {
        return;
    };
    let (first, second) = (secret(), secret());
    let hook = run(&server, "admin", create("general", "CI", &first))
        .await
        .unwrap();
    let rotate = SetWebhookToken {
        webhook: hook.clone(),
        token: second.clone(),
    };
    // The answer got lost, and the client asks again.
    let (admin, _) = server.sign_in("admin").await;
    let rotate = call("rotate", server.now(), &rotate);
    for _ in 0..2 {
        execute(&server.state, &admin, &rotate).await.unwrap();
    }
    assert_eq!(say(&server, &at(&hook, &first), "x").await.0, 404);
    let path = at(&hook, &second);
    assert_eq!(say(&server, &path, "one").await.0, 200);
    let taken = run(&server, "admin", create("news", "x", &second)).await;
    assert_eq!(code(taken), Code::Conflict);

    let update = UpdateWebhook {
        webhook: hook.clone(),
        name: Some("Builds".into()),
        before_name: None,
        channel: Some(id("news")),
        before_channel: None,
    };
    run(&server, "admin", update).await.unwrap();
    assert_eq!(say(&server, &path, "two").await.0, 200);
    assert_eq!(history(&server, "general").await.len(), 1);
    assert_eq!(history(&server, "news").await.len(), 1);
    let listed = list(&server, "admin").await.unwrap().remove(0);
    assert_eq!(listed.name, "Builds");
    assert_eq!(listed.last_used_at, Some(server.now()));

    let closed = (409, json!({"error": "channel_unavailable"}));
    sql(
        &server,
        "UPDATE channels SET archived = true WHERE id = 'news'",
    )
    .await;
    assert_eq!(say(&server, &path, "x").await, closed);
    sql(&server, "DELETE FROM channels WHERE id = 'news'").await;
    assert_eq!(say(&server, &path, "x").await, closed);

    let other = secret();
    let hook = run(&server, "admin", create("general", "Gone", &other))
        .await
        .unwrap();
    let path = at(&hook, &other);
    assert_eq!(say(&server, &path, "last words").await.0, 200);
    run(&server, "admin", DeleteWebhook { webhook: hook })
        .await
        .unwrap();
    assert_eq!(say(&server, &path, "x").await.0, 404);
    let messages = history(&server, "general").await;
    let author = &messages.last().unwrap().author;
    let users = vec![author.clone()];
    let names = ask(&server, "mira", WebhookNames { users }).await.unwrap();
    let name = names.iter().find(|name| name.user == *author).unwrap();
    assert_eq!(name.name, "Gone");
    let actions = "SELECT count(DISTINCT action) FROM audit_log WHERE action LIKE 'webhook.%'";
    assert_eq!(count(&server, actions).await, 4);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_webhook_has_its_own_limit() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut paths = Vec::new();
    for name in ["busy", "calm"] {
        let token = secret();
        let hook = run(&server, "admin", create("general", name, &token))
            .await
            .unwrap();
        paths.push(at(&hook, &token));
    }
    // All at once, so none can slip past the count.
    let mut tasks = tokio::task::JoinSet::new();
    for n in 0..40 {
        let url = format!("http://{}{}", server.address, paths[0]);
        let body = json!({"content": n.to_string()}).to_string();
        tasks.spawn(async move {
            let request = reqwest::Client::new().post(url).body(body);
            let reply = request.send().await.unwrap();
            let wait = reply.headers().get("retry-after").cloned();
            (reply.status().as_u16(), wait.is_some())
        });
    }
    let mut sent = 0;
    while let Some(reply) = tasks.join_next().await {
        match reply.unwrap() {
            (200, false) => sent += 1,
            (429, true) => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(sent, 30);
    assert_eq!(history(&server, "general").await.len(), 30);
    assert_eq!(say(&server, &paths[1], "x").await.0, 200);
    server.advance(1_000);
    assert_eq!(say(&server, &paths[0], "x").await.0, 200);
    server.close().await;
}

/// The address of 1.x has the row's ID and a secret of which 1.x stored the
/// SHA-256 in hexadecimal digits. With both, the same address goes on working.
#[tokio::test(flavor = "multi_thread")]
async fn an_address_from_1x_goes_on_working() {
    let Some(server) = workspace().await else {
        return;
    };
    let token = secret();
    sql(
        &server,
        &format!(
            "INSERT INTO users (id, created_at, disabled_at) VALUES ('webhook_k57', 5, 5);
             INSERT INTO webhooks (id, user_id, channel_id, name, token_hash, token_hint,
                created_by, created_at)
             VALUES ('k57', 'webhook_k57', 'general', 'Old',
                decode(encode(sha256('{token}'::bytea), 'hex'), 'hex'), '1x1x', 'admin', 5)"
        ),
    )
    .await;
    let path = format!("/api/webhooks/k57/{token}");
    assert_eq!(say(&server, &path, "still here").await.0, 200);
    server.close().await;
}

/// A name such as "Layoffs" tells what a private channel is about.
#[tokio::test(flavor = "multi_thread")]
async fn only_whoever_sees_a_channel_learns_the_names_of_its_webhooks() {
    let Some(server) = workspace().await else {
        return;
    };
    let open = run(&server, "admin", create("general", "CI", &secret())).await;
    let mut users = vec![id(&format!("webhook_{}", open.unwrap()))];
    let mut hidden = Vec::new();
    for name in ["Plans", "Old plans"] {
        let hook = run(&server, "owner", create("secret", name, &secret())).await;
        hidden.push(hook.unwrap());
    }
    users.extend(hidden.iter().map(|hook| id(&format!("webhook_{hook}"))));
    let webhook = hidden.pop().unwrap();
    run(&server, "owner", DeleteWebhook { webhook })
        .await
        .unwrap();
    let names = async |user: &str| {
        let users = users.clone();
        let names = ask(&server, user, WebhookNames { users }).await.unwrap();
        let mut names: Vec<String> = names.into_iter().map(|author| author.name).collect();
        names.sort();
        names
    };
    assert_eq!(names("owner").await, ["CI", "Old plans", "Plans"]);
    for outside in ["admin", "mira"] {
        assert_eq!(names(outside).await, ["CI"], "{outside}");
    }
    sql(
        &server,
        "INSERT INTO channel_members VALUES ('secret', 'mira', 1)",
    )
    .await;
    assert_eq!(names("mira").await.len(), 3);
    server.close().await;
}

/// Whoever made an address knows it, wherever they are.
#[tokio::test(flavor = "multi_thread")]
async fn an_address_stops_with_whoever_made_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let make = async |user: &str, channel: &str, name: &str| {
        let token = secret();
        let hook = run(&server, user, create(channel, name, &token)).await;
        let hook = hook.unwrap();
        let path = at(&hook, &token);
        (hook, path)
    };
    let hook = async |id: &Id| {
        let all = list(&server, "owner").await.unwrap();
        all.into_iter().find(|one| one.id == *id).unwrap()
    };
    let (news, news_path) = make("admin", "news", "News").await;
    let (general, general_path) = make("admin", "general", "General").await;
    let (moved, moved_path) = make("admin", "general", "Moved").await;
    let (_, others) = make("owner", "news", "Other").await;
    // Somebody else decides where it posts, so it goes on.
    let away = UpdateWebhook {
        webhook: moved.clone(),
        name: None,
        before_name: None,
        channel: Some(id("secret")),
        before_channel: None,
    };
    run(&server, "owner", away).await.unwrap();

    let block = BlockUsers {
        channel: id("news"),
        block: vec![id("admin")],
        unblock: vec![],
    };
    run(&server, "owner", block).await.unwrap();
    assert_eq!(say(&server, &news_path, "x").await.0, 404);
    assert!(hook(&news).await.lost);
    for path in [&general_path, &moved_path, &others] {
        assert_eq!(say(&server, path, "x").await.0, 200);
    }

    let user = id("admin");
    run(&server, "owner", Kick { user }).await.unwrap();
    for path in [&general_path, &moved_path] {
        assert_eq!(say(&server, path, "x").await.0, 404);
    }
    assert_eq!(say(&server, &others, "x").await.0, 200);
    assert!(hook(&general).await.lost && hook(&moved).await.lost);
    let token = secret();
    let renew = SetWebhookToken {
        webhook: general.clone(),
        token: token.clone(),
    };
    run(&server, "owner", renew).await.unwrap();
    assert_eq!(say(&server, &at(&general, &token), "x").await.0, 200);
    assert!(!hook(&general).await.lost);
    server.close().await;
}

/// There can be ten in each of thousands of channels.
#[tokio::test(flavor = "multi_thread")]
async fn the_list_of_webhooks_comes_in_pages() {
    let Some(server) = workspace().await else {
        return;
    };
    // Two of them at each time, so that a page ends between them.
    sql(
        &server,
        "INSERT INTO users (id, created_at) SELECT 'webhook_' || md5(n::text), 1
            FROM generate_series(1, 251) n;
         INSERT INTO webhooks (id, user_id, channel_id, name, created_by, created_at)
            SELECT md5(n::text), 'webhook_' || md5(n::text), 'general', repeat('n', 80), 'admin',
                n / 2 FROM generate_series(1, 251) n",
    )
    .await;
    let (mut found, mut before): (Vec<Webhook>, Option<Cursor>) = (vec![], None);
    loop {
        let page = ask(&server, "admin", Webhooks { before }).await.unwrap();
        assert!(!page.items.is_empty() && page.items.len() <= 100);
        found.extend(page.items);
        before = page.next;
        if before.is_none() {
            break;
        }
    }
    let ids: std::collections::BTreeSet<&Id> = found.iter().map(|one| &one.id).collect();
    assert_eq!((ids.len(), found.len()), (251, 251));
    assert!(found.is_sorted_by(|a, b| a.created_at >= b.created_at));
    server.close().await;
}
