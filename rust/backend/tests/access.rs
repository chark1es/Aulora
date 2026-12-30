//! Access control through its commands, queries and streams.
mod support;

use aulora_api::{Client, Code, Command, Id, Query, Server, access::*};
use aulora_backend::{Caller, Result, execute, modules, query, run_next};
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use std::time::Duration;
use support::{Fixture, Socket, call, server_with};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

fn ids(names: &[&str]) -> Vec<Id> {
    names.iter().map(|name| id(name)).collect()
}

fn of(list: &[Permission]) -> Permissions {
    Permissions::of(list)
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

/// `owner` owns it. `boss` holds a role with all moderation rights at 5,
/// `mod` one at 3, and `mira` and `theo` hold nothing. `stranger` has an
/// account and isn't a member.
async fn workspace() -> Option<Fixture> {
    // Mail is queued, and the network of the tests delivers nothing.
    let server = server_with(modules(), |settings| {
        settings.env = settings
            .env
            .with("RESEND_API_KEY", "synthetic")
            .with("AULORA_EMAIL_FROM", "team@example.com");
    })
    .await?;
    for name in ["owner", "boss", "mod", "mira", "theo", "stranger"] {
        server.sign_in(name).await;
    }
    let everyone = of(&[
        Permission::ViewChannel,
        Permission::SendMessages,
        Permission::ChangeOwnNickname,
    ])
    .bits();
    let staff = of(&[
        Permission::ManageRoles,
        Permission::ManageChannels,
        Permission::ManageNicknames,
        Permission::Kick,
        Permission::Ban,
        Permission::Timeout,
    ])
    .bits();
    let boss = staff | of(&[Permission::ManageWorkspace, Permission::ViewAuditLog]).bits();
    sql(
        &server,
        &format!(
            "UPDATE workspace SET id = 'w', claimed_at = 1;
             INSERT INTO roles (id, name, position, permissions) VALUES
                ('everyone', 'everyone', 0, {everyone}), ('low', 'low', 1, 0),
                ('mods', 'mods', 3, {staff}), ('bosses', 'bosses', 5, {boss});
             INSERT INTO members (user_id, owner, joined_at) VALUES
                ('owner', true, 1), ('boss', false, 2), ('mod', false, 3),
                ('mira', false, 4), ('theo', false, 5);
             INSERT INTO member_roles VALUES ('boss', 'bosses'), ('mod', 'mods');"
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

fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

fn text(name: &str) -> CreateChannel {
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

fn role(name: &str, permissions: Permissions) -> CreateRole {
    CreateRole {
        name: name.into(),
        color: None,
        permissions,
        hoisted: false,
        mentionable: false,
        position: None,
    }
}

fn link(seed: char) -> String {
    seed.to_string().repeat(48)
}

fn invite(kind: InviteKind, code: &str) -> CreateInvite {
    CreateInvite {
        kind,
        code: code.into(),
        max_uses: None,
        expires: Expiry::Week,
        email: None,
        note: None,
    }
}

fn redeem(code: &str) -> RedeemInvite {
    RedeemInvite { code: code.into() }
}

fn settings() -> UpdateSettings {
    serde_json::from_value(json!({})).unwrap()
}

async fn positions(server: &Fixture) -> Vec<(String, i32)> {
    sqlx::query_as("SELECT id, position FROM roles ORDER BY position DESC, id")
        .fetch_all(server.state.pool())
        .await
        .unwrap()
}

/// Every command and query that needs a right, sent by those without it.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_works_without_the_right_for_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let channel = run(&server, "owner", text("general")).await.unwrap();
    let category = run(&server, "owner", CreateCategory { name: "k".into() })
        .await
        .unwrap();
    let private = CreateChannel {
        private: true,
        ..text("private")
    };
    let hidden = run(&server, "owner", private).await.unwrap();
    let scope = json!({"type": "channel", "id": channel});
    let target = json!({"type": "role", "id": "everyone"});
    let commands = [
        ("access.update_workspace", json!({"name": "x"})),
        ("access.update_settings", json!({"inviteOnly": false})),
        (
            "access.set_addon",
            json!({"addon": "notes", "enabled": true}),
        ),
        ("access.promote", json!({"user": "mira"})),
        ("access.demote", json!({"user": "owner"})),
        ("access.create_role", json!({"name": "x"})),
        ("access.update_role", json!({"role": "low", "name": "x"})),
        (
            "access.set_role_permissions",
            json!({"role": "low", "permissions": "0"}),
        ),
        ("access.arrange_roles", json!({"roles": ["low"]})),
        ("access.delete_role", json!({"role": "low"})),
        ("access.assign_role", json!({"user": "theo", "role": "low"})),
        (
            "access.unassign_role",
            json!({"user": "theo", "role": "low"}),
        ),
        (
            "access.set_nickname",
            json!({"user": "theo", "nickname": "x"}),
        ),
        (
            "access.time_out",
            json!({"user": "theo", "durationMs": 1000}),
        ),
        ("access.kick", json!({"user": "theo"})),
        ("access.ban", json!({"user": "theo"})),
        ("access.unban", json!({"user": "theo"})),
        ("access.create_category", json!({"name": "x"})),
        (
            "access.rename_category",
            json!({"category": category, "name": "x"}),
        ),
        (
            "access.arrange_categories",
            json!({"categories": [category]}),
        ),
        ("access.delete_category", json!({"category": category})),
        (
            "access.set_overrides",
            json!({"scope": scope, "overrides": []}),
        ),
        (
            "access.clear_override",
            json!({"scope": scope, "target": target}),
        ),
        (
            "access.create_channel",
            json!({"kind": "text", "name": "x"}),
        ),
        (
            "access.update_channel",
            json!({"channel": channel, "name": "x"}),
        ),
        (
            "access.archive_channel",
            json!({"channel": channel, "archived": true}),
        ),
        ("access.arrange_channels", json!({"channels": [channel]})),
        (
            "access.move_channel",
            json!({"channel": channel, "category": category}),
        ),
        (
            "access.set_private",
            json!({"channel": channel, "private": true}),
        ),
        (
            "access.add_channel_member",
            json!({"channel": channel, "user": "theo"}),
        ),
        (
            "access.remove_channel_member",
            json!({"channel": channel, "user": "theo"}),
        ),
        (
            "access.block_users",
            json!({"channel": channel, "block": ["theo"], "unblock": []}),
        ),
        (
            "access.create_invite",
            json!({"kind": "link", "code": link('a')}),
        ),
        ("access.revoke_invite", json!({"invite": "x"})),
        ("access.delete_invite", json!({"invite": "x"})),
        ("access.allow_address", json!({"pattern": "@example.com"})),
        ("access.disallow_address", json!({"entry": "x"})),
    ];
    let queries = [
        ("access.settings", json!({})),
        (
            "access.explain",
            json!({"user": "theo", "scope": {"type": "workspace"}}),
        ),
        ("access.overrides", json!({"scope": scope})),
        ("access.bans", json!({"before": null})),
        ("access.audit", json!({})),
        ("access.invites", json!({"before": null})),
        ("access.allowlist", json!({})),
    ];
    // Whoever can't see a channel isn't told that it exists.
    let hidden_from = [
        ("access.join_channel", json!({"channel": hidden})),
        ("access.leave_channel", json!({"channel": hidden})),
        (
            "access.hide_channel",
            json!({"channel": hidden, "hidden": true}),
        ),
        (
            "access.pin_direct",
            json!({"channel": hidden, "pinned": true}),
        ),
        (
            "access.update_channel",
            json!({"channel": hidden, "name": "x"}),
        ),
        (
            "access.add_channel_member",
            json!({"channel": hidden, "user": "mira"}),
        ),
    ];
    let state = &server.state;
    let (mira, _) = server.sign_in("mira").await;
    let (stranger, _) = server.sign_in("stranger").await;
    let send = async |caller: &Caller, name: &str, args: &Value| {
        let call = aulora_api::Call {
            op: id("op"),
            epoch: server.now(),
            name: name.into(),
            args: args.clone(),
        };
        code(execute(state, caller, &call).await)
    };
    for (name, args) in &commands {
        assert_eq!(send(&mira, name, args).await, Code::Denied, "{name}");
        let outside = send(&stranger, name, args).await;
        assert!(
            matches!(outside, Code::Denied | Code::NotFound),
            "{name} {outside:?}"
        );
    }
    for (name, args) in &queries {
        assert_eq!(
            code(query(state, &mira, name, args.clone()).await),
            Code::Denied,
            "{name}"
        );
        let outside = code(query(state, &stranger, name, args.clone()).await);
        assert!(
            matches!(outside, Code::Denied | Code::NotFound),
            "{name} {outside:?}"
        );
    }
    for (name, args) in &hidden_from {
        assert_eq!(send(&mira, name, args).await, Code::NotFound, "{name}");
        assert_eq!(send(&stranger, name, args).await, Code::NotFound, "{name}");
    }
    for name in [
        "access.channel",
        "access.channel_members",
        "access.readers",
        "access.staying",
    ] {
        let args = json!({"channel": hidden, "before": null});
        let args = if name == "access.channel_members" {
            args
        } else {
            json!({"channel": hidden})
        };
        assert_eq!(
            code(query(state, &mira, name, args).await),
            Code::NotFound,
            "{name}"
        );
    }
    let channels = json!({"after": null});
    for (name, args) in [
        ("access.members", channels.clone()),
        ("access.members_by_id", json!({"users": ["mira"]})),
        ("access.channels", channels),
        ("access.directs", json!({"before": null})),
        ("access.preferences", json!({"after": null})),
    ] {
        assert_eq!(
            code(query(state, &stranger, name, args).await),
            Code::Denied,
            "{name}"
        );
    }
    // Nothing of all this left a trace.
    assert_eq!(count(&server, "SELECT count(*) FROM audit_log").await, 3);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_reaches_above_their_own_role() {
    let Some(server) = workspace().await else {
        return;
    };
    // Roles at or above one's own.
    let rename = |role: &str| UpdateRole {
        role: id(role),
        name: Some("new".into()),
        color: Some("#ABC".into()),
        hoisted: None,
        mentionable: None,
        before_name: None,
        before_color: None,
    };
    for above in ["mods", "bosses"] {
        assert_eq!(code(run(&server, "mod", rename(above)).await), Code::Denied);
        let delete = DeleteRole { role: id(above) };
        assert_eq!(code(run(&server, "mod", delete).await), Code::Denied);
        let assign = AssignRole {
            user: id("mira"),
            role: id(above),
        };
        assert_eq!(code(run(&server, "mod", assign).await), Code::Denied);
    }
    run(&server, "mod", rename("low")).await.unwrap();
    // Permissions that one doesn't have, retired ones and unknown ones.
    let audit = of(&[Permission::ViewAuditLog]);
    assert_eq!(
        code(run(&server, "mod", role("x", audit)).await),
        Code::Denied
    );
    let set = |role: &str, permissions| SetRolePermissions {
        role: id(role),
        permissions,
        before: None,
    };
    assert_eq!(
        code(run(&server, "mod", set("low", audit)).await),
        Code::Denied
    );
    let administrator = of(&[Permission::Administrator]);
    assert_eq!(
        code(run(&server, "boss", set("low", administrator)).await),
        Code::Denied
    );
    for bits in [Permissions::RETIRED, Permissions::from_bits(1 << 60)] {
        assert_eq!(
            code(run(&server, "owner", role("x", bits)).await),
            Code::Invalid
        );
    }
    // Only an owner changes everyone's baseline, and nobody deletes it.
    assert_eq!(
        code(run(&server, "boss", set("everyone", Permissions::NONE)).await),
        Code::Denied
    );
    let everyone = DeleteRole {
        role: id("everyone"),
    };
    assert_eq!(code(run(&server, "owner", everyone).await), Code::Invalid);
    // A lower role keeps what a higher one gave it, also a retired bit.
    let retired = of(&[Permission::EmbedLinks, Permission::ViewAuditLog]).bits();
    sql(
        &server,
        &format!("UPDATE roles SET permissions = {retired} WHERE id = 'low'"),
    )
    .await;
    let kept = Permissions::from_bits(retired).with(of(&[Permission::Kick]));
    run(&server, "mod", set("low", kept)).await.unwrap();
    // People at or above one's own role, owners and oneself.
    for target in ["owner", "boss", "mod"] {
        let time_out = TimeOut {
            user: id(target),
            duration_ms: Some(1000),
        };
        assert_eq!(
            code(run(&server, "mod", time_out).await),
            Code::Denied,
            "{target}"
        );
        let kick = Kick { user: id(target) };
        assert_eq!(
            code(run(&server, "mod", kick).await),
            Code::Denied,
            "{target}"
        );
        let ban = BanUser {
            user: id(target),
            reason: None,
            duration_ms: None,
        };
        assert_eq!(
            code(run(&server, "mod", ban).await),
            Code::Denied,
            "{target}"
        );
        if target != "mod" {
            let nickname = SetNickname {
                user: id(target),
                nickname: Some("x".into()),
                before: None,
            };
            assert_eq!(code(run(&server, "mod", nickname).await), Code::Denied);
        }
    }
    let own = SetNickname {
        user: id("mira"),
        nickname: Some("  Mira  ".into()),
        before: None,
    };
    run(&server, "mira", own).await.unwrap();
    let found = MembersById {
        users: ids(&["mira", "stranger"]),
    };
    let found = ask(&server, "theo", found).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].nickname.as_deref(), Some("Mira"));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn roles_keep_their_order_and_leave_cleanly() {
    let Some(server) = workspace().await else {
        return;
    };
    let new = run(&server, "mod", role("new", Permissions::NONE))
        .await
        .unwrap();
    let expected = |list: &[(&str, i32)]| -> Vec<(String, i32)> {
        list.iter().map(|(id, at)| (id.to_string(), *at)).collect()
    };
    // Just below its maker, whose own role moved up with all above.
    let new = new.to_string();
    let new = new.as_str();
    let order = [
        ("bosses", 6),
        ("mods", 4),
        (new, 3),
        ("low", 1),
        ("everyone", 0),
    ];
    assert_eq!(positions(&server).await, expected(&order));
    let arrange = |roles: &[&str]| ArrangeRoles {
        roles: ids(roles),
        before: None,
    };
    for (names, refused) in [
        (vec!["low"], Code::Conflict),
        (vec!["low", new, "mods"], Code::Conflict),
        (vec!["low", new, "everyone"], Code::Conflict),
        (vec!["low", "low"], Code::Invalid),
        (vec![], Code::Invalid),
    ] {
        assert_eq!(
            code(run(&server, "mod", arrange(&names)).await),
            refused,
            "{names:?}"
        );
    }
    run(&server, "mod", arrange(&["low", new])).await.unwrap();
    let order = [
        ("bosses", 6),
        ("mods", 4),
        ("low", 2),
        (new, 1),
        ("everyone", 0),
    ];
    assert_eq!(positions(&server).await, expected(&order));
    // Without room below, everything above moves up together.
    sql(&server, "UPDATE roles SET position = 1 WHERE id = 'low'; UPDATE roles SET position = 2 WHERE id = 'mods'").await;
    run(&server, "mod", arrange(&[new, "low"])).await.unwrap();
    let order = [
        ("bosses", 7),
        ("mods", 3),
        (new, 2),
        ("low", 1),
        ("everyone", 0),
    ];
    assert_eq!(positions(&server).await, expected(&order));
    // The owner places a role exactly.
    let placed = CreateRole {
        position: Some(1),
        ..role("placed", Permissions::ALL.without(Permissions::RETIRED))
    };
    let placed = run(&server, "owner", placed).await.unwrap();
    assert_eq!(positions(&server).await[4], (placed.to_string(), 1));

    // A deleted role takes its holders' rights and its overrides with it.
    let channel = run(&server, "owner", text("general")).await.unwrap();
    sql(
        &server,
        &format!(
            "INSERT INTO member_roles VALUES ('mira', 'low');
             INSERT INTO overrides VALUES (NULL, '{channel}', 'low', NULL, 8, 0)"
        ),
    )
    .await;
    let delete = DeleteRole { role: id("low") };
    run(&server, "owner", delete).await.unwrap();
    let left = "SELECT (SELECT count(*) FROM overrides) + (SELECT count(*) FROM member_roles)";
    assert_eq!(count(&server, left).await, 2);
    server.close().await;
}

/// Both have looked at the same list before.
#[tokio::test(flavor = "multi_thread")]
async fn two_managers_at_once_let_nobody_back_in() {
    let Some(server) = workspace().await else {
        return;
    };
    let channel = run(&server, "mod", text("general")).await.unwrap();
    let change = |block: &[&str], unblock: &[&str]| BlockUsers {
        channel: channel.clone(),
        block: ids(block),
        unblock: ids(unblock),
    };
    let out = async || {
        let scope = Scope::Channel(channel.clone());
        let all = ask(&server, "mod", GetOverrides { scope }).await.unwrap();
        let out = all.into_iter().filter_map(|one| match one.target {
            Target::Member(user) if one.deny.has(Permission::ViewChannel) => Some(user),
            _ => None,
        });
        let mut out: Vec<Id> = out.collect();
        out.sort();
        out
    };
    let (one, other) = tokio::join!(
        run(&server, "mod", change(&["mira"], &[])),
        run(&server, "owner", change(&["theo"], &[])),
    );
    one.unwrap();
    other.unwrap();
    assert_eq!(out().await, ids(&["mira", "theo"]));
    let (one, other) = tokio::join!(
        run(&server, "mod", change(&["boss2"], &["mira"])),
        run(&server, "owner", change(&[], &["mira"])),
    );
    // Somebody who isn't there changes nothing else, and both may want the same.
    assert_eq!(code(one), Code::NotFound);
    other.unwrap();
    assert_eq!(out().await, ids(&["theo"]));
    let both = run(&server, "mod", change(&["theo"], &["theo"])).await;
    assert_eq!(code(both), Code::Invalid);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_managers_at_once_do_not_undo_each_others_order_of_roles() {
    let Some(server) = workspace().await else {
        return;
    };
    for name in ["one", "two", "three"] {
        let new = role(name, Permissions::NONE);
        run(&server, "owner", new).await.unwrap();
    }
    let before = positions(&server).await.into_iter().map(|(role, _)| role);
    let before: Vec<Id> = before
        .filter(|role| role != EVERYONE)
        .map(|role| id(&role))
        .collect();
    let raise = |at: usize| {
        let mut roles = before.clone();
        roles.swap(at, at - 1);
        ArrangeRoles {
            roles,
            before: Some(before.clone()),
        }
    };
    let last = before.len() - 1;
    let (one, other) = tokio::join!(
        run(&server, "owner", raise(1)),
        run(&server, "owner", raise(last)),
    );
    // One of them has to look again.
    let refused = match (one, other) {
        (Ok(()), refused) | (refused, Ok(())) => refused,
        both => panic!("{both:?}"),
    };
    assert_eq!(code(refused), Code::Conflict);
    server.close().await;
}

/// Muting someone is a new power. Nobody gets it by upgrading.
#[tokio::test(flavor = "multi_thread")]
async fn moderator_mute_counts_only_when_granted_by_name() {
    let Some(server) = workspace().await else {
        return;
    };
    let rights = async |user: &'static str| {
        let me = Explain {
            user: None,
            scope: Scope::Workspace,
        };
        ask(&server, user, me).await.unwrap()
    };
    let owner = rights("owner").await;
    assert!(owner.permissions.has(Permission::Administrator));
    assert!(owner.permissions.ends_calls());
    assert!(!owner.permissions.has(Permission::ModerateAudio));
    // An owner can hand it out, also to themselves.
    let mute = role("mute", of(&[Permission::ModerateAudio]));
    let mute = run(&server, "owner", mute).await.unwrap();
    let assign = |user: &str| AssignRole {
        user: id(user),
        role: mute.clone(),
    };
    let (own, other) = tokio::join!(
        run(&server, "owner", assign("owner")),
        run(&server, "owner", assign("mira"))
    );
    own.unwrap();
    other.unwrap();
    for user in ["owner", "mira"] {
        let rights = rights(user).await;
        assert!(rights.permissions.has(Permission::ModerateAudio));
        let decision = &rights.decisions[Permission::ModerateAudio as usize];
        assert_eq!(decision.by, Source::Role { role: mute.clone() });
    }
    let mira = rights("mira").await;
    assert!(!mira.permissions.ends_calls());
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn overrides_hand_out_only_what_their_author_has() {
    let Some(server) = workspace().await else {
        return;
    };
    let channel = run(&server, "owner", text("general")).await.unwrap();
    let category = CreateCategory { name: "k".into() };
    let category = run(&server, "owner", category).await.unwrap();
    let entry = |target, allow, deny| Override {
        target,
        allow,
        deny,
    };
    let role = |name: &str| Target::Role(id(name));
    let none = Permissions::NONE;
    let send = of(&[Permission::SendMessages]);
    let administrator = of(&[Permission::Administrator]);
    let set = |scope: &Scope, overrides: &[Override]| SetOverrides {
        scope: scope.clone(),
        overrides: overrides.to_vec(),
        before: None,
    };
    // 1.x let a category hand out anything, and a new channel too.
    for scope in [
        Scope::Category(category.clone()),
        Scope::Channel(channel.clone()),
    ] {
        for (list, refused) in [
            (
                vec![entry(Target::Member(id("mod")), administrator, none)],
                Code::Denied,
            ),
            (
                vec![entry(role("everyone"), administrator, none)],
                Code::Denied,
            ),
            (vec![entry(role("mods"), none, send)], Code::Denied),
            (vec![entry(role("bosses"), none, send)], Code::Denied),
            (vec![entry(role("missing"), none, send)], Code::NotFound),
            (
                vec![entry(Target::Member(id("missing")), none, send)],
                Code::NotFound,
            ),
            (vec![entry(role("low"), send, send)], Code::Invalid),
            (
                vec![entry(role("low"), none, Permissions::RETIRED)],
                Code::Invalid,
            ),
            (
                vec![
                    entry(role("low"), send, none),
                    entry(role("low"), none, send),
                ],
                Code::Invalid,
            ),
        ] {
            let result = run(&server, "mod", set(&scope, &list)).await;
            assert_eq!(code(result), refused, "{scope:?} {list:?}");
        }
    }
    let sneaky = CreateChannel {
        overrides: vec![entry(Target::Member(id("mod")), administrator, none)],
        ..text("sneaky")
    };
    assert_eq!(code(run(&server, "mod", sneaky).await), Code::Denied);
    let workspace = set(&Scope::Workspace, &[]);
    assert_eq!(code(run(&server, "owner", workspace).await), Code::Invalid);

    // What an owner set stays while a moderator changes something else.
    let scope = Scope::Channel(channel.clone());
    let high = entry(role("bosses"), administrator, none);
    run(&server, "owner", set(&scope, std::slice::from_ref(&high)))
        .await
        .unwrap();
    let low = entry(role("everyone"), none, send);
    run(&server, "mod", set(&scope, &[high.clone(), low.clone()]))
        .await
        .unwrap();
    let clear = ClearOverride {
        scope: scope.clone(),
        target: role("bosses"),
    };
    assert_eq!(code(run(&server, "mod", clear).await), Code::Denied);
    let stored = GetOverrides {
        scope: scope.clone(),
    };
    let mut stored = ask(&server, "mod", stored).await.unwrap();
    stored.sort_by_key(|entry| entry.allow.bits());
    assert_eq!(stored, [low, high]);
    // And the member learns what decided.
    let why = Explain {
        user: None,
        scope: scope.clone(),
    };
    let why = ask(&server, "mira", why).await.unwrap();
    let decision = &why.decisions[Permission::SendMessages as usize];
    assert!(!decision.allowed);
    let target = role("everyone");
    assert_eq!(decision.by, Source::Override { scope, target });
    server.close().await;
}

/// Otherwise a denial that names a moderator would hold only until they lift it.
#[tokio::test(flavor = "multi_thread")]
async fn overrides_for_people_follow_their_ranks() {
    let Some(server) = workspace().await else {
        return;
    };
    let channel = run(&server, "owner", text("general")).await.unwrap();
    let scope = Scope::Channel(channel.clone());
    let quiet = |name: &str| Override {
        target: Target::Member(id(name)),
        allow: Permissions::NONE,
        deny: of(&[Permission::SendMessages]),
    };
    let set = |overrides: &[Override]| SetOverrides {
        scope: scope.clone(),
        overrides: overrides.to_vec(),
        before: None,
    };
    let lift = |name: &str| ClearOverride {
        scope: scope.clone(),
        target: Target::Member(id(name)),
    };
    let block = |names: &[&str]| BlockUsers {
        channel: channel.clone(),
        block: ids(names),
        unblock: vec![],
    };
    let own = [quiet("mod"), quiet("boss")];
    run(&server, "owner", set(&own)).await.unwrap();

    // Neither their own nor one above them, and in no way: lifted, turned around, or a new one.
    for name in ["mod", "boss"] {
        assert_eq!(code(run(&server, "mod", lift(name)).await), Code::Denied);
    }
    let mut turned = own.to_vec();
    turned[0].allow = turned[0].deny;
    turned[0].deny = Permissions::NONE;
    assert_eq!(code(run(&server, "mod", set(&turned)).await), Code::Denied);
    for name in ["mod", "boss", "owner"] {
        let kept_out = run(&server, "mod", block(&[name])).await;
        assert_eq!(code(kept_out), Code::Denied, "{name}");
    }
    let mut loud = quiet("mod");
    loud.allow = std::mem::replace(&mut loud.deny, Permissions::NONE);
    let new = CreateChannel {
        overrides: vec![loud],
        ..text("own")
    };
    assert_eq!(code(run(&server, "mod", new).await), Code::Denied);

    // What is there stays while they change something for people below them.
    let more = [own[0].clone(), own[1].clone(), quiet("mira")];
    run(&server, "mod", set(&more)).await.unwrap();
    // Whoever is above them can lift it, and an owner makes exceptions also for themselves.
    assert_eq!(code(run(&server, "boss", lift("boss")).await), Code::Denied);
    run(&server, "boss", lift("mod")).await.unwrap();
    run(&server, "owner", set(&[quiet("owner")])).await.unwrap();
    server.close().await;
}

/// 1.x let someone put more into a category than they held themselves. What an
/// import brings along stays in force, and isn't judged until it changes.
#[tokio::test(flavor = "multi_thread")]
async fn imported_category_overrides_keep_their_effect() {
    let Some(server) = workspace().await else {
        return;
    };
    let excess = of(&[Permission::Administrator, Permission::EmbedLinks]);
    let manage = of(&[Permission::ManageMessages]);
    sql(
        &server,
        &format!(
            "INSERT INTO categories VALUES ('k', 'k', 0);
             INSERT INTO channels (id, kind, category_id, created_at) VALUES ('c', 'text', 'k', 0);
             INSERT INTO member_roles VALUES ('mira', 'low');
             INSERT INTO overrides VALUES ('k', NULL, 'low', NULL, {}, 0),
                ('k', NULL, NULL, 'theo', {}, 0);",
            excess.bits(),
            manage.bits()
        ),
    )
    .await;
    let category = Scope::Category(id("k"));
    let rights = async |user: &'static str| {
        let scope = Scope::Channel(id("c"));
        let mine = Explain { user: None, scope };
        ask(&server, user, mine).await.unwrap().permissions
    };
    assert!(rights("mira").await.has(Permission::Ban));
    assert!(rights("theo").await.has(Permission::ManageMessages));

    // A moderator without these rights saves the list with one entry more.
    let list = GetOverrides {
        scope: category.clone(),
    };
    let mut list = ask(&server, "mod", list).await.unwrap();
    assert_eq!(list.len(), 2);
    let set = |overrides: &[Override]| SetOverrides {
        scope: category.clone(),
        overrides: overrides.to_vec(),
        before: None,
    };
    list.push(Override {
        target: Target::Member(id("mira")),
        allow: of(&[Permission::SendMessages]),
        deny: Permissions::NONE,
    });
    run(&server, "mod", set(&list)).await.unwrap();
    let mira = rights("mira").await;
    assert!(mira.contains(Permission::Administrator) && mira.contains(Permission::EmbedLinks));
    assert!(rights("theo").await.has(Permission::ManageMessages));

    // They can take it away, and can't give it to anyone or put it back.
    let mut more = list.clone();
    more[2].allow = excess;
    assert!(run(&server, "mod", set(&more)).await.is_err());
    let clear = ClearOverride {
        scope: category.clone(),
        target: Target::Role(id("low")),
    };
    run(&server, "mod", clear).await.unwrap();
    assert!(!rights("mira").await.has(Permission::Ban));
    assert!(run(&server, "mod", set(&list)).await.is_err());
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_managers_do_not_undo_each_other() {
    let Some(server) = workspace().await else {
        return;
    };
    let (speak, pin) = (Permission::Speak, Permission::PinMessages);
    // One takes a right away. The other one's old list would give it back.
    let allow = |list: &[Permission], before: &[Permission]| SetRolePermissions {
        role: id("low"),
        permissions: of(list),
        before: Some(of(before)),
    };
    run(&server, "owner", allow(&[speak, pin], &[]))
        .await
        .unwrap();
    run(&server, "owner", allow(&[speak], &[speak, pin]))
        .await
        .unwrap();
    let more = [speak, pin, Permission::AttachFiles];
    let late = run(&server, "owner", allow(&more, &[speak, pin])).await;
    assert_eq!(code(late), Code::Conflict);
    let more = [speak, Permission::AttachFiles];
    run(&server, "owner", allow(&more, &[speak])).await.unwrap();

    // The same with the exceptions of a category, whose order says nothing.
    let name = "Trips".to_owned();
    let trips = run(&server, "owner", CreateCategory { name }).await;
    let trips = trips.unwrap();
    let refuse = |role: &str| Override {
        target: Target::Role(id(role)),
        allow: Permissions::NONE,
        deny: of(&[Permission::SendMessages]),
    };
    let set = |overrides: &[Override], before: &[Override]| SetOverrides {
        scope: Scope::Category(trips.clone()),
        overrides: overrides.to_vec(),
        before: Some(before.to_vec()),
    };
    let (low, mods) = (refuse("low"), refuse("mods"));
    let both = [mods.clone(), low.clone()];
    run(&server, "owner", set(&both, &[])).await.unwrap();
    let turned = [low.clone(), mods.clone()];
    run(&server, "owner", set(std::slice::from_ref(&mods), &turned))
        .await
        .unwrap();
    let late = run(&server, "owner", set(std::slice::from_ref(&low), &both)).await;
    assert_eq!(code(late), Code::Conflict);

    // Names, of which only the changed one is compared.
    let rename = |name: &str, before: &str| RenameCategory {
        category: trips.clone(),
        name: name.into(),
        before: Some(before.into()),
    };
    run(&server, "owner", rename("Journeys", "Trips"))
        .await
        .unwrap();
    let late = run(&server, "owner", rename("Walks", "Trips")).await;
    assert_eq!(code(late), Code::Conflict);
    // Both wanted the same.
    run(&server, "owner", rename("Journeys", "Trips"))
        .await
        .unwrap();
    let role = |name: Option<&str>, color: Option<&str>| UpdateRole {
        role: id("low"),
        name: name.map(str::to_owned),
        before_name: name.map(|_| "low".into()),
        color: color.map(str::to_owned),
        before_color: color.map(|_| String::new()),
        hoisted: None,
        mentionable: None,
    };
    run(&server, "owner", role(Some("guides"), None))
        .await
        .unwrap();
    run(&server, "owner", role(None, Some("#1d4ed8")))
        .await
        .unwrap();
    for late in [role(Some("scouts"), None), role(None, Some("#c2410c"))] {
        assert_eq!(code(run(&server, "owner", late).await), Code::Conflict);
    }
    let call = |nickname: &str, before: &str| SetNickname {
        user: id("mira"),
        nickname: Some(nickname.into()),
        before: Some(before.into()),
    };
    run(&server, "owner", call("Mi", "")).await.unwrap();
    let late = run(&server, "mod", call("Mimi", "")).await;
    assert_eq!(code(late), Code::Conflict);
    run(&server, "mod", call("Mimi", "Mi")).await.unwrap();
    let domains = |list: &[&str], before: &[&str]| UpdateSettings {
        allowed_email_domains: Some(list.iter().map(|one| (*one).into()).collect()),
        before_email_domains: Some(before.iter().map(|one| (*one).into()).collect()),
        ..settings()
    };
    let (a, b) = ("a.example", "b.example");
    run(&server, "owner", domains(&[b, a], &[])).await.unwrap();
    run(&server, "owner", domains(&[a], &[b, a])).await.unwrap();
    let late = run(&server, "owner", domains(&[a, b, "c.example"], &[a, b])).await;
    assert_eq!(code(late), Code::Conflict);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_owner_always_remains() {
    let Some(server) = workspace().await else {
        return;
    };
    let promote = |user: &str| Promote { user: id(user) };
    let demote = |user: &str| Demote { user: id(user) };
    assert_eq!(
        code(run(&server, "owner", demote("owner")).await),
        Code::Conflict
    );
    assert_eq!(
        code(run(&server, "owner", demote("mira")).await),
        Code::Conflict
    );
    assert_eq!(
        code(run(&server, "owner", promote("stranger")).await),
        Code::NotFound
    );
    sql(&server, "INSERT INTO users VALUES ('bot', 1); INSERT INTO members (user_id, joined_at, bot_grants) VALUES ('bot', 1, 0)").await;
    assert_eq!(
        code(run(&server, "owner", promote("bot")).await),
        Code::Invalid
    );
    // Signed in too long ago.
    let (old, _) = server.sign_in("owner").await;
    server.advance(11 * 60 * 1000);
    let stale = call("stale", server.now(), &promote("mira"));
    assert_eq!(
        code(execute(&server.state, &old, &stale).await),
        Code::ConfirmRequired
    );

    sql(
        &server,
        "UPDATE members SET timeout_until = 9e15::bigint WHERE user_id = 'mira'",
    )
    .await;
    run(&server, "owner", promote("mira")).await.unwrap();
    let blocked = "SELECT count(*) FROM members WHERE owner AND timeout_until IS NOT NULL";
    assert_eq!(count(&server, blocked).await, 0);
    // The last two demote each other at once.
    let (one, two) = tokio::join!(
        run(&server, "owner", demote("mira")),
        run(&server, "mira", demote("owner"))
    );
    assert_ne!(one.is_ok(), two.is_ok(), "{one:?} {two:?}");
    let owners = "SELECT count(*) FROM members WHERE owner";
    assert_eq!(count(&server, owners).await, 1);
    // An owner whose account is blocked doesn't count, and can be demoted.
    let (left, gone) = if one.is_ok() {
        ("owner", "mira")
    } else {
        ("mira", "owner")
    };
    run(&server, left, promote(gone)).await.unwrap();
    sql(
        &server,
        &format!("UPDATE users SET disabled_at = 1 WHERE id = '{gone}'"),
    )
    .await;
    assert_eq!(code(run(&server, left, demote(left)).await), Code::Conflict);
    run(&server, left, demote(gone)).await.unwrap();
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ban_ends_by_the_clock_and_beats_an_invite() {
    let Some(server) = workspace().await else {
        return;
    };
    let code_a = link('a');
    run(&server, "owner", invite(InviteKind::Link, &code_a))
        .await
        .unwrap();
    let ban = |user: &str, duration_ms| BanUser {
        user: id(user),
        reason: Some("spam".into()),
        duration_ms,
    };
    for bad in [0, -1, i64::MAX] {
        assert_eq!(
            code(run(&server, "boss", ban("mira", Some(bad))).await),
            Code::Invalid
        );
    }
    assert_eq!(
        code(run(&server, "boss", ban("missing", None)).await),
        Code::NotFound
    );
    run(&server, "boss", ban("mira", Some(60_000)))
        .await
        .unwrap();
    let list = ask(&server, "boss", Bans { before: None }).await.unwrap();
    let expected = Ban {
        user: id("mira"),
        actor: Some(id("boss")),
        reason: Some("spam".into()),
        at: server.now(),
        expires_at: Some(server.now() + 60_000),
        deleted: false,
    };
    assert_eq!(list.items, [expected]);
    server.advance(59_999);
    assert_eq!(
        code(run(&server, "mira", redeem(&code_a)).await),
        Code::Denied
    );
    // Exactly at its end the ban is over, without any cleanup.
    server.advance(1);
    assert!(run(&server, "mira", redeem(&code_a)).await.unwrap());
    assert!(
        ask(&server, "boss", Bans { before: None })
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let unban = || Unban { user: id("mira") };
    assert_eq!(code(run(&server, "boss", unban()).await), Code::NotFound);

    // A ban against a join, at once. Whoever is first, they end up outside.
    for _ in 0..3 {
        sql(&server, "DELETE FROM bans; DELETE FROM rate_limits").await;
        let (banned, _) = tokio::join!(
            run(&server, "boss", ban("stranger", None)),
            run(&server, "stranger", redeem(&code_a))
        );
        banned.unwrap();
        let inside = "SELECT count(*) FROM members WHERE user_id = 'stranger'";
        assert_eq!(count(&server, inside).await, 0);
        assert_eq!(
            code(run(&server, "stranger", redeem(&code_a)).await),
            Code::Denied
        );
    }
    let joining = ask(&server, "stranger", GetJoining {}).await.unwrap();
    assert!(joining.banned && !joining.member);
    let unban = Unban {
        user: id("stranger"),
    };
    run(&server, "boss", unban).await.unwrap();
    assert!(run(&server, "stranger", redeem(&code_a)).await.unwrap());
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invite_works_as_often_as_it_says() {
    let Some(server) = workspace().await else {
        return;
    };
    sql(
        &server,
        "INSERT INTO addresses VALUES ('stranger', 'sam@example.com', false)",
    )
    .await;
    for name in ["a", "b", "c"] {
        server.sign_in(name).await;
    }
    // The last use, taken by two at once.
    let once = CreateInvite {
        note: Some("for one".into()),
        ..invite(InviteKind::Code, "Welcome-Team")
    };
    let first = run(&server, "owner", once.clone()).await.unwrap();
    let (one, two) = tokio::join!(
        run(&server, "a", redeem("welcome team")),
        run(
            &server,
            "b",
            redeem("https://team.example/invite/WELCOME-TEAM?x")
        )
    );
    assert_ne!(one.is_ok(), two.is_ok());
    assert_eq!(code(one.and(two)), Code::Conflict);
    // Someone who is already in uses nothing up and isn't refused.
    assert!(!run(&server, "theo", redeem("welcome-team")).await.unwrap());
    // The code is free again, and only then.
    run(&server, "owner", once.clone()).await.unwrap();
    assert_eq!(code(run(&server, "owner", once).await), Code::Conflict);
    let wrong = redeem("welcome-teams");
    assert_eq!(code(run(&server, "c", wrong).await), Code::NotFound);
    let preview = ask(
        &server,
        "c",
        InspectInvite {
            code: "welcome-team".into(),
        },
    );
    assert_eq!(preview.await.unwrap().status, Some(InviteStatus::Active));

    let listed = ask(&server, "owner", Invites { before: None })
        .await
        .unwrap()
        .items;
    let used = listed.iter().find(|invite| invite.id == first).unwrap();
    assert_eq!((used.uses, used.status), (1, InviteStatus::Exhausted));
    assert_eq!((used.hint.as_str(), used.redemptions.len()), ("Team", 1));

    // For one address, and only once it is proven.
    let bound = CreateInvite {
        email: Some(" Sam@Example.com ".into()),
        ..invite(InviteKind::Email, &link('b'))
    };
    let bound = run(&server, "owner", bound).await.unwrap();
    let preview = ask(&server, "c", InspectInvite { code: link('b') })
        .await
        .unwrap();
    assert_eq!(preview.restricted_to.as_deref(), Some("s***@example.com"));
    assert_eq!(
        code(run(&server, "c", redeem(&link('b'))).await),
        Code::Denied
    );
    assert_eq!(
        code(run(&server, "stranger", redeem(&link('b'))).await),
        Code::Denied
    );
    sql(&server, "UPDATE addresses SET verified = true").await;
    assert!(run(&server, "stranger", redeem(&link('b'))).await.unwrap());

    // Expired and revoked.
    run(&server, "owner", invite(InviteKind::Link, &link('c')))
        .await
        .unwrap();
    server.advance(7 * DAY);
    assert_eq!(
        code(run(&server, "c", redeem(&link('c'))).await),
        Code::Conflict
    );
    let open = CreateInvite {
        expires: Expiry::Never,
        ..invite(InviteKind::Link, &link('d'))
    };
    let open = run(&server, "owner", open).await.unwrap();
    let revoke = RevokeInvite {
        invite: open.clone(),
    };
    run(&server, "owner", revoke).await.unwrap();
    assert_eq!(
        code(run(&server, "c", redeem(&link('d'))).await),
        Code::Conflict
    );
    for invite in [open, bound] {
        run(&server, "owner", DeleteInvite { invite })
            .await
            .unwrap();
    }
    assert_eq!(
        code(run(&server, "c", redeem(&link('d'))).await),
        Code::NotFound
    );

    // No code can be read back from anywhere in the database, also not from
    // the mail that waits to be sent. Nor can a guess be checked: the plain
    // hash of `welcome-team` isn't there either.
    let mails = "SELECT count(*) FROM jobs WHERE kind = 'mail.send'";
    assert_eq!(count(&server, mails).await, 1);
    let plain = "03bf3908a5d59835068a6f7ebb63c53f5fd9df0cf8b7ccf88865316fa290d353";
    for code in ["Welcome-Team", "WE1C0METEAM", plain, &link('b'), &link('d')] {
        let tables: Vec<String> =
            sqlx::query_scalar("SELECT tablename::text FROM pg_tables WHERE schemaname = 'public'")
                .fetch_all(server.state.pool())
                .await
                .unwrap();
        for table in tables {
            // The names come from the catalog.
            let hits: i64 = sqlx::query_scalar(AssertSqlSafe(format!(
                "SELECT count(*) FROM {table} t WHERE t::text ILIKE '%' || $1 || '%'"
            )))
            .bind(code)
            .fetch_one(server.state.pool())
            .await
            .unwrap();
            assert_eq!(hits, 0, "{table}");
        }
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn guesses_and_open_invites_are_limited() {
    let Some(server) = workspace().await else {
        return;
    };
    for i in 0..10 {
        let guess = redeem(&format!("guess-{i}"));
        assert_eq!(code(run(&server, "stranger", guess).await), Code::NotFound);
    }
    // The right code comes too late, and works after a while.
    run(&server, "owner", invite(InviteKind::Link, &link('a')))
        .await
        .unwrap();
    let limited = code(run(&server, "stranger", redeem(&link('a'))).await);
    assert_eq!(limited, Code::RateLimited);
    server.advance(60_000);
    assert!(run(&server, "stranger", redeem(&link('a'))).await.unwrap());
    sql(
        &server,
        "INSERT INTO invites (id, kind, code_mac, hint, created_by, created_at, max_uses)
         SELECT 'i' || n, 'link', sha256(n::text::bytea), 'x', 'owner', n, 0
         FROM generate_series(1, 120) n",
    )
    .await;
    let another = invite(InviteKind::Link, &link('b'));
    assert_eq!(code(run(&server, "owner", another).await), Code::Conflict);
    // The pages meet without a gap.
    let first = ask(&server, "owner", Invites { before: None })
        .await
        .unwrap();
    let before = first.next.clone();
    let second = ask(&server, "owner", Invites { before }).await.unwrap();
    let mut seen: Vec<_> = first.items.iter().chain(&second.items).collect();
    seen.dedup_by_key(|invite| invite.id.clone());
    assert_eq!(
        (first.items.len(), seen.len(), second.next),
        (100, 121, None)
    );
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_door_or_a_proven_address_lets_people_in() {
    let Some(server) = workspace().await else {
        return;
    };
    let refused = async || code(run(&server, "stranger", Join {}).await);
    assert_eq!(refused().await, Code::Denied);
    let allow = |pattern: &str| AllowAddress {
        pattern: pattern.into(),
        note: None,
    };
    for bad in ["example.com", "@example", "a b@example.com"] {
        assert_eq!(
            code(run(&server, "owner", allow(bad)).await),
            Code::Invalid,
            "{bad}"
        );
    }
    let entry = run(&server, "owner", allow("@Example.com")).await.unwrap();
    assert_eq!(
        run(&server, "owner", allow("@example.com")).await.unwrap(),
        entry
    );
    sql(
        &server,
        "INSERT INTO addresses VALUES ('stranger', 'sam@sub.example.com', true)",
    )
    .await;
    assert_eq!(refused().await, Code::Denied);
    sql(
        &server,
        "UPDATE addresses SET email = 'sam@example.com', verified = false",
    )
    .await;
    assert_eq!(refused().await, Code::Denied);
    let joining = ask(&server, "stranger", GetJoining {}).await.unwrap();
    assert!(joining.allowlisted && !joining.email_verified && joining.invite_only);
    assert_eq!(joining.email_hint.as_deref(), Some("s***@example.com"));
    sql(&server, "UPDATE addresses SET verified = true").await;
    assert!(run(&server, "stranger", Join {}).await.unwrap());
    assert!(!run(&server, "stranger", Join {}).await.unwrap());

    sql(&server, "DELETE FROM members WHERE user_id = 'stranger'").await;
    run(&server, "owner", DisallowAddress { entry })
        .await
        .unwrap();
    assert_eq!(refused().await, Code::Denied);
    let open = UpdateSettings {
        invite_only: Some(false),
        ..settings()
    };
    run(&server, "owner", open).await.unwrap();
    assert!(run(&server, "stranger", Join {}).await.unwrap());
    server.close().await;
}

async fn names(server: &Fixture, user: &str) -> Vec<String> {
    let mut list = ask(server, user, Channels { after: None })
        .await
        .unwrap()
        .channels;
    list.sort_by_key(|channel| (channel.category.clone(), channel.position));
    list.into_iter()
        .filter_map(|channel| channel.name)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn channels_move_without_disturbing_what_the_mover_cannot_see() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut made = Vec::new();
    for name in ["one", "two", "three"] {
        made.push(run(&server, "boss", text(name)).await.unwrap());
        if name == "one" {
            let secret = CreateChannel {
                private: true,
                ..text("secret")
            };
            run(&server, "owner", secret).await.unwrap();
        }
    }
    let [one, two, three] = &made[..] else {
        panic!()
    };
    let arrange = |channels: &[&Id]| ArrangeChannels {
        channels: channels.iter().map(|id| (*id).clone()).collect(),
    };
    run(&server, "boss", arrange(&[three, one])).await.unwrap();
    assert_eq!(names(&server, "boss").await, ["three", "two", "one"]);
    assert_eq!(
        names(&server, "owner").await,
        ["three", "secret", "two", "one"]
    );
    assert_eq!(
        code(run(&server, "boss", arrange(&[one, one])).await),
        Code::Invalid
    );

    let category = CreateCategory { name: "k".into() };
    let category = run(&server, "boss", category).await.unwrap();
    let other = CreateCategory { name: "l".into() };
    let other = run(&server, "boss", other).await.unwrap();
    let to = |channel: &Id, category: Option<&Id>, before: Option<&Id>| MoveChannel {
        channel: channel.clone(),
        category: category.cloned(),
        before: before.cloned(),
    };
    run(&server, "boss", to(one, Some(&category), None))
        .await
        .unwrap();
    run(&server, "boss", to(three, Some(&category), Some(one)))
        .await
        .unwrap();
    assert_eq!(names(&server, "boss").await, ["two", "three", "one"]);
    // The neighbor has to be in the target category.
    let wrong = to(one, None, Some(three));
    assert_eq!(code(run(&server, "boss", wrong).await), Code::Conflict);
    assert_eq!(
        code(run(&server, "boss", arrange(&[one, two])).await),
        Code::Invalid
    );
    // A category where one may not manage channels takes none.
    sql(
        &server,
        &format!("INSERT INTO overrides VALUES ('{other}', NULL, NULL, 'boss', 0, 2)"),
    )
    .await;
    assert_eq!(
        code(run(&server, "boss", to(two, Some(&other), None)).await),
        Code::Denied
    );

    let swap = ArrangeCategories {
        categories: vec![other.clone(), category.clone()],
    };
    assert_eq!(code(run(&server, "boss", swap.clone()).await), Code::Denied);
    run(&server, "owner", swap).await.unwrap();
    // Its channels stay when a category goes.
    run(&server, "boss", DeleteCategory { category })
        .await
        .unwrap();
    assert_eq!(names(&server, "boss").await, ["two", "three", "one"]);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_channel_belongs_to_its_people() {
    let Some(server) = workspace().await else {
        return;
    };
    let private = CreateChannel {
        private: true,
        members: ids(&["mira"]),
        roles: ids(&["bosses"]),
        topic: Some(" plans ".into()),
        ..text("private")
    };
    let missing = CreateChannel {
        members: ids(&["stranger"]),
        ..private.clone()
    };
    assert_eq!(code(run(&server, "mod", missing).await), Code::NotFound);
    let channel = run(&server, "mod", private).await.unwrap();
    let readers = async || {
        let channel = channel.clone();
        let mut readers = ask(&server, "mod", Readers { channel }).await.unwrap();
        readers.sort();
        readers
    };
    // Holders of the role came in, and the owner didn't.
    assert_eq!(readers().await, ids(&["boss", "mira", "mod"]));
    let get = |channel: &Id| GetChannel {
        channel: channel.clone(),
    };
    assert_eq!(
        code(ask(&server, "owner", get(&channel)).await),
        Code::NotFound
    );
    let seen = ask(&server, "mira", get(&channel)).await.unwrap();
    assert_eq!(seen.topic.as_deref(), Some("plans"));
    assert!(seen.private && seen.joined);
    let sealed = "SELECT count(*) FROM channels
        WHERE name LIKE 'aulora-sse-v1.%' AND topic LIKE 'aulora-sse-v1.%'";
    assert_eq!(count(&server, sealed).await, 1);

    let add = |user: &str| AddChannelMember {
        channel: channel.clone(),
        user: id(user),
    };
    assert_eq!(
        code(run(&server, "mod", add("stranger")).await),
        Code::NotFound
    );
    run(&server, "mod", add("theo")).await.unwrap();
    // Blocking puts someone out, and unblocking brings them back.
    let block = |block: &[&str], unblock: &[&str]| BlockUsers {
        channel: channel.clone(),
        block: ids(block),
        unblock: ids(unblock),
    };
    run(&server, "mod", block(&["theo"], &[])).await.unwrap();
    assert_eq!(readers().await, ids(&["boss", "mira", "mod"]));
    run(&server, "mod", block(&[], &["theo"])).await.unwrap();
    assert_eq!(readers().await, ids(&["boss", "mira", "mod", "theo"]));
    let remove = RemoveChannelMember {
        channel: channel.clone(),
        user: id("theo"),
    };
    let leave = LeaveChannel {
        channel: channel.clone(),
    };
    let (removed, left) = tokio::join!(run(&server, "mod", remove), run(&server, "mira", leave));
    removed.unwrap();
    left.unwrap();
    assert_eq!(readers().await, ids(&["boss", "mod"]));
    let kick = Kick { user: id("boss") };
    run(&server, "owner", kick).await.unwrap();
    assert_eq!(readers().await, ids(&["mod"]));
    // Public again: everyone reads, and whoever was in it is still in it.
    let public = SetPrivate {
        channel: channel.clone(),
        private: false,
        members: vec![],
    };
    run(&server, "mod", public).await.unwrap();
    assert_eq!(readers().await, ids(&["mira", "mod", "owner", "theo"]));
    assert_eq!(
        count(&server, "SELECT count(*) FROM channel_members").await,
        1
    );
    let join = JoinChannel {
        channel: channel.clone(),
    };
    run(&server, "mira", join).await.unwrap();
    assert_eq!(code(run(&server, "mod", add("theo")).await), Code::Invalid);
    let page = ChannelMembers {
        channel,
        before: None,
    };
    let mut inside = ask(&server, "theo", page).await.unwrap().items;
    inside.sort();
    assert_eq!(inside, ids(&["mira", "mod"]));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_makes_a_channel_is_in_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let public = run(&server, "mod", text("general")).await.unwrap();
    let private = CreateChannel {
        private: true,
        ..text("quiet")
    };
    let private = run(&server, "mod", private).await.unwrap();
    for channel in [public, private] {
        let page = ChannelMembers {
            channel,
            before: None,
        };
        let inside = ask(&server, "mod", page).await.unwrap().items;
        assert_eq!(inside, ids(&["mod"]));
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_that_becomes_private_keeps_its_people_and_nobody_else() {
    let Some(server) = workspace().await else {
        return;
    };
    let channel = run(&server, "mod", text("general")).await.unwrap();
    for user in ["mira", "theo"] {
        let join = JoinChannel {
            channel: channel.clone(),
        };
        run(&server, user, join).await.unwrap();
    }
    // Theo joined, and can't see it any more. Being in it would be enough once it is private.
    let block = BlockUsers {
        channel: channel.clone(),
        block: ids(&["theo"]),
        unblock: vec![],
    };
    run(&server, "mod", block).await.unwrap();
    let staying = || Staying {
        channel: channel.clone(),
    };
    // It says before who will be in it. The owner sees the channel, and hasn't joined it.
    let before = ask(&server, "mod", staying()).await.unwrap();
    assert_eq!(before, ids(&["mira", "mod"]));
    assert_eq!(code(ask(&server, "mira", staying()).await), Code::Denied);
    let private = |private: bool, members: &[&str]| SetPrivate {
        channel: channel.clone(),
        private,
        members: ids(members),
    };
    let inside = async || {
        let page = ChannelMembers {
            channel: channel.clone(),
            before: None,
        };
        let mut inside = ask(&server, "mod", page).await.unwrap().items;
        inside.sort();
        inside
    };
    run(&server, "mod", private(true, &[])).await.unwrap();
    assert_eq!(inside().await, before);
    for user in ["theo", "owner"] {
        let channel = channel.clone();
        let seen = ask(&server, user, GetChannel { channel }).await;
        assert_eq!(code(seen), Code::NotFound, "{user}");
    }
    // More people can come in with the same command, and nobody falls out.
    run(&server, "mod", private(true, &["boss"])).await.unwrap();
    assert_eq!(inside().await, ids(&["boss", "mira", "mod"]));
    run(&server, "mod", private(false, &[])).await.unwrap();
    assert_eq!(inside().await, ids(&["boss", "mira", "mod"]));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_people_share_one_conversation() {
    let Some(server) = workspace().await else {
        return;
    };
    let open = |users: &[&str], group| OpenDirect {
        users: ids(users),
        group,
    };
    let (one, two) = tokio::join!(
        run(&server, "mira", open(&["theo"], false)),
        run(&server, "theo", open(&["mira"], false))
    );
    let direct = one.unwrap();
    assert_eq!(direct, two.unwrap());
    // Two people can still have a group apart from it.
    let pair = run(&server, "mira", open(&["theo", "mira"], true))
        .await
        .unwrap();
    assert_ne!(pair, direct);
    let crowd: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
    for name in &crowd {
        server.sign_in(name).await;
        sql(
            &server,
            &format!("INSERT INTO members (user_id, joined_at) VALUES ('{name}', 9)"),
        )
        .await;
    }
    let crowd: Vec<&str> = crowd.iter().map(String::as_str).collect();
    for (users, group, refused) in [
        (vec![], false, Code::Invalid),
        (vec!["mira"], false, Code::Invalid),
        (vec!["theo", "mod"], false, Code::Invalid),
        (crowd.clone(), true, Code::Invalid),
        (vec!["stranger"], false, Code::NotFound),
        (vec!["missing"], false, Code::NotFound),
    ] {
        let result = run(&server, "mira", open(&users, group)).await;
        assert_eq!(code(result), refused, "{users:?}");
    }
    let group = run(&server, "mira", open(&crowd[..9], true)).await.unwrap();
    let get = |channel: &Id| GetChannel {
        channel: channel.clone(),
    };
    assert_eq!(
        ask(&server, "p0", get(&group)).await.unwrap().people.len(),
        10
    );
    // Not even an owner reads along.
    assert_eq!(
        code(ask(&server, "owner", get(&direct)).await),
        Code::NotFound
    );
    let rename = UpdateChannel {
        channel: direct.clone(),
        name: Some("x".into()),
        topic: None,
        before_name: None,
        before_topic: None,
    };
    assert_eq!(code(run(&server, "owner", rename).await), Code::NotFound);

    let leave = |channel: &Id| LeaveChannel {
        channel: channel.clone(),
    };
    assert_eq!(
        code(run(&server, "mira", leave(&direct)).await),
        Code::Invalid
    );
    run(&server, "p0", leave(&group)).await.unwrap();
    assert_eq!(code(ask(&server, "p0", get(&group)).await), Code::NotFound);
    // The same people again: the same conversation, with everyone in it.
    assert_eq!(
        run(&server, "mira", open(&crowd[..9], true)).await.unwrap(),
        group
    );
    assert_eq!(
        ask(&server, "p0", get(&group)).await.unwrap().people.len(),
        10
    );

    // Pins and hidden channels are personal.
    let pin = |pinned| PinDirect {
        channel: direct.clone(),
        pinned,
    };
    run(&server, "mira", pin(true)).await.unwrap();
    let general = run(&server, "owner", text("general")).await.unwrap();
    let hide = HideChannel {
        channel: general.clone(),
        hidden: true,
    };
    run(&server, "mira", hide).await.unwrap();
    let wrong = PinDirect {
        channel: general.clone(),
        pinned: true,
    };
    assert_eq!(code(run(&server, "mira", wrong).await), Code::Invalid);
    for (user, expected) in [("mira", 2), ("theo", 0)] {
        let (_, token) = server.sign_in(user).await;
        let mut socket = server.connect(&token).await;
        let snapshot: UserSnapshot = snapshot(&mut socket, &format!("user:{user}")).await;
        assert_eq!(snapshot.preferences.len(), expected);
        assert!(snapshot.member && !snapshot.more);
        assert!(snapshot.directs.iter().any(|channel| channel.id == direct));
    }
    run(&server, "mira", pin(false)).await.unwrap();

    // Someone who was put out reads nothing, and finds it again on return.
    run(&server, "owner", Kick { user: id("theo") })
        .await
        .unwrap();
    assert_eq!(
        code(ask(&server, "theo", get(&direct)).await),
        Code::NotFound
    );
    assert_eq!(
        code(run(&server, "mira", open(&["theo"], false)).await),
        Code::NotFound
    );
    sql(
        &server,
        "INSERT INTO members (user_id, joined_at) VALUES ('theo', 9)",
    )
    .await;
    ask(&server, "theo", get(&direct)).await.unwrap();
    server.close().await;
}

/// Subscribes and reads the snapshot, up to `Ready`.
async fn snapshot<T: serde::de::DeserializeOwned>(socket: &mut Socket, stream: &str) -> T {
    socket.subscribe(stream, None).await;
    let Some(Server::Snapshot { data, .. }) = socket.next().await else {
        panic!("no snapshot of {stream}");
    };
    assert!(matches!(socket.next().await, Some(Server::Ready { .. })));
    serde_json::from_value(data).unwrap()
}

/// The next event, with its kind.
async fn event(socket: &mut Socket) -> (String, Option<Value>) {
    match socket.next().await {
        Some(Server::Event { kind, data, .. }) => (kind, data),
        other => panic!("no event but {other:?}"),
    }
}

/// Everything that is an account's own, which comes after its rights.
async fn own(socket: &mut Socket) -> UserSnapshot {
    loop {
        if let (kind, Some(data)) = event(socket).await
            && kind == "own"
        {
            return serde_json::from_value(data).unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_joins_or_leaves_is_told_what_conversations_they_have() {
    let Some(server) = workspace().await else {
        return;
    };
    let open = |users: &[&str], group| OpenDirect {
        users: ids(users),
        group,
    };
    let direct = run(&server, "mira", open(&["theo"], false)).await.unwrap();
    let group = run(&server, "mira", open(&["theo", "mod"], true))
        .await
        .unwrap();
    let pin = PinDirect {
        channel: direct.clone(),
        pinned: true,
    };
    run(&server, "theo", pin).await.unwrap();
    let (_, token) = server.sign_in("theo").await;
    let mut theo = server.connect(&token).await;
    let before: UserSnapshot = snapshot(&mut theo, "user:theo").await;
    assert_eq!(before.directs.len(), 2);
    let leave = LeaveChannel { channel: group };
    run(&server, "theo", leave).await.unwrap();
    let left = own(&mut theo).await;
    let there = |own: &UserSnapshot| -> Vec<Id> {
        own.directs
            .iter()
            .map(|channel| channel.id.clone())
            .collect()
    };
    assert_eq!(there(&left), std::slice::from_ref(&direct));

    run(&server, "owner", Kick { user: id("theo") })
        .await
        .unwrap();
    let open = UpdateSettings {
        invite_only: Some(false),
        ..settings()
    };
    run(&server, "owner", open).await.unwrap();
    assert!(run(&server, "theo", Join {}).await.unwrap());
    let back = own(&mut theo).await;
    assert!(back.member && !back.more && !back.more_preferences);
    assert_eq!(there(&back), std::slice::from_ref(&direct));
    assert_eq!(back.preferences.len(), 1);
    assert!(back.preferences[0].pinned_at.is_some());

    // Also whoever has none yet, so that they know it.
    let (_, token) = server.sign_in("stranger").await;
    let mut stranger = server.connect(&token).await;
    let before: UserSnapshot = snapshot(&mut stranger, "user:stranger").await;
    assert!(!before.member);
    assert!(run(&server, "stranger", Join {}).await.unwrap());
    let new = own(&mut stranger).await;
    assert!(new.member && new.directs.is_empty());
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_channels_beyond_one_snapshot_are_paged() {
    let Some(server) = workspace().await else {
        return;
    };
    sql(
        &server,
        "INSERT INTO channels (id, kind, created_at)
            SELECT 'c' || lpad(i::text, 4, '0'), 'text', 1 FROM generate_series(1, 2001) i;
         INSERT INTO channel_preferences (user_id, channel_id, hidden)
            SELECT 'mira', id, id <> 'c0001' FROM channels",
    )
    .await;
    let snapshot_of = async || {
        let (_, token) = server.sign_in("mira").await;
        let mut socket = server.connect(&token).await;
        snapshot::<UserSnapshot>(&mut socket, "user:mira").await
    };
    // One says nothing, so these are exactly as many as fit.
    let whole = snapshot_of().await;
    assert_eq!(
        (whole.preferences.len(), whole.more_preferences),
        (2000, false)
    );
    let hide = HideChannel {
        channel: id("c0001"),
        hidden: true,
    };
    run(&server, "mira", hide).await.unwrap();
    let first = snapshot_of().await;
    assert_eq!(
        (first.preferences.len(), first.more_preferences),
        (2000, true)
    );
    let after = first.preferences.last().map(|last| last.channel.clone());
    let rest = ask(&server, "mira", Preferences { after }).await.unwrap();
    assert_eq!((rest.preferences.len(), rest.more), (1, false));
    assert_eq!(rest.preferences[0].channel, id("c2001"));
    // Nobody else sees them.
    let theirs = ask(&server, "theo", Preferences { after: None }).await;
    assert!(theirs.unwrap().preferences.is_empty());
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_reader_follows_their_own_view_of_the_workspace() {
    let Some(server) = workspace().await else {
        return;
    };
    let general = run(&server, "owner", text("general")).await.unwrap();
    let mut sockets = Vec::new();
    for user in ["mira", "owner"] {
        let (_, token) = server.sign_in(user).await;
        let mut socket = server.connect(&token).await;
        let view: WorkspaceSnapshot = snapshot(&mut socket, "workspace").await;
        assert_eq!(view.roles.len(), 4);
        assert_eq!(view.workspace.owners, ids(&["owner"]));
        assert_eq!(view.access.channels.len(), 1);
        assert_eq!(view.access.me.unwrap().user, id(user));
        assert!(view.workspace.pip_video_enabled && view.workspace.video_reduction_enabled);
        sockets.push(socket);
    }
    let [mira, owner] = &mut sockets[..] else {
        panic!()
    };
    // A private channel: its people get it, and others don't learn of it.
    let private = CreateChannel {
        private: true,
        ..text("private")
    };
    run(&server, "owner", private).await.unwrap();
    assert_eq!(event(mira).await, ("channel".into(), None));
    let (_, data) = event(owner).await;
    let channel: Channel = serde_json::from_value(data.unwrap()).unwrap();
    assert_eq!(channel.name.as_deref(), Some("private"));

    // A name that can't be opened doesn't close the workspace.
    sql(
        &server,
        "UPDATE channels SET topic = 'damaged' WHERE private",
    )
    .await;
    let page = ask(&server, "owner", Channels { after: None })
        .await
        .unwrap();
    assert_eq!(page.channels.len(), 2);
    assert!(page.channels.iter().all(|channel| channel.topic.is_none()));

    // Everyone's rights change, and each reader gets their own again.
    let deny = SetOverrides {
        scope: Scope::Channel(general),
        overrides: vec![Override {
            target: Target::Role(id(EVERYONE)),
            allow: Permissions::NONE,
            deny: of(&[Permission::ViewChannel]),
        }],
        before: None,
    };
    run(&server, "owner", deny).await.unwrap();
    for (socket, expected) in [(&mut *mira, 0), (&mut *owner, 2)] {
        let (kind, data) = event(socket).await;
        let access: Access = serde_json::from_value(data.unwrap()).unwrap();
        assert_eq!((kind.as_str(), access.channels.len()), ("access", expected));
    }

    // Only the account itself follows its own stream.
    mira.subscribe("user:owner", None).await;
    let Some(Server::Closed { error, .. }) = mira.next().await else {
        panic!()
    };
    assert_eq!(error.code, Code::NotFound);
    let _: UserSnapshot = snapshot(mira, "user:mira").await;
    let assign = AssignRole {
        user: id("mira"),
        role: id("low"),
    };
    run(&server, "owner", assign).await.unwrap();
    let mut kinds = Vec::new();
    for _ in 0..2 {
        let (kind, data) = event(mira).await;
        if kind == "member" {
            let change: MemberChange = serde_json::from_value(data.unwrap()).unwrap();
            assert_eq!(change.member.unwrap().roles, ids(&["low"]));
        } else {
            let access: Access = serde_json::from_value(data.unwrap()).unwrap();
            assert_eq!(access.me.unwrap().roles, ids(&["low"]));
        }
        kinds.push(kind);
    }
    kinds.sort();
    assert_eq!(kinds, ["access", "member"]);

    // A kick closes the workspace. Their own stream says why.
    run(&server, "owner", Kick { user: id("mira") })
        .await
        .unwrap();
    let (mut closed, mut told) = (false, false);
    for _ in 0..2 {
        match mira.next().await {
            Some(Server::Closed { stream, error }) => {
                closed = stream == "workspace" && error.code == Code::Denied;
            }
            Some(Server::Event { stream, data, .. }) => {
                let access: Access = serde_json::from_value(data.unwrap()).unwrap();
                told = stream == "user:mira" && access.me.is_none() && access.channels.is_empty();
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(closed && told);
    mira.send(&Client::Subscribe {
        stream: "workspace".into(),
        cursor: Some(0),
    })
    .await;
    assert!(matches!(mira.next().await, Some(Server::Closed { .. })));
    assert!(mira.quiet(Duration::from_millis(300)).await);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_burst_of_changes_is_read_once() {
    let Some(server) = workspace().await else {
        return;
    };
    let (_, token) = server.sign_in("mira").await;
    for name in ["one", "two", "three"] {
        let settings = UpdateWorkspace {
            name: Some(name.into()),
            description: None,
            icon_seed: None,
            before_name: None,
            before_description: None,
        };
        run(&server, "owner", settings).await.unwrap();
    }
    let mut socket = server.connect(&token).await;
    socket.subscribe("workspace", Some(0)).await;
    assert_eq!(event(&mut socket).await, ("workspace".into(), None));
    assert_eq!(event(&mut socket).await, ("workspace".into(), None));
    let (_, data) = event(&mut socket).await;
    let workspace: Workspace = serde_json::from_value(data.unwrap()).unwrap();
    assert_eq!(workspace.name, "three");
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_log_is_filtered_paged_and_forgotten() {
    let Some(server) = workspace().await else {
        return;
    };
    let start = server.now();
    sql(
        &server,
        &format!(
            "INSERT INTO audit_log SELECT 'old' || n, CASE WHEN n % 2 = 0 THEN 'boss' ELSE 'mod' END,
                CASE WHEN n % 3 = 0 THEN 'role.create' ELSE 'member.kick' END, 'x', '{{}}'::jsonb, {start}
             FROM generate_series(1, 120) n"
        ),
    )
    .await;
    server.advance(1000);
    run(&server, "owner", role("x", Permissions::NONE))
        .await
        .unwrap();
    let all = || Audit {
        actor: None,
        action: None,
        from: None,
        until: None,
        before: None,
    };
    let first = ask(&server, "boss", all()).await.unwrap();
    assert_eq!(first.items[0].action, "role.create");
    assert_eq!(first.items[0].actor, Some(id("owner")));
    assert_eq!(first.items[0].metadata["name"], "x");
    let next = Audit {
        before: first.next.clone(),
        ..all()
    };
    let second = ask(&server, "boss", next).await.unwrap();
    assert_eq!(
        (first.items.len(), second.items.len(), second.next),
        (100, 21, None)
    );
    let mut ids: Vec<_> = first
        .items
        .iter()
        .chain(&second.items)
        .map(|e| &e.id)
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 121);
    let action = |action: &str| Some(action.to_owned());
    for (filter, expected) in [
        (
            Audit {
                actor: Some(id("boss")),
                ..all()
            },
            60,
        ),
        (
            Audit {
                action: action("role.create"),
                ..all()
            },
            41,
        ),
        (
            Audit {
                action: action("role."),
                ..all()
            },
            41,
        ),
        (
            Audit {
                action: action("role"),
                ..all()
            },
            0,
        ),
        (
            Audit {
                action: action("%"),
                ..all()
            },
            0,
        ),
        (
            Audit {
                from: Some(start + 1),
                ..all()
            },
            1,
        ),
        (
            Audit {
                until: Some(start),
                ..all()
            },
            0,
        ),
        (
            Audit {
                actor: Some(id("mod")),
                action: action("role."),
                ..all()
            },
            20,
        ),
    ] {
        let found = ask(&server, "boss", filter.clone()).await.unwrap();
        assert_eq!(found.items.len(), expected, "{filter:?}");
    }

    // Only an owner decides how long it is kept.
    let days = |days| UpdateSettings {
        audit_days: Some(days),
        ..settings()
    };
    assert_eq!(code(run(&server, "boss", days(1)).await), Code::Denied);
    sql(
        &server,
        "INSERT INTO bans (user_id, at, expires_at) VALUES ('theo', 1, 2)",
    )
    .await;
    let sweep = async || {
        server.advance(60 * 60 * 1000);
        while run_next(&server.state).await.unwrap() {}
        count(&server, "SELECT count(*) FROM audit_log").await
    };
    // An imported server has no retention yet, so nothing goes, however old.
    server.advance(1000 * DAY);
    let bans = "SELECT count(*) FROM bans";
    assert_eq!((sweep().await, count(&server, bans).await), (121, 1));
    // Changing something else doesn't decide it.
    let other = UpdateSettings {
        voice_enabled: Some(false),
        ..settings()
    };
    run(&server, "boss", other).await.unwrap();
    assert_eq!(sweep().await, 122);
    // Now it is known. Only what is younger stays: the last two changes.
    run(&server, "owner", days(180)).await.unwrap();
    assert_eq!((sweep().await, count(&server, bans).await), (2, 0));
    server.advance(180 * DAY);
    assert_eq!(sweep().await, 0);
    run(&server, "owner", days(0)).await.unwrap();
    server.advance(400 * DAY);
    assert_eq!(sweep().await, 1);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_section_says_whether_it_is_off_or_closed_to_you() {
    let Some(server) = workspace().await else {
        return;
    };
    let on = |addon| SetAddon {
        addon,
        enabled: true,
    };
    run(&server, "boss", on(Addon::Notes)).await.unwrap();
    run(&server, "boss", on(Addon::Github)).await.unwrap();
    let sections = async |user: &'static str| {
        let access = ask(&server, user, Channels { after: None }).await.unwrap();
        access.me.unwrap().sections
    };
    let mira = sections("mira").await;
    for (section, state) in [
        (Section::Chat, SectionState::Available),
        (Section::Notes, SectionState::NoAccess),
        (Section::Github, SectionState::Available),
        (Section::Board, SectionState::Disabled),
    ] {
        assert!(mira.contains(&(section, state)), "{mira:?}");
    }
    let owner = sections("owner").await;
    assert!(owner.contains(&(Section::Notes, SectionState::Available)));

    let update = UpdateSettings {
        max_call_participants: Some(500),
        video_reduction_enabled: Some(false),
        allowed_email_domains: Some(vec!["@Example.com".into(), "example.com".into()]),
        ..settings()
    };
    run(&server, "boss", update).await.unwrap();
    let bad = UpdateSettings {
        allowed_email_domains: Some(vec!["example".into()]),
        ..settings()
    };
    assert_eq!(code(run(&server, "boss", bad).await), Code::Invalid);
    let stored = ask(&server, "boss", GetSettings {}).await.unwrap();
    assert_eq!(stored.max_call_participants, 50);
    // An app hears of it at once, and the other emergency switch stays as it was.
    let (_, token) = server.sign_in("mira").await;
    let mut socket = server.connect(&token).await;
    let view: WorkspaceSnapshot = snapshot(&mut socket, "workspace").await;
    assert!(view.workspace.pip_video_enabled && !view.workspace.video_reduction_enabled);
    let faulty = UpdateSettings {
        pip_video_enabled: Some(false),
        ..settings()
    };
    assert_eq!(
        code(run(&server, "mira", faulty.clone()).await),
        Code::Denied
    );
    run(&server, "boss", faulty).await.unwrap();
    let (kind, data) = event(&mut socket).await;
    assert_eq!(kind, "workspace");
    assert_eq!(data.unwrap()["pipVideoEnabled"], false);
    assert_eq!(stored.allowed_email_domains, ["example.com"]);
    assert!(stored.addons.contains(&Addon::Notes) && stored.invite_only);
    let logged = "SELECT metadata FROM audit_log WHERE action = 'server.updateSettings'
        AND metadata ? 'maxCallParticipants'";
    let logged: Value = sqlx::query_scalar(logged)
        .fetch_one(server.state.pool())
        .await
        .unwrap();
    assert_eq!(logged["maxCallParticipants"], json!({"from": 10, "to": 50}));
    server.close().await;
}

/// Each query holds a connection, and the fixture's pool has twelve. If counting a guess took
/// a second one meanwhile, these would all wait for each other.
#[tokio::test(flavor = "multi_thread")]
async fn many_guesses_at_once_dont_stop_the_server() {
    let Some(server) = workspace().await else {
        return;
    };
    let (caller, _) = server.sign_in("stranger").await;
    let mut asked = tokio::task::JoinSet::new();
    for _ in 0..60 {
        let (state, caller) = (server.state.clone(), caller.clone());
        let args = json!({"code": "no such invite"});
        asked.spawn(async move { query(&state, &caller, InspectInvite::NAME, args).await });
    }
    let all = tokio::time::timeout(Duration::from_secs(20), asked.join_all());
    let all = all.await.expect("they wait for each other");
    let refused = all.into_iter().filter_map(|answer| answer.err());
    let refused: Vec<Code> = refused.map(|e| e.code()).collect();
    assert_eq!(refused, [Code::RateLimited; 50]);
    // Whoever is refused has used up a try, and so has somebody with a command.
    for _ in 0..10 {
        let wrong = run(&server, "stranger", redeem("no such invite")).await;
        assert_eq!(code(wrong), Code::NotFound);
    }
    let wrong = run(&server, "stranger", redeem("no such invite")).await;
    assert_eq!(code(wrong), Code::RateLimited);
    server.close().await;
}

/// Its channels would lose what the category denies, so this asks for as much as moving them.
#[tokio::test(flavor = "multi_thread")]
async fn a_category_with_channels_goes_only_by_whoever_may_move_them() {
    let Some(server) = workspace().await else {
        return;
    };
    let make = async |name: &str| {
        let made = run(&server, "owner", CreateCategory { name: name.into() });
        made.await.unwrap()
    };
    let (full, empty) = (make("full").await, make("empty").await);
    let hidden = CreateChannel {
        category: Some(full.clone()),
        ..text("hidden")
    };
    run(&server, "owner", hidden).await.unwrap();
    // Theo manages both categories, and nothing else.
    for category in [&full, &empty] {
        let theirs =
            format!("INSERT INTO overrides VALUES ('{category}', NULL, NULL, 'theo', 2, 0)");
        sql(&server, &theirs).await;
    }
    let delete = |category: &Id| DeleteCategory {
        category: category.clone(),
    };
    assert_eq!(
        code(run(&server, "theo", delete(&full)).await),
        Code::Denied
    );
    run(&server, "theo", delete(&empty)).await.unwrap();
    run(&server, "owner", delete(&full)).await.unwrap();
    server.close().await;
}

/// Whoever was removed knows the links that they made, and would let themselves in again.
#[tokio::test(flavor = "multi_thread")]
async fn links_stop_with_whoever_made_them() {
    let Some(server) = workspace().await else {
        return;
    };
    // Another owner, so that they may make invites.
    sql(
        &server,
        "UPDATE members SET owner = true WHERE user_id = 'theo'",
    )
    .await;
    let bound = CreateInvite {
        email: Some("sam@example.com".into()),
        ..invite(InviteKind::Code, "for-sam-alone")
    };
    run(&server, "theo", invite(InviteKind::Link, &link('a')))
        .await
        .unwrap();
    run(&server, "theo", bound).await.unwrap();
    run(&server, "owner", invite(InviteKind::Link, &link('b')))
        .await
        .unwrap();
    sql(
        &server,
        "UPDATE members SET owner = false WHERE user_id = 'theo'",
    )
    .await;
    run(&server, "owner", Kick { user: id("theo") })
        .await
        .unwrap();
    let back = run(&server, "theo", redeem(&link('a'))).await;
    assert_eq!(code(back), Code::Conflict);
    // Only one person can use the one for an address, and somebody else answers for the last one.
    let open = "SELECT count(*) FROM invites WHERE revoked_at IS NULL";
    assert_eq!(count(&server, open).await, 2);
    assert!(run(&server, "theo", redeem(&link('b'))).await.unwrap());
    server.close().await;
}
