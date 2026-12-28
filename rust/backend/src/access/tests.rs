//! What other features call. Commands are tested in `tests/access.rs`.
use super::*;
use crate::{
    Env, Error, Settings, State, execute, modules,
    support::{self, Fixture, Socket, call, server_with},
};
use aulora_api::access::{
    AddChannelMember, Addon, BanUser, Channel, ChannelKind, CreateChannel, CreateInvite, EVERYONE,
    InviteKind, OpenDirect, Override, PinDirect, RedeemInvite, SetOverrides, SetPrivate, Target,
    UpdateChannel, UpdateSettings, UserSnapshot, WorkspaceSnapshot,
};
use aulora_api::{Code, Command, Server};
use aulora_crypto::{ResealStore, SealedRow, StoreError, reseal};
use base64::{Engine, engine::general_purpose::STANDARD};
use rand::{Rng, SeedableRng, rngs::StdRng};
use std::time::Duration;

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

async fn start(env: &[(&str, &str)]) -> Option<Fixture> {
    server_with(modules(), |settings| {
        for (name, value) in env {
            settings.env = settings.env.with(name, value);
        }
    })
    .await
}

async fn begin(server: &Fixture) -> Ctx {
    Ctx::begin(&server.state, None).await.unwrap()
}

/// A new account, as identity reports it.
async fn sign_up(server: &Fixture, name: &str, groups: &[&str]) -> Result<()> {
    server.sign_in(name).await;
    let groups: Vec<String> = groups.iter().map(|group| group.to_string()).collect();
    let mut ctx = begin(server).await;
    let email = format!("{name}@Example.com");
    account_created(&mut ctx, &id(name), &email, true, &groups).await?;
    ctx.commit().await
}

/// A claimed server whose owner is `owner`.
async fn claimed(env: &[(&str, &str)]) -> Option<Fixture> {
    let server = start(env).await?;
    sign_up(&server, "owner", &[]).await.unwrap();
    let mut ctx = begin(&server).await;
    claim_owner(&mut ctx, &id("owner"), "Team").await.unwrap();
    ctx.commit().await.unwrap();
    Some(server)
}

async fn run<C: Command>(server: &Fixture, user: &str, command: &C) -> Result<C::Output> {
    run_on(&server.state, server, user, command).await
}

/// The same on another server process with this database.
async fn run_on<C: Command>(
    state: &State,
    server: &Fixture,
    user: &str,
    command: &C,
) -> Result<C::Output> {
    let (caller, _) = server.sign_in(user).await;
    let op = format!("op-{}", rand::random::<u64>());
    let output = execute(state, &caller, &call(&op, server.now(), command)).await?;
    Ok(serde_json::from_value(output)?)
}

async fn join(server: &Fixture, name: &str) {
    server.sign_in(name).await;
    let mut ctx = begin(server).await;
    change(ctx.db()).await.unwrap();
    account::admit(&mut ctx, &id(name)).await.unwrap();
    ctx.commit().await.unwrap();
}

fn channel(name: &str) -> CreateChannel {
    CreateChannel {
        kind: ChannelKind::Text,
        name: name.into(),
        topic: None,
        category: None,
        private: false,
        members: vec![],
        roles: vec![],
        overrides: vec![],
    }
}

