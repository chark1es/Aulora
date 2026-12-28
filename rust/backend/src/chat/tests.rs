//! What other features call. Commands are tested in `tests/chat`.
use super::*;
use crate::{
    Result, View, execute, modules, run_next,
    support::{Fixture, call, server_with},
};
use aulora_api::{
    Command,
    access::{Permissions, SetPrivate},
    chat::{Mentions, SendMessage, Sent, System},
};
use sqlx::AssertSqlSafe;
use std::sync::atomic::{AtomicUsize, Ordering};

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

/// Messages that were deleted, in all tests of this file together.
static RELEASED: AtomicUsize = AtomicUsize::new(0);

struct Counting;
impl MessageHook for Counting {
    async fn on(_: &mut Ctx, what: &Happening<'_>) -> Result<()> {
        if let Happening::Deleted { messages, .. } = what {
            RELEASED.fetch_add(messages.len(), Ordering::SeqCst);
        }
        Ok(())
    }
}

/// `mira` and `theo` in `general`, `bot` only in `random`, and `hook`, which is
/// an account and no member.
async fn workspace() -> Option<Fixture> {
    let mut all = modules();
    all.push(Module::new().message_hook::<Counting>());
    workspace_of(all).await
}

async fn workspace_of(all: Vec<Module>) -> Option<Fixture> {
    let server = server_with(all, |settings| {
        settings.env = settings.env.with("SEND_RATE_LIMIT", "100000");
    })
    .await?;
    let may = Permissions::of(&[
        Permission::ViewChannel,
        Permission::SendMessages,
        Permission::SendInThreads,
        Permission::CreateThreads,
        Permission::ReadHistory,
        Permission::ManageChannels,
    ])
    .bits();
    let setup = format!(
        "INSERT INTO users (id, created_at) VALUES ('mira', 1), ('theo', 1), ('bot', 1), ('hook', 1);
         INSERT INTO roles (id, name, position, permissions, mentionable) VALUES
            ('everyone', 'everyone', 0, {may}, false), ('team', 'team', 1, 0, true);
         INSERT INTO members (user_id, joined_at, bot_grants, bot_scoped) VALUES
            ('mira', 1, NULL, false), ('theo', 1, NULL, false), ('bot', 1, {may}, true);
         INSERT INTO member_roles VALUES ('mira', 'team'), ('theo', 'team');
         INSERT INTO channels (id, kind, archived, created_at) VALUES
            ('general', 'text', false, 1), ('random', 'text', false, 1), ('old', 'text', true, 1);
         INSERT INTO bot_channels VALUES ('bot', 'random'), ('bot', 'old');"
    );
    sqlx::raw_sql(AssertSqlSafe(setup))
        .execute(server.state.pool())
        .await
        .unwrap();
    Some(server)
}

async fn begin(server: &Fixture) -> Ctx {
    Ctx::begin(&server.state, None).await.unwrap()
}

async fn run<C: Command>(server: &Fixture, user: &str, command: &C) -> Result<C::Output> {
    let (caller, _) = server.sign_in(user).await;
    let op = format!("op-{}", rand::random::<u64>());
    let output = execute(&server.state, &caller, &call(&op, server.now(), command)).await?;
    Ok(serde_json::from_value(output)?)
}

async fn count(server: &Fixture, sql: &str) -> i64 {
    sqlx::query_scalar(AssertSqlSafe(sql))
        .fetch_one(server.state.pool())
        .await
        .unwrap()
}

