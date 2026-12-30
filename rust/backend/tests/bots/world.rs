//! A workspace with someone who manages bots, and programs that talk to it.
use crate::support::{Fixture, call, server_with};
use aulora_api::{Code, Command, Id, Query, access::*, bots::*, chat::*};
use aulora_backend::{Result, execute, modules, query, run_next};
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;

/// What everyone may do.
pub const EVERYONE_MAY: &[Permission] = &[
    Permission::ViewChannel,
    Permission::SendMessages,
    Permission::SendInThreads,
    Permission::CreateThreads,
    Permission::AddReactions,
    Permission::ReadHistory,
];
/// What most bots here are granted. `admin` holds all of it.
pub const TALKS: Permissions = Permissions::of(&[
    Permission::ViewChannel,
    Permission::SendMessages,
    Permission::AddReactions,
    Permission::ReadHistory,
]);
pub const RUNNER: &str = "synthetic-runner-token";

pub fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

pub fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

/// A token that nobody would guess, and nobody has to.
pub fn token(prefix: &str) -> String {
    let random: String = (0..43)
        .map(|_| char::from(b'a' + rand::random_range(0..26u8)))
        .collect();
    format!("{prefix}{random}")
}

/// `owner` owns it, `admin` manages bots and holds what everyone does, and
/// `mira` holds nothing more. `stranger` isn't a member. `general` is public, and
/// `secret` belongs to `owner` and `mira`. The server runs bots.
pub async fn workspace() -> Option<Fixture> {
    workspace_with(&[("AULORA_HOSTED_BOTS", "true")]).await
}

pub async fn workspace_with(env: &[(&str, &str)]) -> Option<Fixture> {
    let server = server_with(modules(), |settings| {
        settings.env = settings
            .env
            .with("SEND_RATE_LIMIT", "100000")
            .with("BOT_RUNNER_TOKEN", RUNNER);
        for (name, value) in env {
            settings.env = settings.env.with(name, value);
        }
    })
    .await?;
    for name in ["owner", "admin", "mira", "stranger"] {
        server.sign_in(name).await;
    }
    let everyone = Permissions::of(EVERYONE_MAY).bits();
    let bots = Permissions::of(&[Permission::ManageBots]).bits();
    sql(
        &server,
        &format!(
            "UPDATE workspace SET id = 'w', claimed_at = 1;
             INSERT INTO roles (id, name, position, permissions) VALUES
                ('everyone', 'everyone', 0, {everyone}), ('bots', 'bots', 1, {bots});
             INSERT INTO members (user_id, owner, joined_at) VALUES
                ('owner', true, 1), ('admin', false, 2), ('mira', false, 3);
             INSERT INTO member_roles VALUES ('admin', 'bots');
             INSERT INTO channels (id, kind, private, created_at) VALUES
                ('general', 'text', false, 1), ('random', 'text', false, 1),
                ('secret', 'text', true, 1);
             INSERT INTO channel_members VALUES ('secret', 'owner', 1), ('secret', 'mira', 1);"
        ),
    )
    .await;
    Some(server)
}

pub async fn sql(server: &Fixture, text: &str) {
    sqlx::raw_sql(AssertSqlSafe(text))
        .execute(server.state.pool())
        .await
        .unwrap();
}

pub async fn count(server: &Fixture, text: &str) -> i64 {
    sqlx::query_scalar(AssertSqlSafe(text))
        .fetch_one(server.state.pool())
        .await
        .unwrap()
}

pub async fn run<C: Command>(server: &Fixture, user: &str, command: C) -> Result<C::Output> {
    let (caller, _) = server.sign_in(user).await;
    let op = format!("op-{}", rand::random::<u64>());
    let output = execute(&server.state, &caller, &call(&op, server.now(), &command)).await?;
    Ok(serde_json::from_value(output)?)
}

pub async fn ask<Q: Query>(server: &Fixture, user: &str, question: Q) -> Result<Q::Output> {
    let (caller, _) = server.sign_in(user).await;
    let args = serde_json::to_value(question)?;
    let output = query(&server.state, &caller, Q::NAME, args).await?;
    Ok(serde_json::from_value(output)?)
}

pub async fn drain(server: &Fixture) {
    while run_next(&server.state).await.unwrap() {}
}

pub fn new_bot(name: &str) -> CreateBot {
    CreateBot {
        name: name.into(),
        description: None,
        language: Language::Typescript,
        template: Template::Hello,
    }
}

/// A bot that is switched on and may talk everywhere.
pub async fn talking(server: &Fixture, name: &str) -> Bot {
    let bot = run(server, "admin", new_bot(name)).await.unwrap();
    grant(server, "admin", &bot, TALKS, None).await.unwrap();
    switch(server, &bot, true).await;
    look(server, &bot).await
}

pub async fn look(server: &Fixture, bot: &Id) -> Bot {
    let bots = ask(server, "owner", Bots {}).await.unwrap();
    bots.into_iter().find(|found| found.id == *bot).unwrap()
}

/// Keeps people out of a channel, or lets them in again.
pub fn keep_out(channel: &str, block: &[&str], unblock: &[&str]) -> BlockUsers {
    let all = |users: &[&str]| users.iter().map(|user| id(user)).collect();
    BlockUsers {
        channel: id(channel),
        block: all(block),
        unblock: all(unblock),
    }
}