async fn may(server: &Fixture, user: &str, permission: Permission, scope: &Scope) -> Result<()> {
    let mut ctx = begin(server).await;
    let now = ctx.now;
    let member = require(ctx.db(), &id(user), permission, scope, now).await?;
    assert_eq!(member.user(), &id(user));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_is_claimed_once_and_takes_accounts_by_its_settings() {
    let Some(server) = start(&[]).await else {
        return;
    };
    let mut db = server.state.pool().acquire().await.unwrap();
    assert_eq!(
        code(may_register(&mut db, "a@example.com", 0).await),
        Code::Denied
    );
    drop(db);
    for name in ["a", "b"] {
        sign_up(&server, name, &[]).await.unwrap();
    }
    // Two claims at once.
    let claim = async |name: &str| {
        let mut ctx = begin(&server).await;
        claim_owner(&mut ctx, &id(name), "Team").await?;
        ctx.commit().await
    };
    let (one, two) = tokio::join!(claim("a"), claim("b"));
    assert_ne!(one.is_ok(), two.is_ok());
    assert_eq!(code(one.and(two)), Code::Conflict);
    let mut db = server.state.pool().acquire().await.unwrap();
    let owners: i64 = sqlx::query_scalar("SELECT count(*) FROM members WHERE owner")
        .fetch_one(&mut *db)
        .await
        .unwrap();
    assert_eq!(owners, 1);
    let name: String = sqlx::query_scalar("SELECT name FROM workspace")
        .fetch_one(&mut *db)
        .await
        .unwrap();
    assert_eq!(name, "Team");
    may_register(&mut db, "a@example.com", 0).await.unwrap();
    sqlx::query("UPDATE workspace SET settings = $1")
        .bind(json!({"allowedEmailDomains": ["example.com"]}))
        .execute(&mut *db)
        .await
        .unwrap();
    may_register(&mut db, " A@Example.COM ", 0).await.unwrap();
    for bad in [
        "a@evil.com",
        "a@sub.example.com",
        "a@example.com.evil",
        "example.com",
    ] {
        assert_eq!(
            code(may_register(&mut db, bad, 0).await),
            Code::Denied,
            "{bad}"
        );
    }
    sqlx::query("UPDATE workspace SET settings = $1")
        .bind(json!({"signupEnabled": false}))
        .execute(&mut *db)
        .await
        .unwrap();
    assert_eq!(
        code(may_register(&mut db, "a@example.com", 0).await),
        Code::Denied
    );
    drop(db);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_workspace_admits_new_accounts_with_their_mapped_roles() {
    let map = [(
        "OIDC_GROUP_ROLE_MAP",
        r#"{"eng": ["Engineering"], "x": "New"}"#,
    )];
    let Some(server) = claimed(&map).await else {
        return;
    };
    // Invite-only, as every new workspace is.
    sign_up(&server, "early", &["eng"]).await.unwrap();
    assert_eq!(
        code(may(&server, "early", Permission::ViewChannel, &Scope::Workspace).await),
        Code::Denied
    );
    let open = UpdateSettings {
        invite_only: Some(false),
        signup_enabled: None,
        allowed_email_domains: None,
        voice_enabled: None,
        video_enabled: None,
        screen_share_enabled: None,
        max_call_participants: None,
        audit_days: None,
    };
    run(&server, "owner", &open).await.unwrap();
    sign_up(&server, "late", &["eng", "x", "unknown"])
        .await
        .unwrap();
    may(&server, "late", Permission::SendMessages, &Scope::Workspace)
        .await
        .unwrap();
    // The mapping made both roles. They are at the bottom and grant nothing.
    let roles: Vec<(String, i64)> = sqlx::query_as(
        "SELECT r.name, r.permissions FROM member_roles m JOIN roles r ON r.id = m.role_id
         WHERE m.user_id = 'late' ORDER BY r.name",
    )
    .fetch_all(server.state.pool())
    .await
    .unwrap();
    assert_eq!(
        roles,
        [(String::from("Engineering"), 0), (String::from("New"), 0)]
    );
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_owner_stays_even_when_all_leave_at_once() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    join(&server, "second").await;
    sqlx::query("UPDATE members SET owner = true")
        .execute(server.state.pool())
        .await
        .unwrap();
    // What identity does: end the membership, then disable the account.
    let delete = async |name: &str, fail: bool| -> Result<()> {
        let mut ctx = begin(&server).await;
        account_deleted(&mut ctx, &id(name)).await?;
        if fail {
            return Err(Error::conflict("The deletion failed later."));
        }
        sqlx::query("UPDATE users SET disabled_at = 1 WHERE id = $1")
            .bind(name)
            .execute(ctx.db())
            .await?;
        ctx.commit().await
    };
    // An interrupted deletion changes nothing.
    assert!(delete("second", true).await.is_err());
    let (one, two) = tokio::join!(delete("owner", false), delete("second", false));
    assert_ne!(one.is_ok(), two.is_ok());
    let left = if one.is_ok() { "second" } else { "owner" };
    let mut db = server.state.pool().acquire().await.unwrap();
    require_owner(&mut db, &id(left), server.now())
        .await
        .unwrap();
    assert_eq!(code(delete(left, false).await), Code::Conflict);
    // An owner whose account no longer works doesn't count.
    join(&server, "ghost").await;
    sqlx::query("UPDATE members SET owner = true WHERE user_id = 'ghost'")
        .execute(server.state.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE users SET disabled_at = 1 WHERE id = 'ghost'")
        .execute(server.state.pool())
        .await
        .unwrap();
    assert_eq!(code(delete(left, false).await), Code::Conflict);
    drop(db);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn require_tells_hidden_from_forbidden() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    for name in ["mira", "theo"] {
        join(&server, name).await;
    }
    server.sign_in("stranger").await;
    let open = Scope::Channel(run(&server, "owner", &channel("open")).await.unwrap());
    let private = CreateChannel {
        private: true,
        members: vec![id("mira")],
        ..channel("private")
    };
    let private_id = run(&server, "owner", &private).await.unwrap();
    let private = Scope::Channel(private_id.clone());
    let missing = Scope::Channel(id("missing"));
    let gone = Scope::Category(id("missing"));
    use Permission::{ManageChannels, SendMessages, ViewChannel};
    for (user, permission, scope, expected) in [
        ("mira", SendMessages, &open, None),
        ("mira", SendMessages, &private, None),
        ("mira", ManageChannels, &open, Some(Code::Denied)),
        ("mira", ManageChannels, &private, Some(Code::Denied)),
        (
            "mira",
            ManageChannels,
            &Scope::Workspace,
            Some(Code::Denied),
        ),
        ("theo", ViewChannel, &private, Some(Code::NotFound)),
        ("theo", ManageChannels, &private, Some(Code::NotFound)),
        ("theo", ViewChannel, &missing, Some(Code::NotFound)),
        ("theo", ViewChannel, &gone, Some(Code::NotFound)),
        ("stranger", ViewChannel, &open, Some(Code::NotFound)),
        (
            "stranger",
            ViewChannel,
            &Scope::Workspace,
            Some(Code::Denied),
        ),
        ("nobody", ViewChannel, &open, Some(Code::NotFound)),
    ] {
        let result = may(&server, user, permission, scope).await;
        let found = result.err().map(|e| e.code());
        assert_eq!(found, expected, "{user} {permission:?} {scope:?}");
    }
    // Even an owner sees a private channel only as one of its people.
    let without = SetPrivate {
        channel: private_id,
        private: true,
        members: vec![id("theo")],
    };
    run(&server, "owner", &without).await.unwrap();
    sqlx::query("DELETE FROM channel_members WHERE user_id = 'owner'")
        .execute(server.state.pool())
        .await
        .unwrap();
    assert_eq!(
        code(may(&server, "owner", ViewChannel, &private).await),
        Code::NotFound
    );
    assert_eq!(
        code(may(&server, "mira", ViewChannel, &private).await),
        Code::NotFound
    );
    may(&server, "theo", ViewChannel, &private).await.unwrap();

    // A timeout leaves reading, and ends by itself.
    sqlx::query("UPDATE members SET timeout_until = $1 WHERE user_id = 'mira'")
        .bind(server.now() + 1000)
        .execute(server.state.pool())
        .await
        .unwrap();
    may(&server, "mira", ViewChannel, &open).await.unwrap();
    assert_eq!(
        code(may(&server, "mira", SendMessages, &open).await),
        Code::Denied
    );
    server.advance(1000);
    may(&server, "mira", SendMessages, &open).await.unwrap();
    // An archived channel takes nothing new, and can be read and managed.
    sqlx::query("UPDATE channels SET archived = true")
        .execute(server.state.pool())
        .await
        .unwrap();
    may(&server, "mira", ViewChannel, &open).await.unwrap();
    assert_eq!(
        code(may(&server, "owner", SendMessages, &open).await),
        Code::Denied
    );
    may(&server, "owner", ManageChannels, &open).await.unwrap();
    server.close().await;
}

fn typed(code: &str) -> CreateInvite {
    CreateInvite {
        kind: InviteKind::Code,
        code: code.into(),
        max_uses: Some(0),
        expires: Default::default(),
        email: None,
        note: None,
    }
}

fn redeem(code: &str) -> RedeemInvite {
    RedeemInvite { code: code.into() }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stored_code_is_keyed_also_after_an_import() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    // Nobody has made an invite, so there is no secret yet either.
    let refused = run(&server, "a", &redeem("welcome-team")).await;
    assert_eq!(code(refused), Code::NotFound);
    // Two processes that need it first agree on one.
    let make = async || {
        let mut ctx = begin(&server).await;
        let state = ctx.state.clone();
        let key = CodeKey::load_or_make(state.keys(), ctx.db()).await.unwrap();
        ctx.commit().await.unwrap();
        key
    };
    let (key, same) = tokio::join!(make(), make());
    let plain = codes::digest("welcome-team");
    assert_eq!(key.mac(&plain), same.mac(&plain));

    run(&server, "owner", &typed("welcome-team")).await.unwrap();
    let stored: Vec<u8> = sqlx::query_scalar("SELECT code_mac FROM invites")
        .fetch_one(server.state.pool())
        .await
        .unwrap();
    assert_ne!(stored, plain);
    assert_eq!(stored, key.mac(&plain));
    for wrong in ["welcome-teams", "welcome"] {
        let refused = run(&server, "b", &redeem(wrong)).await;
        assert_eq!(code(refused), Code::NotFound, "{wrong}");
    }
    assert!(run(&server, "a", &redeem("Welcome Team")).await.unwrap());

    // What 1.x stored for `aulora2026`. The importer has only this.
    let old = "f1ada2b452077c563ec4bf170188b58691b556c1629980694e6c850bf9beffba";
    let old: Vec<u8> = sqlx::query_scalar("SELECT decode($1, 'hex')")
        .bind(old)
        .fetch_one(server.state.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO invites (id, kind, code_mac, hint, created_by, created_at, max_uses)
         VALUES ('old', 'code', $1, '2026', 'owner', 1, 0)",
    )
    .bind(key.mac(&old))
    .execute(server.state.pool())
    .await
    .unwrap();
    assert!(run(&server, "b", &redeem("aulora-2026")).await.unwrap());
    server.close().await;
}

/// The one row of `invite_secret`, for a sweep to the active key.
struct Sweep(sqlx::PgPool);

impl ResealStore for Sweep {
    async fn cursor(&self, _: &str) -> std::result::Result<Option<String>, StoreError> {
        Ok(None)
    }
    async fn page(
        &self,
        after: Option<&str>,
        _: usize,
    ) -> std::result::Result<Vec<SealedRow>, StoreError> {
        if after.is_some() {
            return Ok(vec![]);
        }
        let sealed = sqlx::query_scalar("SELECT sealed FROM invite_secret")
            .fetch_one(&self.0)
            .await?;
        Ok(vec![SealedRow {
            id: "secret".into(),
            context: codes::context(),
            sealed,
        }])
    }
    async fn replace(
        &self,
        _: &str,
        old: &str,
        new: &str,
    ) -> std::result::Result<bool, StoreError> {
        let done = sqlx::query("UPDATE invite_secret SET sealed = $2 WHERE sealed = $1")
            .bind(old)
            .bind(new)
            .execute(&self.0)
            .await?;
        Ok(done.rows_affected() == 1)
    }
    async fn save_cursor(&self, _: &str, _: &str) -> std::result::Result<(), StoreError> {
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invite_outlives_the_key_that_was_active_when_it_was_made() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    let first = &server.state;
    run(&server, "owner", &typed("before-it")).await.unwrap();
    assert!(run(&server, "a", &redeem("before-it")).await.unwrap());
    let sealed = async || -> String {
        sqlx::query_scalar("SELECT sealed FROM invite_secret")
            .fetch_one(first.pool())
            .await
            .unwrap()
    };
    let before = sealed().await;
    assert!(before.starts_with("aulora-sse-v1.1."));

    // The operator moves to another key. This process goes on, and a second
    // one starts with the new settings.
    let next = STANDARD.encode([1; 32]);
    let retired = format!(r#"{{"1":{{"AULORA_ENCRYPTION_KEY":"{}"}}}}"#, support::KEY);
    let rotated = first
        .env()
        .with("AULORA_ENCRYPTION_KEY", &next)
        .with("AULORA_ENCRYPTION_KEY_VERSION", "2");
    let both = rotated.with("AULORA_RETIRED_KEYS", &retired);
    crate::keys::rotate_to(first, &both).await.unwrap();
    let restart = async |env: Env| {
        let settings = Settings {
            env,
            ..first.settings().clone()
        };
        let started = crate::start(first.pool().clone(), settings, modules()).await;
        started.unwrap().1
    };
    let second = restart(both).await;
    run_on(&second, &server, "owner", &typed("after-it"))
        .await
        .unwrap();
    // A member uses nothing up, so `false` means that the code was found.
    let finds = async |state: &State| {
        for known in ["before-it", "after-it"] {
            let found = run_on(state, &server, "a", &redeem(known)).await;
            assert!(!found.unwrap(), "{known}");
        }
        let wrong = run_on(state, &server, "a", &redeem("neither")).await;
        assert_eq!(code(wrong), Code::NotFound);
        // So that the limit on guesses stays out of this.
        server.advance(60 * 60 * 1000);
    };
    finds(first).await;
    finds(&second).await;
    assert_eq!(sealed().await, before);

    // Without the old key nobody is told that a code is wrong, and the secret
    // isn't replaced, because every invite depends on it.
    let forgetful = restart(rotated).await;
    let unsure = run_on(&forgetful, &server, "a", &redeem("before-it")).await;
    assert_eq!(code(unsure), Code::Unavailable);
    let unsure = run_on(&forgetful, &server, "owner", &typed("lost-it")).await;
    assert_eq!(code(unsure), Code::Unavailable);
    assert_eq!(sealed().await, before);

    // Sealed again under the new key, it needs the old one no more.
    let report = reseal(second.keys(), &Sweep(first.pool().clone()), 10)
        .await
        .unwrap();
    assert_eq!(report.resealed, 1);
    assert!(sealed().await.starts_with("aulora-sse-v1.2."));
    for state in [first, &second, &forgetful] {
        finds(state).await;
    }
    server.close().await;
}

/// Identity holds the account's row while it calls this, so it must not wait
/// for a policy change that waits for that row.
#[tokio::test(flavor = "multi_thread")]
async fn an_address_changes_beside_a_policy_change() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    let mut policy = begin(&server).await;
    change(policy.db()).await.unwrap();
    let mut ctx = begin(&server).await;
    let owner = id("owner");
    let changing = email_changed(&mut ctx, &owner, "new@example.com", true);
    tokio::time::timeout(Duration::from_secs(5), changing)
        .await
        .expect("an address waited for the policy lock")
        .unwrap();
    ctx.commit().await.unwrap();
    drop(policy);
    server.close().await;
}

/// One slow command, a ban that has to wait for it, and new commands behind.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_change_keeps_answers_true_and_lets_commands_pass() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    join(&server, "mira").await;
    let scope = Scope::Workspace;
    let mut slow = begin(&server).await;
    let now = slow.now;
    let send = Permission::SendMessages;
    require(slow.db(), &id("mira"), send, &scope, now)
        .await
        .unwrap();
    let ban = BanUser {
        user: id("mira"),
        reason: None,
        duration_ms: None,
    };
    let (caller, _) = server.sign_in("owner").await;
    let state = server.state.clone();
    let banning =
        tokio::spawn(async move { execute(&state, &caller, &call("ban", now, &ban)).await });
    let mut db = server.state.pool().acquire().await.unwrap();
    // Until the ban has really queued for the lock.
    let queued = "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE locktype = 'advisory' AND NOT granted
        AND database = (SELECT oid FROM pg_database WHERE datname = current_database()))";
    let wait = async |db: &mut sqlx::PgConnection| {
        for _ in 0..500 {
            if sqlx::query_scalar(queued)
                .fetch_one(&mut *db)
                .await
                .unwrap()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the ban never waited");
    };
    for _ in 0..5 {
        wait(&mut db).await;
        // Each turn of the ban is short. The limit leaves room for a slow
        // machine. Without turns this would wait for the slow command.
        let passing = may(&server, "mira", send, &scope);
        tokio::time::timeout(Duration::from_secs(5), passing)
            .await
            .expect("a waiting change held up a command")
            .unwrap();
    }
    // Nothing changed under the slow command, which could still rely on it.
    assert!(!banning.is_finished());
    let bans = "SELECT count(*) FROM bans";
    let count: i64 = sqlx::query_scalar(bans).fetch_one(&mut *db).await.unwrap();
    assert_eq!(count, 0);
    slow.commit().await.unwrap();
    banning.await.unwrap().unwrap();
    assert_eq!(code(may(&server, "mira", send, &scope).await), Code::Denied);
    drop(db);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_has_its_grants_and_nothing_from_everyone() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    let one = run(&server, "owner", &channel("one")).await.unwrap();
    let two = run(&server, "owner", &channel("two")).await.unwrap();
    server.sign_in("bot").await;
    let save = async |grants: &[Permission], channels: Option<&[Id]>| {
        let mut ctx = begin(&server).await;
        save_bot(&mut ctx, &id("bot"), Permissions::of(grants), channels).await?;
        ctx.commit().await
    };
    use Permission::{ManageEmoji, SendMessages, ViewChannel};
    let (first, second) = (Scope::Channel(one.clone()), Scope::Channel(two));
    save(&[], None).await.unwrap();
    assert_eq!(
        code(may(&server, "bot", ViewChannel, &first).await),
        Code::NotFound
    );
    save(&[ViewChannel], None).await.unwrap();
    may(&server, "bot", ViewChannel, &second).await.unwrap();
    assert_eq!(
        code(may(&server, "bot", SendMessages, &first).await),
        Code::Denied
    );
    // An override can take from a bot, and can't add to it.
    let overrides = SetOverrides {
        scope: first.clone(),
        overrides: vec![Override {
            target: Target::Member(id("bot")),
            allow: Permissions::of(&[SendMessages]),
            deny: Permissions::NONE,
        }],
    };
    run(&server, "owner", &overrides).await.unwrap();
    assert_eq!(
        code(may(&server, "bot", SendMessages, &first).await),
        Code::Denied
    );
    save(&[ViewChannel, SendMessages], Some(&[one]))
        .await
        .unwrap();
    may(&server, "bot", SendMessages, &first).await.unwrap();
    assert_eq!(
        code(may(&server, "bot", ViewChannel, &second).await),
        Code::NotFound
    );
    assert_eq!(code(save(&[ManageEmoji], None).await), Code::Invalid);
    let mut ctx = begin(&server).await;
    let person = save_bot(&mut ctx, &id("owner"), Permissions::NONE, None).await;
    assert_eq!(code(person), Code::Invalid);
    drop(ctx);
    let mut ctx = begin(&server).await;
    remove_bot(&mut ctx, &id("bot")).await.unwrap();
    ctx.commit().await.unwrap();
    assert_eq!(
        code(may(&server, "bot", ViewChannel, &first).await),
        Code::NotFound
    );
    server.close().await;
}

async fn snapshot<T: serde::de::DeserializeOwned>(socket: &mut Socket, stream: &str) -> T {
    socket.subscribe(stream, None).await;
    let Some(Server::Snapshot { data, .. }) = socket.next().await else {
        panic!("no snapshot of {stream}");
    };
    assert!(matches!(socket.next().await, Some(Server::Ready { .. })));
    serde_json::from_value(data).unwrap()
}

async fn next_channel(socket: &mut Socket, expected: &str) -> Channel {
    match socket.next().await {
        Some(Server::Event { kind, data, .. }) if kind == expected => {
            serde_json::from_value(data.unwrap()).unwrap()
        }
        other => panic!("no {expected} but {other:?}"),
    }
}

/// Many workspaces take `ViewChannel` from everyone and let roles open single
/// channels. As in 1.x, that hides no conversation or private channel from the
/// people in it.
#[tokio::test(flavor = "multi_thread")]
async fn without_view_channel_people_keep_what_they_are_in() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    for name in ["mira", "theo", "boss"] {
        join(&server, name).await;
    }
    use Permission::{ManageChannels, ReadHistory, SendMessages, ViewChannel};
    let sql = async |text: &str| {
        sqlx::query(text)
            .execute(server.state.pool())
            .await
            .unwrap();
    };
    let everyone = async |list: &[Permission]| {
        sqlx::query("UPDATE roles SET permissions = $1 WHERE id = 'everyone'")
            .bind(store::bits(Permissions::of(list)))
            .execute(server.state.pool())
            .await
            .unwrap();
    };
    everyone(&[ReadHistory, SendMessages]).await;
    let public = run(&server, "owner", &channel("public")).await.unwrap();
    let private = CreateChannel {
        private: true,
        members: vec![id("mira")],
        ..channel("private")
    };
    let private = run(&server, "owner", &private).await.unwrap();
    // Creating a private channel allows `ViewChannel` by name. An imported one
    // needn't have that.
    sql("DELETE FROM overrides").await;
    let direct = OpenDirect {
        users: vec![id("theo")],
        group: false,
    };
    let direct = run(&server, "mira", &direct).await.unwrap();
    let pin = PinDirect {
        channel: direct.clone(),
        pinned: true,
    };
    run(&server, "mira", &pin).await.unwrap();

    // Listing, and the live streams.
    let (_, token) = server.sign_in("mira").await;
    let mut socket = server.connect(&token).await;
    let view: WorkspaceSnapshot = snapshot(&mut socket, "workspace").await;
    let listed: Vec<_> = view.access.channels.iter().map(|c| &c.id).collect();
    assert_eq!(listed, [&private]);
    let mine: UserSnapshot = snapshot(&mut socket, "user:mira").await;
    let listed: Vec<_> = mine.directs.iter().map(|c| &c.id).collect();
    assert_eq!(listed, [&direct]);
    let rename = |name: &str| UpdateChannel {
        channel: private.clone(),
        name: Some(name.into()),
        topic: None,
    };
    run(&server, "owner", &rename("plans")).await.unwrap();
    let live = next_channel(&mut socket, "channel").await;
    assert_eq!(
        (live.id, live.name.as_deref()),
        (private.clone(), Some("plans"))
    );
    let group = OpenDirect {
        users: vec![id("mira"), id("boss")],
        group: true,
    };
    let group = run(&server, "theo", &group).await.unwrap();
    let live = next_channel(&mut socket, "direct").await;
    assert_eq!((&live.id, live.people.len()), (&group, 3));

    // Reading, search and fan-out give one answer.
    let now = server.now();
    let mut db = server.state.pool().acquire().await.unwrap();
    let people = ["owner", "mira", "theo", "boss"];
    let places = [
        (&public, vec!["owner"]),
        (&private, vec!["mira", "owner"]),
        (&direct, vec!["mira", "theo"]),
        (&group, vec!["boss", "mira", "theo"]),
    ];
    for (place, inside) in &places {
        let expected: Vec<Id> = inside.iter().map(|name| id(name)).collect();
        assert_eq!(readers_of(&mut db, place, now).await.unwrap(), expected);
        assert_eq!(viewers_of(&mut db, place, now).await.unwrap(), expected);
        let scope = Scope::Channel((*place).clone());
        for user in people {
            let is_in = inside.contains(&user);
            let readable = readable_channels(&mut db, &id(user), now).await.unwrap();
            assert_eq!(readable.contains(place), is_in, "{user} {place}");
            let read = may(&server, user, ReadHistory, &scope).await;
            assert_eq!(read.is_ok(), is_in, "{user} {place}");
            if is_in {
                may(&server, user, SendMessages, &scope).await.unwrap();
            } else {
                assert_eq!(code(read), Code::NotFound, "{user} {place}");
            }
        }
    }
    // What asks for `ViewChannel` itself, such as a download, is still refused.
    let scope = Scope::Channel(private.clone());
    assert_eq!(
        code(may(&server, "mira", ViewChannel, &scope).await),
        Code::Denied
    );

    // Without `ReadHistory` it is listed and can't be read. Nobody is sent
    // anything then, except the owner, who may do everything.
    everyone(&[SendMessages]).await;
    for (place, inside) in &places[1..] {
        let owner = inside.contains(&"owner").then(|| id("owner"));
        let readers = readers_of(&mut db, place, now).await.unwrap();
        assert_eq!(readers, Vec::from_iter(owner));
        assert_eq!(
            viewers_of(&mut db, place, now).await.unwrap().len(),
            inside.len()
        );
    }
    let mira = id("mira");
    assert_eq!(
        visible_channels(&mut db, &mira, now).await.unwrap().len(),
        3
    );
    assert!(
        readable_channels(&mut db, &mira, now)
            .await
            .unwrap()
            .is_empty()
    );

    // Managing a private channel from outside is refused, also for an owner.
    // Inside, `ManageChannels` is enough.
    everyone(&[ReadHistory, ManageChannels]).await;
    sql("DELETE FROM channel_members WHERE user_id = 'owner'").await;
    for outsider in ["owner", "boss"] {
        let result = run(&server, outsider, &rename("taken")).await;
        assert_eq!(code(result), Code::NotFound, "{outsider}");
        let add = AddChannelMember {
            channel: private.clone(),
            user: id(outsider),
        };
        assert_eq!(code(run(&server, outsider, &add).await), Code::NotFound);
    }
    run(&server, "mira", &rename("ours")).await.unwrap();
    drop(db);
    server.close().await;
}

/// The bulk answers are other queries than `require`, so they are compared
/// over random workspaces.
#[tokio::test(flavor = "multi_thread")]
async fn bulk_answers_agree_with_require() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    let mut rng = StdRng::seed_from_u64(7);
    let now = server.now();
    let mut db = server.state.pool().acquire().await.unwrap();
    let mut users = vec![id("owner")];
    for i in 0..12 {
        let user = format!("u{i}");
        server.sign_in(&user).await;
        users.push(id(&user));
    }
    let mask = |rng: &mut StdRng| {
        // Mostly about seeing, so that the answers differ.
        let bits = [0, 1, 1 << 21, 1 | (1 << 21), 1 << 22][rng.random_range(0..5)];
        bits as i64
    };
    for round in 0..15 {
        for sql in [
            "DELETE FROM bans",
            "DELETE FROM channels",
            "DELETE FROM categories",
            "DELETE FROM roles WHERE id <> 'everyone'",
            "DELETE FROM members WHERE NOT owner",
        ] {
            sqlx::query(sql).execute(&mut *db).await.unwrap();
        }
        sqlx::query("UPDATE roles SET permissions = $1")
            .bind(mask(&mut rng))
            .execute(&mut *db)
            .await
            .unwrap();
        for i in 0..3 {
            sqlx::query(
                "INSERT INTO roles (id, name, position, permissions) VALUES ($1, 'r', $2, $3)",
            )
            .bind(format!("r{i}"))
            .bind(i + 1)
            .bind(mask(&mut rng))
            .execute(&mut *db)
            .await
            .unwrap();
            sqlx::query("INSERT INTO categories VALUES ($1, 'k', $2)")
                .bind(format!("k{i}"))
                .bind(i)
                .execute(&mut *db)
                .await
                .unwrap();
        }
        let mut channels = Vec::new();
        for i in 0..6 {
            let channel = format!("c{i}");
            sqlx::query(
                "INSERT INTO channels (id, kind, category_id, private, dm_key, created_at)
                 VALUES ($1, $2, $3, $4, $5, 0)",
            )
            .bind(&channel)
            .bind(if i == 5 { "group_dm" } else { "text" })
            .bind((i < 4).then(|| format!("k{}", i % 3)))
            .bind(i % 2 == 1 && i != 5)
            .bind((i == 5).then_some("group_dm:x"))
            .execute(&mut *db)
            .await
            .unwrap();
            channels.push(id(&channel));
        }
        for user in &users[1..] {
            if rng.random_ratio(1, 8) {
                sqlx::query("INSERT INTO bans (user_id, at, expires_at) VALUES ($1, 0, $2)")
                    .bind(user.as_str())
                    .bind(now + rng.random_range(0..2))
                    .execute(&mut *db)
                    .await
                    .unwrap();
            }
            if rng.random_ratio(1, 8) {
                continue;
            }
            let bot = rng.random_ratio(1, 5).then(|| mask(&mut rng));
            let scoped = bot.is_some() && rng.random_ratio(1, 2);
            sqlx::query("INSERT INTO members (user_id, joined_at, bot_grants, bot_scoped) VALUES ($1, 0, $2, $3)")
                .bind(user.as_str())
                .bind(bot)
                .bind(scoped)
                .execute(&mut *db)
                .await
                .unwrap();
            for i in 0..3 {
                if bot.is_none() && rng.random_ratio(1, 3) {
                    sqlx::query("INSERT INTO member_roles VALUES ($1, $2)")
                        .bind(user.as_str())
                        .bind(format!("r{i}"))
                        .execute(&mut *db)
                        .await
                        .unwrap();
                }
            }
            for channel in &channels {
                if scoped && rng.random_ratio(1, 2) {
                    sqlx::query("INSERT INTO bot_channels VALUES ($1, $2)")
                        .bind(user.as_str())
                        .bind(channel.as_str())
                        .execute(&mut *db)
                        .await
                        .unwrap();
                }
            }
        }
        for channel in &channels {
            for user in &users {
                if rng.random_ratio(1, 2) {
                    sqlx::query("INSERT INTO channel_members VALUES ($1, $2, 0)")
                        .bind(channel.as_str())
                        .bind(user.as_str())
                        .execute(&mut *db)
                        .await
                        .unwrap();
                }
            }
        }
        for (column, scopes) in [("category_id", 3), ("channel_id", 5)] {
            for i in 0..scopes {
                let scope = format!("{}{i}", if scopes == 3 { "k" } else { "c" });
                for (target, name) in [
                    ("role_id", EVERYONE.to_owned()),
                    ("role_id", format!("r{}", rng.random_range(0..3))),
                    ("user_id", format!("u{}", rng.random_range(0..12))),
                ] {
                    if rng.random_ratio(1, 2) {
                        let allow = mask(&mut rng);
                        let deny = mask(&mut rng) & !allow;
                        // Both names come from the lists above.
                        sqlx::query(&format!(
                            "INSERT INTO overrides ({column}, {target}, allow, deny)
                             VALUES ($1, $2, $3, $4)"
                        ))
                        .bind(&scope)
                        .bind(name)
                        .bind(allow)
                        .bind(deny)
                        .execute(&mut *db)
                        .await
                        .unwrap();
                    }
                }
            }
        }
        let (mut viewers, mut readers) = (Vec::new(), Vec::new());
        for channel in &channels {
            viewers.push(viewers_of(&mut db, channel, now).await.unwrap());
            readers.push(readers_of(&mut db, channel, now).await.unwrap());
        }
        for user in &users {
            let visible = visible_channels(&mut db, user, now).await.unwrap();
            let readable = readable_channels(&mut db, user, now).await.unwrap();
            for (at, channel) in channels.iter().enumerate() {
                let at_all = format!("round {round} {user} {channel}");
                let scope = Scope::Channel(channel.clone());
                let one = store::look(&mut db, user, &scope, now).await.ok();
                let one = one.map(|member| member.permissions);
                let many = visible
                    .iter()
                    .find(|(id, _)| id == channel)
                    .map(|(_, p)| *p);
                assert_eq!(one, many, "{at_all}");
                assert_eq!(one.is_some(), viewers[at].contains(user), "{at_all}");
                let history = Permission::ReadHistory;
                let reads = allowed(&mut db, user, history, &scope, now).await.is_ok();
                assert_eq!(reads, readable.contains(channel), "{at_all}");
                assert_eq!(reads, readers[at].contains(user), "{at_all}");
                let told = effective(&mut db, user, &scope, now).await.unwrap();
                assert_eq!(one.is_some(), told.visible && !told.banned, "{at_all}");
                if let Some(permissions) = one {
                    assert_eq!(told.permissions, permissions, "{at_all}");
                }
            }
        }
    }
    let missing = readers_of(&mut db, &id("missing"), now).await.unwrap();
    assert!(missing.is_empty());
    drop(db);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn owners_addons_the_logo_and_the_log_answer_other_features() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    join(&server, "mira").await;
    let mut db = server.state.pool().acquire().await.unwrap();
    let now = server.now();
    require_owner(&mut db, &id("owner"), now).await.unwrap();
    assert_eq!(
        code(require_owner(&mut db, &id("mira"), now).await),
        Code::Denied
    );
    assert_eq!(
        code(require_owner(&mut db, &id("nobody"), now).await),
        Code::Denied
    );
    assert_eq!(
        code(require_addon(&mut db, Addon::Notes).await),
        Code::Denied
    );
    let on = aulora_api::access::SetAddon {
        addon: Addon::Notes,
        enabled: true,
    };
    assert_eq!(code(run(&server, "mira", &on).await), Code::Denied);
    run(&server, "owner", &on).await.unwrap();
    require_addon(&mut db, Addon::Notes).await.unwrap();
    assert_eq!(
        code(require_addon(&mut db, Addon::Kanban).await),
        Code::Denied
    );

    for (name, allowed) in [("mira", false), ("owner", true)] {
        let (caller, _) = server.sign_in(name).await;
        let mut ctx = Ctx::begin(&server.state, Some(caller)).await.unwrap();
        let done = set_logo(&mut ctx, Some(&id("file"))).await;
        assert_eq!(done.is_ok(), allowed);
        if allowed {
            ctx.commit().await.unwrap();
        }
    }
    let logo: Option<String> = sqlx::query_scalar("SELECT logo FROM workspace")
        .fetch_one(&mut *db)
        .await
        .unwrap();
    assert_eq!(logo.as_deref(), Some("file"));

    // Without a relay an invite can't be mailed, so there is none.
    let mailed = CreateInvite {
        kind: InviteKind::Email,
        code: "0123456789abcdef".repeat(3),
        max_uses: None,
        expires: Default::default(),
        email: Some("sam@example.com".into()),
        note: None,
    };
    let refused = run(&server, "owner", &mailed).await;
    assert_eq!(code(refused), Code::Conflict);
    let invites: i64 = sqlx::query_scalar("SELECT count(*) FROM invites")
        .fetch_one(&mut *db)
        .await
        .unwrap();
    assert_eq!(invites, 0);

    let mut ctx = begin(&server).await;
    audit(&mut ctx, "test.job", Some(&id("mira")), json!({"n": 1}))
        .await
        .unwrap();
    email_changed(&mut ctx, &id("mira"), " New@Example.com ", true)
        .await
        .unwrap();
    ctx.commit().await.unwrap();
    let entry: (Option<String>, String, i64) =
        sqlx::query_as("SELECT actor, target, at FROM audit_log WHERE action = 'test.job'")
            .fetch_one(&mut *db)
            .await
            .unwrap();
    assert_eq!(entry, (None, String::from("mira"), now));
    let mut ctx = begin(&server).await;
    account_deleted(&mut ctx, &id("mira")).await.unwrap();
    ctx.account_ended(&id("mira")).await.unwrap();
    ctx.commit().await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM addresses WHERE user_id = 'mira'")
        .fetch_one(&mut *db)
        .await
        .unwrap();
    assert_eq!(left, 0);
    drop(db);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn several_people_at_once_get_the_same_answers_as_one_by_one() {
    let Some(server) = claimed(&[]).await else {
        return;
    };
    let names = ["owner", "mira", "theo", "banned", "bot", "stranger"];
    for name in &names[1..4] {
        join(&server, name).await;
    }
    server.sign_in("bot").await;
    server.sign_in("stranger").await;
    let mut ctx = begin(&server).await;
    let grants = Permissions::of(&[Permission::ViewKanban]);
    save_bot(&mut ctx, &id("bot"), grants, None).await.unwrap();
    ctx.commit().await.unwrap();
    let now = server.now();
    sqlx::raw_sql(&format!(
        "INSERT INTO roles (id, name, position, permissions) VALUES ('admin', 'admin', 1, {});
         INSERT INTO member_roles VALUES ('mira', 'admin');
         UPDATE members SET timeout_until = {} WHERE user_id = 'theo';
         INSERT INTO bans (user_id, at) VALUES ('banned', 1);",
        1_i64 << 22,
        now + 1
    ))
    .execute(server.state.pool())
    .await
    .unwrap();
    let mut db = server.state.pool().acquire().await.unwrap();
    let asked: Vec<String> = names.iter().map(|name| name.to_string()).collect();
    let found = members_among(&mut db, &asked, now).await.unwrap();
    let ids: Vec<&str> = found.iter().map(|member| member.user().as_str()).collect();
    assert_eq!(ids, ["bot", "mira", "owner", "theo"]);
    for member in &found {
        let alone = effective(&mut db, member.user(), &Scope::Workspace, now).await;
        assert_eq!(member.permissions, alone.unwrap().permissions);
        for permission in [Permission::ViewKanban, Permission::CommentKanban] {
            let one = allowed(&mut db, member.user(), permission, &Scope::Workspace, now).await;
            assert_eq!(member.may(permission, now), one.is_ok(), "{member:?}");
        }
    }
    drop(db);
    server.close().await;
}