fn message(channel: &str, body: &str) -> SendMessage {
    SendMessage {
        channel: id(channel),
        body: body.into(),
        thread: None,
        reply_to: None,
        attachments: vec![],
        mentions: Mentions::default(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_webhook_writes_and_calls_nobody() {
    let Some(server) = workspace().await else {
        return;
    };
    let write = async |channel: &str, what: Post| -> Result<Sent> {
        let mut ctx = begin(&server).await;
        let sent = post(&mut ctx, &id("hook"), &id(channel), what).await?;
        ctx.commit().await?;
        Ok(sent)
    };
    let words = || Post::Text("@everyone the build is red".into());
    let sent = write("general", words()).await.unwrap();
    let mut db = server.state.pool().acquire().await.unwrap();
    let found = recall(&server.state, &mut db, &sent.id).await.unwrap();
    let found = found.unwrap();
    assert_eq!(found.body, "@everyone the build is red");
    assert_eq!(found.author, id("hook"));
    assert!(found.people.is_empty() && !found.everyone);
    for (channel, expected) in [("old", Code::Denied), ("missing", Code::NotFound)] {
        assert_eq!(code(write(channel, words()).await), expected);
    }
    for body in [String::new(), "x".repeat(4001)] {
        let refused = write("general", Post::Text(body)).await;
        assert_eq!(code(refused), Code::Invalid);
    }

    // A line has no text, only what it speaks of.
    let line = System {
        kind: "call".into(),
        target: Some(id("some-call")),
    };
    let sent = write("general", Post::Line(line.clone())).await.unwrap();
    let found = recall(&server.state, &mut db, &sent.id).await.unwrap();
    let found = found.unwrap();
    assert_eq!((found.system, found.body.as_str()), (Some(line), ""));
    drop(db);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_sends_with_its_own_rights() {
    let Some(server) = workspace().await else {
        return;
    };
    let write = async |channel: &str| -> Result<Sent> {
        let mut ctx = begin(&server).await;
        let sent = send(&mut ctx, &id("bot"), message(channel, "beep")).await?;
        ctx.commit().await?;
        Ok(sent)
    };
    write("random").await.unwrap();
    assert_eq!(code(write("general").await), Code::NotFound);
    assert_eq!(code(write("old").await), Code::Denied);
    server.close().await;
}

/// A job may run long after the message was sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_later_job_learns_whom_a_message_named_or_that_it_is_gone() {
    let Some(server) = workspace().await else {
        return;
    };
    let named = SendMessage {
        mentions: Mentions {
            roles: vec![id("team")],
            channels: vec![id("random")],
            ..Mentions::default()
        },
        ..message("general", "hey")
    };
    let sent = run(&server, "mira", &named).await.unwrap();
    let edit = api::Edit {
        message: sent.id.clone(),
        body: "hello".into(),
    };
    run(&server, "mira", &edit).await.unwrap();
    let mut db = server.state.pool().acquire().await.unwrap();
    let found = recall(&server.state, &mut db, &sent.id).await.unwrap();
    let expected = Posted {
        id: sent.id.clone(),
        channel: id("general"),
        seq: sent.seq,
        at: sent.at,
        author: id("mira"),
        body: "hello".into(),
        thread: None,
        reply_to: None,
        attachments: vec![],
        people: vec![id("theo")],
        channels: vec![id("random")],
        categories: vec![],
        everyone: false,
        here: false,
        system: None,
    };
    assert_eq!(found, Some(expected));
    let delete = api::Delete {
        message: sent.id.clone(),
    };
    run(&server, "mira", &delete).await.unwrap();
    for gone in [sent.id, id("missing")] {
        assert_eq!(recall(&server.state, &mut db, &gone).await.unwrap(), None);
    }
    drop(db);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_channel_is_emptied_in_steps() {
    let Some(server) = workspace().await else {
        return;
    };
    let root = run(&server, "mira", &message("general", "root")).await;
    let root = root.unwrap();
    let reply = SendMessage {
        thread: Some(root.id.clone()),
        reply_to: Some(root.id.clone()),
        ..message("general", "reply")
    };
    run(&server, "theo", &reply).await.unwrap();
    let kept = run(&server, "mira", &message("random", "kept")).await;
    // More than one step. The text doesn't matter here.
    let many = format!(
        "INSERT INTO messages (id, channel_id, seq, author_id, created_at, body, thread_id)
         SELECT 'm' || n, 'general', n + 2, 'theo', 1, 'x', CASE WHEN n % 2 = 0 THEN '{}' END
         FROM generate_series(1, 1100) n",
        root.id
    );
    sqlx::raw_sql(AssertSqlSafe(many))
        .execute(server.state.pool())
        .await
        .unwrap();
    let mark = api::MarkRead {
        channel: id("general"),
        seq: 2,
    };
    run(&server, "theo", &mark).await.unwrap();

    let mut ctx = begin(&server).await;
    crate::access::change(ctx.db()).await.unwrap();
    sqlx::query("DELETE FROM channels WHERE id = 'general'")
        .execute(ctx.db())
        .await
        .unwrap();
    channel_deleted(&mut ctx, &id("general")).await.unwrap();
    ctx.commit().await.unwrap();
    // Nobody waits for the job to lose sight of it.
    let mut db = server.state.pool().acquire().await.unwrap();
    let refused = reads(&mut db, &id("mira"), &id("general"), server.now()).await;
    assert_eq!(code(refused), Code::NotFound);
    drop(db);
    let before = RELEASED.load(Ordering::SeqCst);
    while run_next(&server.state).await.unwrap() {}
    assert!(RELEASED.load(Ordering::SeqCst) >= before + 1102);
    for (left, expected) in [
        ("SELECT count(*) FROM messages", 1),
        ("SELECT count(*) FROM thread_participants", 0),
        ("SELECT count(*) FROM read_states", 0),
        ("SELECT count(*) FROM chat_channels", 1),
        ("SELECT count(*) FROM jobs WHERE kind = 'chat.purge'", 0),
    ] {
        assert_eq!(count(&server, left).await, expected, "{left}");
    }
    kept.unwrap();
    server.close().await;
}

/// A sender has passed every check when the channel is closed to them. The
/// change waits for the message, and the next message is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_right_holds_until_the_message_is_stored() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut ctx = begin(&server).await;
    let first = send(&mut ctx, &id("theo"), message("general", "first")).await;
    first.unwrap();
    let close = tokio::spawn({
        let state = server.state.clone();
        let (mira, _) = server.sign_in("mira").await;
        let private = SetPrivate {
            channel: id("general"),
            private: true,
            members: vec![],
        };
        let private = call("private", server.now(), &private);
        async move { execute(&state, &mira, &private).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert!(!close.is_finished());
    let private = "SELECT count(*) FROM channels WHERE private";
    assert_eq!(count(&server, private).await, 0);
    ctx.commit().await.unwrap();
    close.await.unwrap().unwrap();
    assert_eq!(count(&server, private).await, 1);
    let refused = run(&server, "theo", &message("general", "second")).await;
    assert_eq!(code(refused), Code::NotFound);
    assert_eq!(count(&server, "SELECT count(*) FROM messages").await, 1);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_can_be_attached_until_a_feature_checks_it() {
    let mut all = modules();
    for module in &mut all {
        module.message_hooks.clear();
    }
    let Some(server) = workspace_of(all).await else {
        return;
    };
    sqlx::raw_sql(AssertSqlSafe(format!(
        "UPDATE roles SET permissions = permissions | {}",
        Permissions::of(&[Permission::AttachFiles]).bits()
    )))
    .execute(server.state.pool())
    .await
    .unwrap();
    let with = SendMessage {
        attachments: vec![id("anything")],
        ..message("general", "look")
    };
    assert_eq!(code(run(&server, "mira", &with).await), Code::Invalid);
    let without = message("general", "without it");
    run(&server, "mira", &without).await.unwrap();
    server.close().await;
}

/// A socket asks for all channels at once, and before anything is sent for each by itself.
/// The two must never disagree.
#[tokio::test(flavor = "multi_thread")]
async fn asking_for_all_channels_agrees_with_asking_for_each() {
    let Some(server) = workspace().await else {
        return;
    };
    let bits = |permission| Permissions::of(&[permission]).bits();
    let (sees, reads) = (bits(Permission::ViewChannel), bits(Permission::ReadHistory));
    sqlx::raw_sql(AssertSqlSafe(format!(
        "INSERT INTO categories (id, name, position) VALUES ('k', 'k', 0);
         INSERT INTO channels (id, kind, category_id, private, dm_key, created_at) VALUES
            ('hers', 'text', NULL, true, NULL, 1), ('hidden', 'text', 'k', false, NULL, 1),
            ('unread', 'text', NULL, false, NULL, 1), ('direct', 'dm', NULL, false, 'dm:mira', 1);
         INSERT INTO channel_members VALUES ('hers', 'mira', 1), ('direct', 'mira', 1);
         INSERT INTO overrides VALUES ('k', NULL, 'team', NULL, 0, {sees}),
            (NULL, 'unread', 'everyone', NULL, 0, {reads}),
            (NULL, 'hidden', NULL, 'theo', {sees}, 0);"
    )))
    .execute(server.state.pool())
    .await
    .unwrap();
    let keys = [
        "general", "random", "old", "hers", "hidden", "unread", "direct", "missing", "",
    ];
    let keys = keys.map(str::to_owned);
    let mut kinds = std::collections::HashSet::new();
    for user in ["mira", "theo", "bot", "hook"] {
        let (caller, _) = server.sign_in(user).await;
        for prefix in ["chat", "activity"] {
            let (entry, _) = server.state.registry().stream(prefix).unwrap();
            let mut view = View::open(&server.state, &caller).await.unwrap();
            let all = (entry.allowed)(&mut view, &keys).await.unwrap();
            for (key, at_once) in keys.iter().zip(all) {
                let alone = (entry.authorize)(&mut view, key).await.is_ok();
                assert_eq!(at_once, alone, "{user} {prefix}:{key}");
                kinds.insert((prefix, at_once));
            }
        }
    }
    assert_eq!(kinds.len(), 4, "the fixture shows too little");

    // The same with the counts, also in an order that isn't the database's.
    let (mira, _) = server.sign_in("mira").await;
    let sent = message("random", "hello");
    run(&server, "theo", &sent).await.unwrap();
    let (entry, _) = server.state.registry().stream("activity").unwrap();
    let mut view = View::open(&server.state, &mira).await.unwrap();
    let keys = ["random", "hers", "general"].map(str::to_owned);
    let all = (entry.snapshots)(&mut view, &keys).await.unwrap();
    for (key, at_once) in keys.iter().zip(all) {
        let alone = (entry.snapshot)(&mut view, key).await.unwrap();
        assert_eq!(at_once["channel"], key.as_str());
        assert_eq!(at_once, alone);
    }
    // The end of the test waits for every connection.
    drop(view);
    server.close().await;
}
