//! A workspace with a few channels, and a feature that owns uploads.
use crate::support::{Fixture, Socket, call, server_with};
use aulora_api::{Code, Command, Id, Query, Server, access::*, chat::*};
use aulora_backend::{
    Ctx, Env, Error, Happening, MessageHook, Module, Result, execute, modules, query, run_next,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::AssertSqlSafe;

/// What everyone may do in a new workspace, as far as chat asks for it.
pub const EVERYONE_MAY: &[Permission] = &[
    Permission::ViewChannel,
    Permission::SendMessages,
    Permission::SendInThreads,
    Permission::CreateThreads,
    Permission::AttachFiles,
    Permission::AddReactions,
    Permission::ReadHistory,
];

pub fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

pub fn ids(names: &[&str]) -> Vec<Id> {
    names.iter().map(|name| id(name)).collect()
}

pub fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

/// Plays the feature that keeps uploads, and writes down what it is told.
struct Uploads;
impl Uploads {
    async fn note(ctx: &mut Ctx, what: String) -> Result<()> {
        sqlx::query("INSERT INTO happenings (what) VALUES ($1)")
            .bind(what)
            .execute(ctx.db())
            .await?;
        Ok(())
    }
}
impl MessageHook for Uploads {
    const ATTACHMENTS: bool = true;

    async fn on(ctx: &mut Ctx, what: &Happening<'_>) -> Result<()> {
        match what {
            Happening::Posted(message) => {
                for upload in &message.attachments {
                    let bound = sqlx::query(
                        "UPDATE uploads SET message = $1
                         WHERE id = $2 AND owner = $3 AND message IS NULL",
                    )
                    .bind(message.id.as_str())
                    .bind(upload.as_str())
                    .bind(message.author.as_str())
                    .execute(ctx.db())
                    .await?;
                    if bound.rows_affected() == 0 {
                        return Err(Error::not_found());
                    }
                }
                if message.body == "refuse this" {
                    return Err(Error::conflict("Refused after everything was written."));
                }
                let people: Vec<&str> = message.people.iter().map(Id::as_str).collect();
                Self::note(ctx, format!("posted {} {}", message.body, people.join(","))).await
            }
            Happening::Edited { body, .. } => Self::note(ctx, format!("edited {body}")).await,
            Happening::Deleted { messages, .. } => {
                for message in *messages {
                    sqlx::query("UPDATE uploads SET message = 'gone' WHERE message = $1")
                        .bind(message.as_str())
                        .execute(ctx.db())
                        .await?;
                }
                Self::note(ctx, format!("deleted {}", messages.len())).await
            }
            Happening::Reacted {
                user, emoji, added, ..
            } => Self::note(ctx, format!("reacted {user} {emoji} {added}")).await,
        }
    }
}

pub fn with_uploads() -> Vec<Module> {
    let mut all = modules();
    all.push(
        Module::new()
            .migration(
                90_001,
                "uploads",
                "CREATE TABLE uploads (id text PRIMARY KEY, owner text NOT NULL, message text);
                 CREATE TABLE happenings (n bigserial, what text NOT NULL);
                 -- The server's own feature for files checks each of them as well.
                 CREATE FUNCTION upload_too() RETURNS trigger LANGUAGE plpgsql AS $$
                 BEGIN
                    INSERT INTO attachments (id, uploader, place, state, size, created_at,
                        idle_since) VALUES (NEW.id, NEW.owner, 'own', 'ready', 1, 1,
                        1800000000000);
                    RETURN NEW;
                 END $$;
                 CREATE TRIGGER upload_too BEFORE INSERT ON uploads
                    FOR EACH ROW EXECUTE FUNCTION upload_too();",
            )
            .message_hook::<Uploads>(),
    );
    all
}

/// `owner` owns it, and `mod` moderates messages, pins and may call everyone.
/// `mira` and `theo` hold nothing. `stranger` isn't a member. `general` and
/// `random` are public, `secret` belongs to `owner` and `mira`, and `direct` is
/// the conversation of `mira` and `theo`.
pub async fn workspace() -> Option<Fixture> {
    // Most tests send faster than people do.
    workspace_with(|env| env.with("SEND_RATE_LIMIT", "100000")).await
}

pub async fn workspace_with(env: impl FnOnce(&Env) -> Env) -> Option<Fixture> {
    let server = server_with(with_uploads(), |settings| {
        settings.env = env(&settings.env);
    })
    .await?;
    for name in ["owner", "mod", "mira", "theo", "stranger"] {
        server.sign_in(name).await;
    }
    let everyone = Permissions::of(EVERYONE_MAY).bits();
    let mods = Permissions::of(&[
        Permission::ManageMessages,
        Permission::PinMessages,
        Permission::MentionEveryone,
    ])
    .bits();
    sql(
        &server,
        &format!(
            "UPDATE workspace SET id = 'w', claimed_at = 1;
             INSERT INTO roles (id, name, position, permissions, mentionable) VALUES
                ('everyone', 'everyone', 0, {everyone}, true), ('team', 'team', 1, 0, true),
                ('quiet', 'quiet', 2, 0, false), ('mods', 'mods', 3, {mods}, false);
             INSERT INTO members (user_id, owner, joined_at) VALUES
                ('owner', true, 1), ('mod', false, 2), ('mira', false, 3), ('theo', false, 4);
             INSERT INTO member_roles VALUES ('mod', 'mods');
             INSERT INTO channels (id, kind, private, dm_key, created_at) VALUES
                ('general', 'text', false, NULL, 1), ('random', 'text', false, NULL, 1),
                ('secret', 'text', true, NULL, 1), ('direct', 'dm', false, 'dm:mira:theo', 1);
             INSERT INTO channel_members VALUES
                ('secret', 'owner', 1), ('secret', 'mira', 1),
                ('direct', 'mira', 1), ('direct', 'theo', 1);"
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

pub async fn strings(server: &Fixture, text: &str) -> Vec<String> {
    sqlx::query_scalar(AssertSqlSafe(text))
        .fetch_all(server.state.pool())
        .await
        .unwrap()
}

/// Everyone's baseline without these.
pub async fn without(server: &Fixture, denied: &[Permission]) {
    let bits = Permissions::of(EVERYONE_MAY)
        .without(Permissions::of(denied))
        .bits();
    let change = format!("UPDATE roles SET permissions = {bits} WHERE id = 'everyone'");
    sql(server, &change).await;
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

pub fn reply(root: &Sent, body: &str) -> SendMessage {
    SendMessage {
        thread: Some(root.id.clone()),
        ..text("general", body)
    }
}

pub fn naming(body: &str, users: &[&str]) -> SendMessage {
    SendMessage {
        mentions: Mentions {
            users: ids(users),
            ..Mentions::default()
        },
        ..text("general", body)
    }
}

/// Sends a plain text and expects it to work.
pub async fn say(server: &Fixture, user: &str, channel: &str, body: &str) -> Sent {
    run(server, user, text(channel, body)).await.unwrap()
}

pub fn delete(message: &Sent) -> Delete {
    Delete {
        message: message.id.clone(),
    }
}

pub fn edit(message: &Sent, body: &str) -> Edit {
    Edit {
        message: message.id.clone(),
        body: body.into(),
    }
}

/// The same by someone who began with this revision of the text.
pub fn correct(message: &Sent, seen: i64, body: &str) -> Correct {
    Correct {
        message: message.id.clone(),
        body: body.into(),
        seen: Some(seen),
    }
}

pub fn pin(message: &Sent, pinned: bool) -> Pin {
    Pin {
        message: message.id.clone(),
        pinned,
    }
}

pub fn react(message: &Sent, emoji: &str, on: bool) -> React {
    React {
        message: message.id.clone(),
        emoji: emoji.into(),
        on,
    }
}

pub fn history(channel: &str, from: Anchor) -> History {
    History {
        channel: id(channel),
        from,
        limit: None,
    }
}

/// One message as this person sees it.
pub async fn look(server: &Fixture, user: &str, message: &Sent) -> Option<Message> {
    let question = MessagesById {
        messages: vec![message.id.clone()],
    };
    ask(server, user, question).await.unwrap().pop()
}

pub async fn unread(server: &Fixture, user: &str, channel: &str) -> Option<Unread> {
    let question = UnreadCounts {
        channels: ids(&[channel]),
    };
    ask(server, user, question).await.unwrap().pop()
}

pub fn bodies(messages: &[Message]) -> Vec<&str> {
    messages
        .iter()
        .map(|message| message.body.as_deref().unwrap_or("-"))
        .collect()
}

pub async fn connect(server: &Fixture, user: &str) -> Socket {
    let (_, token) = server.sign_in(user).await;
    server.connect(&token).await
}

/// Subscribes and reads the snapshot, up to `Ready`. Returns the cursor too.
pub async fn open<T: DeserializeOwned>(socket: &mut Socket, stream: &str) -> (T, i64) {
    socket.subscribe(stream, None).await;
    let Some(Server::Snapshot { data, head, .. }) = socket.next().await else {
        panic!("no snapshot of {stream}");
    };
    assert!(matches!(socket.next().await, Some(Server::Ready { .. })));
    (serde_json::from_value(data).unwrap(), head)
}

/// The next event, with its place and what is in it.
pub async fn event(socket: &mut Socket) -> (i64, Option<Value>) {
    match socket.next().await {
        Some(Server::Event { seq, data, .. }) => (seq, data),
        other => panic!("no event but {other:?}"),
    }
}