/// The channels where the bot may be.
pub async fn places(server: &Fixture, bot: &Id) -> Option<Vec<Id>> {
    let question = GetGrants { bot: bot.clone() };
    ask(server, "owner", question).await.unwrap().channels
}

pub async fn grant(
    server: &Fixture,
    user: &str,
    bot: &Id,
    grants: Permissions,
    channels: Option<&[&str]>,
) -> Result<()> {
    let command = SetGrants {
        bot: bot.clone(),
        grants,
        channels: channels.map(|channels| channels.iter().map(|channel| id(channel)).collect()),
        before: None,
    };
    run(server, user, command).await
}

pub async fn switch(server: &Fixture, bot: &Id, enabled: bool) {
    let bot = bot.clone();
    run(server, "admin", SwitchBot { bot, enabled })
        .await
        .unwrap();
}

/// Gives the bot an API token.
pub async fn give_token(server: &Fixture, bot: &Id) -> String {
    give_token_as(server, "admin", bot).await
}

pub async fn give_token_as(server: &Fixture, user: &str, bot: &Id) -> String {
    let token = token(TOKEN_PREFIX);
    let command = SetToken {
        bot: bot.clone(),
        token: token.clone(),
    };
    run(server, user, command).await.unwrap();
    token
}

pub fn text(channel: &str, body: &str) -> SendMessage {
    SendMessage {
        channel: id(channel),
        body: body.into(),
        thread: None,
        reply_to: None,
        attachments: vec![],
        mentions: Mentions::default(),
    }
}

/// Status and body of an answer. A body that isn't JSON is `null`.
pub type Reply = (u16, Value);

pub async fn http(
    server: &Fixture,
    method: &str,
    path: &str,
    authorization: &str,
    body: Option<Value>,
) -> Reply {
    let url = format!("http://{}{path}", server.address);
    let mut request = reqwest::Client::new().request(method.parse().unwrap(), url);
    if !authorization.is_empty() {
        request = request.header("authorization", authorization);
    }
    if let Some(body) = body {
        request = request
            .header("content-type", "application/json")
            .body(body.to_string());
    }
    let reply = request.send().await.unwrap();
    let status = reply.status().as_u16();
    let text = reply.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

pub async fn exchange(server: &Fixture, token: &str) -> Reply {
    http(server, "POST", path::TOKEN, &format!("Bot {token}"), None).await
}

/// A session for the bot, as its program gets one.
pub async fn sign_in(server: &Fixture, bot: &Id) -> String {
    sign_in_as(server, "admin", bot).await
}

/// The same with a token that this person made.
pub async fn sign_in_as(server: &Fixture, user: &str, bot: &Id) -> String {
    let token = give_token_as(server, user, bot).await;
    let (status, body) = exchange(server, &token).await;
    assert_eq!(status, 200, "{body}");
    body["token"].as_str().unwrap().to_owned()
}

/// Sends a command as a program does.
pub async fn order<C: Command>(server: &Fixture, session: &str, command: &C) -> Reply {
    let op = format!("op-{}", rand::random::<u64>());
    let call = serde_json::to_value(call(&op, server.now(), command)).unwrap();
    let bearer = format!("Bearer {session}");
    http(server, "POST", aulora_api::COMMAND, &bearer, Some(call)).await
}

pub async fn question<Q: Query>(server: &Fixture, session: &str, question: &Q) -> Reply {
    let path = format!("{}/{}", aulora_api::QUERY, Q::NAME);
    let args = serde_json::to_value(question).unwrap();
    let bearer = format!("Bearer {session}");
    http(server, "POST", &path, &bearer, Some(args)).await
}

pub async fn events(server: &Fixture, session: &str, cursor: Option<i64>) -> Events {
    let bearer = format!("Bearer {session}");
    let wanted = json!({"cursor": cursor});
    let (status, body) = http(server, "POST", path::EVENTS, &bearer, Some(wanted)).await;
    assert_eq!(status, 200, "{body}");
    serde_json::from_value(body).unwrap()
}

/// Asks as the runner does.
pub async fn runner(server: &Fixture, method: &str, path: &str, body: Option<Value>) -> Reply {
    let path = format!("/bots/runner/{path}");
    http(server, method, &path, &format!("Bearer {RUNNER}"), body).await
}

pub fn file(path: &str, content: &str) -> File {
    File {
        path: path.into(),
        content: content.into(),
    }
}

pub fn save(bot: &Id, files: Vec<File>) -> SaveFiles {
    SaveFiles {
        bot: bot.clone(),
        files,
        delete: vec![],
        language: None,
        base: None,
    }
}

pub fn set(bot: &Id, name: &str, value: &str) -> SetEnv {
    SetEnv {
        bot: bot.clone(),
        set: vec![Setting {
            name: name.into(),
            value: value.into(),
        }],
        remove: vec![],
    }
}

pub async fn deploy(server: &Fixture, bot: &Id, revision: i64) -> Result<()> {
    let bot = bot.clone();
    run(server, "admin", Deploy { bot, revision }).await
}
