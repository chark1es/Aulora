//! Who may do what with a bot, and what it can never be given.
use crate::{
    support::{Socket, call},
    world::*,
};
use aulora_api::{
    COMMAND, Client, Code, Id, MAX_CLIENT_FRAME, MAX_LARGE_FRAME, Server, SessionOver, access::*,
    bots::*, chat::*,
};
use aulora_backend::{execute, query};
use serde_json::{Value, json};
use sqlx::postgres::PgListener;
use std::time::Duration;

#[tokio::test(flavor = "multi_thread")]
async fn nothing_works_without_the_right_for_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = run(&server, "admin", new_bot("Helper")).await.unwrap();
    let commands = [
        ("bots.create", json!({"name": "x", "language": "python"})),
        ("bots.update", json!({"bot": bot, "name": "x"})),
        ("bots.switch", json!({"bot": bot, "enabled": true})),
        (
            "bots.set_grants",
            json!({"bot": bot, "grants": "0", "channels": null}),
        ),
        ("bots.save_files", json!({"bot": bot})),
        ("bots.set_env", json!({"bot": bot})),
        ("bots.deploy", json!({"bot": bot, "revision": 1})),
        (
            "bots.take_over",
            json!({"bot": bot, "revision": 1, "holder": null}),
        ),
        ("bots.undeploy", json!({"bot": bot})),
        ("bots.restart", json!({"bot": bot})),
        (
            "bots.set_token",
            json!({"bot": bot, "token": token(TOKEN_PREFIX)}),
        ),
        ("bots.revoke_token", json!({"bot": bot})),
        ("bots.delete", json!({"bot": bot})),
        (
            "bots.create_mcp_token",
            json!({"name": "x", "scope": "read", "bots": null, "days": 7,
                "token": token(MCP_PREFIX)}),
        ),
        ("bots.revoke_mcp_token", json!({"id": "x"})),
    ];
    let queries = [
        ("bots.list", json!({})),
        ("bots.revisions", json!({"bot": bot})),
        ("bots.source", json!({"bot": bot})),
        ("bots.logs", json!({"bot": bot})),
        ("bots.runner", json!({})),
        ("bots.mcp_tokens", json!({})),
    ];
    for user in ["mira", "stranger"] {
        let (caller, _) = server.sign_in(user).await;
        for (name, args) in &commands {
            let call = aulora_api::Call {
                op: id("op"),
                epoch: server.now(),
                name: (*name).into(),
                args: args.clone(),
            };
            let refused = execute(&server.state, &caller, &call).await;
            assert_eq!(code(refused), Code::Denied, "{user} {name}");
        }
        for (name, args) in &queries {
            let refused = query(&server.state, &caller, name, args.clone()).await;
            assert_eq!(code(refused), Code::Denied, "{user} {name}");
        }
        let (_, token) = server.sign_in(user).await;
        let mut socket = server.connect(&token).await;
        socket.subscribe("bots", None).await;
        assert!(matches!(socket.next().await, Some(Server::Closed { .. })));
    }
    // Every member can label a message.
    let users = vec![look(&server, &bot).await.user, id("mira")];
    let names = BotNames { users };
    let found = ask(&server, "mira", names.clone()).await.unwrap();
    assert_eq!((found.len(), found[0].name.as_str()), (1, "Helper"));
    let refused = ask(&server, "stranger", names).await;
    assert_eq!(code(refused), Code::Denied);
    let unchanged = look(&server, &bot).await;
    assert_eq!((unchanged.revision, unchanged.enabled), (1, false));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_bot_can_do_nothing() {
    let Some(server) = workspace().await else {
        return;
    };
    let (admin, _) = server.sign_in("admin").await;
    // The same operation twice at once is one bot.
    let create = call("create", server.now(), &new_bot(" Helper "));
    let (one, two) = tokio::join!(
        execute(&server.state, &admin, &create),
        execute(&server.state, &admin, &create)
    );
    let made: Id = serde_json::from_value(one.unwrap()).unwrap();
    assert_eq!(json!(made), two.unwrap());
    let bot = look(&server, &made).await;
    assert_eq!(bot.name, "Helper");
    assert_eq!(bot.user.as_str(), format!("bot_{made}"));
    assert!(!bot.enabled && bot.grants.is_empty() && bot.deployed.is_none());
    assert!(bot.token_hint.is_none() && bot.limited_to.is_none());
    let members = ask(&server, "mira", Members { after: None }).await.unwrap();
    let member = members.items.iter().find(|m| m.user == bot.user).unwrap();
    assert!(member.bot && member.roles.is_empty());
    assert_eq!(member.nickname.as_deref(), Some("Helper"));

    // Switched on it still holds nothing, whatever everyone may do.
    switch(&server, &made, true).await;
    let session = sign_in(&server, &made).await;
    let (status, _) = order(&server, &session, &text("general", "hi")).await;
    assert_eq!(status, 404);
    let read = History {
        channel: id("general"),
        from: Anchor::Newest,
        limit: None,
    };
    assert_eq!(question(&server, &session, &read).await.0, 404);
    let list = Members { after: None };
    assert_eq!(question(&server, &session, &list).await.0, 403);

    for (bad, expected) in [
        ("", Code::Invalid),
        ("two\nlines", Code::Invalid),
        ("x".repeat(33).as_str(), Code::Invalid),
        ("hELPER", Code::Conflict),
    ] {
        let refused = run(&server, "admin", new_bot(bad)).await;
        assert_eq!(code(refused), expected, "{bad:?}");
    }
    for n in 1..MAX_BOTS {
        run(&server, "admin", new_bot(&n.to_string()))
            .await
            .unwrap();
    }
    let refused = run(&server, "admin", new_bot("one more")).await;
    assert_eq!(code(refused), Code::Conflict);

    let rename = |name: &str| UpdateBot {
        bot: made.clone(),
        name: Some(name.into()),
        description: Some(" Waves. ".into()),
        before_name: None,
        before_description: None,
    };
    assert_eq!(
        code(run(&server, "admin", rename("7")).await),
        Code::Conflict
    );
    run(&server, "admin", rename("helper")).await.unwrap();
    let bot = look(&server, &made).await;
    assert_eq!(bot.name, "helper");
    assert_eq!(bot.description.as_deref(), Some("Waves."));
    let members = MembersById {
        users: vec![bot.user],
    };
    let member = ask(&server, "mira", members).await.unwrap().remove(0);
    assert_eq!(member.nickname.as_deref(), Some("helper"));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_gives_a_bot_more_than_they_hold() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = run(&server, "admin", new_bot("Helper")).await.unwrap();
    // Not even an owner, one by one and hidden among others.
    for permission in Permission::ALL {
        if !BLOCKED.contains(*permission) {
            continue;
        }
        let wanted = TALKS.with(Permissions::of(&[*permission]));
        let refused = grant(&server, "owner", &bot, wanted, None).await;
        assert_eq!(code(refused), Code::Invalid, "{permission:?}");
    }
    let strong = TALKS.with(Permissions::of(&[Permission::ManageMessages]));
    let refused = grant(&server, "admin", &bot, strong, None).await;
    assert_eq!(code(refused), Code::Denied);
    // What a moderator calls it stays when its permissions are saved.
    sql(
        &server,
        "UPDATE members SET nickname = 'Robo' WHERE bot_grants IS NOT NULL",
    )
    .await;
    grant(&server, "admin", &bot, TALKS, None).await.unwrap();
    assert_eq!(look(&server, &bot).await.grants, TALKS);
    let robo = "SELECT count(*) FROM members m JOIN profiles p ON p.user_id = m.user_id
        WHERE m.nickname = 'Robo' AND p.bot_name = 'Helper'";
    assert_eq!(count(&server, robo).await, 1);

    // A channel that one can't see can't be found out or handed over.
    for hidden in ["secret", "missing"] {
        let refused = grant(&server, "admin", &bot, TALKS, Some(&["general", hidden])).await;
        assert_eq!(code(refused), Code::NotFound, "{hidden}");
    }
    grant(&server, "owner", &bot, strong, Some(&["general", "secret"]))
        .await
        .unwrap();

    // The bot is stronger than `admin` now. Its code and its token would be a
    // way around that.
    let refused = [
        run(&server, "admin", save(&bot, vec![file("a.ts", "x")]))
            .await
            .map(drop),
        run(&server, "admin", set(&bot, "KEY", "x")).await.map(drop),
        deploy(&server, &bot, 1).await,
        run(
            &server,
            "admin",
            SetToken {
                bot: bot.clone(),
                token: token(TOKEN_PREFIX),
            },
        )
        .await,
        grant(&server, "admin", &bot, strong, None).await,
    ];
    for refused in refused {
        assert_eq!(code(refused), Code::Denied);
    }
    // Taking rights away is always possible, and a hidden channel can stay.
    grant(&server, "admin", &bot, TALKS, Some(&["secret", "general"]))
        .await
        .unwrap();
    run(&server, "admin", set(&bot, "KEY", "x")).await.unwrap();
    server.close().await;
}

/// A bot gets as much as somebody in the room. So whoever can't read there gets neither
/// its token nor its code nor what it prints, also as an owner.
#[tokio::test(flavor = "multi_thread")]
async fn two_managers_do_not_undo_what_a_bot_may() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = run(&server, "owner", new_bot("Helper")).await.unwrap();
    let send = Permissions::of(&[Permission::SendMessages]);
    let react = Permissions::of(&[Permission::AddReactions]);
    let here = || Some(vec![id("general")]);
    let give = |now: (Permissions, Option<Vec<Id>>), seen: (Permissions, Option<Vec<Id>>)| {
        let before = Some(Granted {
            grants: seen.0,
            channels: seen.1,
        });
        SetGrants {
            bot: bot.clone(),
            grants: now.0,
            channels: now.1,
            before,
        }
    };
    let none = Permissions::NONE;
    let both = send.with(react);
    run(&server, "owner", give((both, here()), (none, None)))
        .await
        .unwrap();
    // One takes a right away, and the old list of another one would give it back.
    run(&server, "owner", give((send, here()), (both, here())))
        .await
        .unwrap();
    let late = run(&server, "owner", give((both, None), (both, here()))).await;
    assert_eq!(code(late), Code::Conflict);
    let late = run(&server, "owner", give((send, Some(vec![])), (send, None))).await;
    assert_eq!(code(late), Code::Conflict);
    run(&server, "owner", give((none, here()), (send, here())))
        .await
        .unwrap();
    let rename = |name: &str, before: &str| UpdateBot {
        bot: bot.clone(),
        name: Some(name.into()),
        before_name: Some(before.into()),
        description: None,
        before_description: None,
    };
    run(&server, "owner", rename("Porter", "Helper"))
        .await
        .unwrap();
    let late = run(&server, "owner", rename("Guide", "Helper")).await;
    assert_eq!(code(late), Code::Conflict);
    server.close().await;
}

/// What a bot may do in every channel of a large workspace, before and after.
#[tokio::test(flavor = "multi_thread")]
async fn the_longest_lists_of_channels_fit_into_one_command() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = run(&server, "owner", new_bot("Helper")).await.unwrap();
    // As many as there can be, with IDs as long as real ones.
    sql(
        &server,
        "INSERT INTO channels (id, kind, private, created_at)
         SELECT md5(n::text), 'text', false, 1 FROM generate_series(1, 5000) n",
    )
    .await;
    let all: Vec<Id> = ask(&server, "owner", Channels { after: None })
        .await
        .unwrap()
        .channels
        .into_iter()
        .map(|channel| channel.id)
        .collect();
    let mut all: std::collections::BTreeSet<Id> = all.into_iter().collect();
    while all.len() < 5000 {
        let after = all.last().cloned();
        let page = ask(&server, "owner", Channels { after }).await.unwrap();
        assert!(!page.channels.is_empty());
        all.extend(page.channels.into_iter().map(|channel| channel.id));
    }
    let all: Vec<Id> = all.into_iter().take(5000).collect();
    let give = |channels: Vec<Id>, before: Option<Granted>| SetGrants {
        bot: bot.clone(),
        grants: TALKS,
        channels: Some(channels),
        before,
    };
    run(&server, "owner", give(all.clone(), None))
        .await
        .unwrap();
    let before = Granted {
        grants: TALKS,
        channels: Some(all.clone()),
    };
    let fewer = give(all[1..].to_vec(), Some(before));
    let (_, token) = server.sign_in("owner").await;
    let command = serde_json::to_value(call("fewer", server.now(), &fewer)).unwrap();
    let size = command.to_string().len();
    assert!(
        (MAX_CLIENT_FRAME..MAX_LARGE_FRAME).contains(&size),
        "{size}"
    );
    let bearer = format!("Bearer {token}");
    let answer = http(&server, "POST", COMMAND, &bearer, Some(command)).await;
    assert_eq!(answer, (200, Value::Null));
    assert_eq!(places(&server, &bot).await.unwrap().len(), 4999);
    assert_eq!(look(&server, &bot).await.limited_to, Some(4999));
    server.close().await;
}

/// Somebody has to see the list to take rights away again.
#[tokio::test(flavor = "multi_thread")]
async fn the_list_of_bots_fits_into_an_answer_however_many_channels_they_have() {
    let Some(server) = workspace().await else {
        return;
    };
    for n in 0..MAX_BOTS {
        let bot = run(&server, "admin", new_bot(&format!("Bot {n}"))).await;
        bot.unwrap();
    }
    sql(
        &server,
        "INSERT INTO channels (id, kind, private, created_at)
            SELECT md5(n::text), 'text', false, 1 FROM generate_series(1, 4900) n;
         INSERT INTO bot_channels
            SELECT m.user_id, c.id FROM members m, channels c
            WHERE m.bot_grants IS NOT NULL AND length(c.id) = 32;
         UPDATE members SET bot_scoped = true WHERE bot_grants IS NOT NULL",
    )
    .await;
    let bots = ask(&server, "admin", Bots {}).await.unwrap();
    assert_eq!(bots.len(), MAX_BOTS);
    assert!(bots.iter().all(|bot| bot.limited_to == Some(4900)));
    let (_, token) = server.sign_in("admin").await;
    let mut socket = server.connect(&token).await;
    let stream = open(&mut socket, "bots").await.to_string().len();
    let answer = serde_json::to_string(&bots).unwrap().len();
    // The smallest limit that anything has here.
    assert!(
        answer.max(stream) < MAX_CLIENT_FRAME,
        "{answer} and {stream}"
    );
    let all = places(&server, &bots[0].id).await.unwrap();
    assert_eq!(all.len(), 4900);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_reads_a_channel_through_a_bot() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let new_token = || SetToken {
        bot: bot.id.clone(),
        token: token(TOKEN_PREFIX),
    };
    let logs = || Logs {
        bot: bot.id.clone(),
        limit: None,
    };
    let write = |text: &str| save(&bot.id, vec![file("a.ts", text)]);
    let runs = async |user: &str, revision| {
        let bot = bot.id.clone();
        run(&server, user, Deploy { bot, revision }).await
    };
    // Outside of every private place nothing is in the way.
    run(&server, "admin", new_token()).await.unwrap();
    run(&server, "admin", write("1")).await.unwrap();
    runs("admin", 2).await.unwrap();
    let quote = async || {
        let report = json!({"botId": bot.id, "status": "crashed", "message": "quoted words"});
        runner(&server, "POST", "report", Some(report)).await;
        let line = json!({"stream": "stdout", "text": "quoted words", "at": server.now()});
        let lines = json!({"botId": bot.id, "lines": [line]});
        runner(&server, "POST", "logs", Some(lines)).await;
    };
    quote().await;
    assert_eq!(ask(&server, "admin", logs()).await.unwrap().len(), 1);

    let join = format!(
        "INSERT INTO channel_members VALUES ('secret', '{}', 1)",
        bot.user
    );
    sql(&server, &join).await;
    let refused = async |user: &str| {
        let refused = [
            run(&server, user, new_token()).await,
            run(&server, user, write("2")).await.map(drop),
            run(&server, user, set(&bot.id, "KEY", "x")).await.map(drop),
            runs(user, 1).await,
            ask(&server, user, logs()).await.map(drop),
        ];
        for refused in refused {
            let failure = refused.unwrap_err().into_failure();
            assert_eq!(failure.code, Code::Denied);
            assert!(failure.message.contains("where you can't"), "{failure:?}");
            // Whoever may not know of the channel doesn't learn its name.
            assert!(!failure.message.contains("secret"), "{failure:?}");
        }
        let bots = ask(&server, user, Bots {}).await.unwrap();
        let said = bots[0].status_message.clone().unwrap_or_default();
        assert!(!said.contains("quoted words"), "{said}");
        let (_, token) = server.sign_in(user).await;
        let mut socket = server.connect(&token).await;
        let list = open(&mut socket, "bots").await.to_string();
        assert!(!list.contains("quoted words"), "{list}");
    };
    refused("admin").await;
    // The owner is in that channel.
    assert_eq!(ask(&server, "owner", logs()).await.unwrap().len(), 1);
    let said = look(&server, &bot.id).await.status_message;
    assert_eq!(said.as_deref(), Some("quoted words"));
    run(&server, "owner", new_token()).await.unwrap();
    run(&server, "owner", write("3")).await.unwrap();
    quote().await;

    // The same goes for one that everybody but the caller can read.
    sql(
        &server,
        "DELETE FROM channel_members WHERE channel_id = 'secret'",
    )
    .await;
    run(&server, "owner", keep_out("random", &["admin"], &[]))
        .await
        .unwrap();
    refused("admin").await;
    // One that is off is as good as on, because anybody can switch it on again.
    switch(&server, &bot.id, false).await;
    refused("admin").await;
    run(&server, "owner", keep_out("random", &[], &["admin"]))
        .await
        .unwrap();
    run(&server, "admin", new_token()).await.unwrap();
    run(&server, "owner", keep_out("random", &["admin"], &[]))
        .await
        .unwrap();

    // Everything that stops it still works.
    let id = || bot.id.clone();
    run(&server, "admin", RevokeToken { bot: id() })
        .await
        .unwrap();
    run(&server, "admin", Undeploy { bot: id() }).await.unwrap();
    switch(&server, &bot.id, false).await;
    run(&server, "admin", DeleteBot { bot: id() })
        .await
        .unwrap();
    server.close().await;
}

/// Whoever made a bot may have kept its token.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_gives_a_bot_eyes_where_they_have_none() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let blind = TALKS.without(Permissions::of(&[Permission::ReadHistory]));
    grant(&server, "admin", &bot.id, blind, None).await.unwrap();
    let join = format!(
        "INSERT INTO channel_members VALUES ('secret', '{}', 1)",
        bot.user
    );
    sql(&server, &join).await;
    let refused = grant(&server, "admin", &bot.id, TALKS, None).await;
    assert_eq!(code(refused), Code::Denied);
    grant(&server, "owner", &bot.id, TALKS, None).await.unwrap();
    // Less is always possible, and then not everything again.
    let general: &[&str] = &["general"];
    grant(&server, "admin", &bot.id, TALKS, Some(general))
        .await
        .unwrap();
    let refused = grant(&server, "admin", &bot.id, TALKS, None).await;
    assert_eq!(code(refused), Code::Denied);
    assert_eq!(places(&server, &bot.id).await, Some(vec![id("general")]));
    // Without its messages, a channel still has files, and it says who is in there.
    let refused = grant(&server, "admin", &bot.id, blind, None).await;
    assert_eq!(code(refused), Code::Denied);
    server.close().await;
}

/// Files need only that somebody sees the channel, and calls only that they may join.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_gets_at_files_or_into_calls_through_a_bot() {
    let Some(server) = workspace().await else {
        return;
    };
    let (view, connect) = (Permission::ViewChannel, Permission::Connect);
    let bits = |permission| Permissions::of(&[permission]).bits();
    let closed = format!(
        "UPDATE roles SET permissions = permissions | {c} WHERE id = 'everyone';
         INSERT INTO channels (id, kind, private, created_at) VALUES
            ('leads', 'text', false, 1), ('stage', 'voice', false, 1);
         INSERT INTO overrides VALUES (NULL, 'leads', NULL, 'admin', 0, {v}),
            (NULL, 'stage', NULL, 'admin', 0, {c})",
        c = bits(connect),
        v = bits(view),
    );
    sql(&server, &closed).await;
    let both = Permissions::of(&[view, connect]);
    for (closed, only) in [("leads", view), ("stage", connect)] {
        let bot = run(&server, "admin", new_bot(closed)).await.unwrap();
        // Not a word can be read with it.
        let refused = grant(&server, "admin", &bot, both, Some(&[closed])).await;
        // A channel that one can't see can't be named either.
        let expected = if only == view {
            Code::NotFound
        } else {
            Code::Denied
        };
        assert_eq!(code(refused), expected, "{closed}");
        let refused = grant(&server, "admin", &bot, both, None).await;
        assert_eq!(code(refused), Code::Denied, "{closed}");
        // Somebody who may do it all gives it to the bot, and still not to `admin`.
        grant(&server, "owner", &bot, both, Some(&["general", closed]))
            .await
            .unwrap();
        let new_token = || SetToken {
            bot: bot.clone(),
            token: token(TOKEN_PREFIX),
        };
        let refused = [
            run(&server, "admin", new_token()).await,
            deploy(&server, &bot, 1).await,
            run(&server, "admin", set(&bot, "KEY", "x")).await.map(drop),
        ];
        for refused in refused {
            assert_eq!(code(refused), Code::Denied, "{closed}");
        }
        grant(&server, "admin", &bot, both, Some(&["general"]))
            .await
            .unwrap();
        run(&server, "admin", new_token()).await.unwrap();
    }
    server.close().await;
}

/// Somebody can have a right in the workspace and not in one channel. A bot isn't kept out there by
/// what is denied to people.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_uses_a_right_through_a_bot_where_they_lack_it() {
    let Some(server) = workspace().await else {
        return;
    };
    // The second one says whether there is something to read with it.
    let compared = [
        (Permission::ViewScheduledCalls, true),
        (Permission::ManageMessages, true),
        (Permission::ManageChannels, false),
        (Permission::PinMessages, false),
        (Permission::MuteMembers, false),
        // Owners hold this one only by a role, and may still give it to anybody.
        (Permission::ModerateAudio, false),
    ];
    let all: Vec<Permission> = compared.iter().map(|(right, _)| *right).collect();
    let all = Permissions::of(&all);
    let posts = Permissions::of(&[Permission::SendMessages]);
    let denied = format!(
        "UPDATE roles SET permissions = permissions | {} WHERE id = 'bots';
         INSERT INTO overrides VALUES (NULL, 'random', NULL, 'admin', 0, {})",
        all.bits(),
        all.with(posts).bits(),
    );
    sql(&server, &denied).await;
    let view = Permissions::of(&[Permission::ViewChannel]);
    for (right, shows) in compared {
        let bot = run(&server, "admin", new_bot(&format!("{right:?}")))
            .await
            .unwrap();
        let rights = view.with(Permissions::of(&[right]));
        let refused = grant(&server, "admin", &bot, rights, None).await;
        assert_eq!(code(refused), Code::Denied, "{right:?}");
        grant(&server, "owner", &bot, rights, None).await.unwrap();
        let new_token = || SetToken {
            bot: bot.clone(),
            token: token(TOKEN_PREFIX),
        };
        let refused = [
            run(&server, "admin", new_token()).await,
            deploy(&server, &bot, 1).await,
        ];
        for refused in refused {
            assert_eq!(code(refused), Code::Denied, "{right:?}");
        }
        let logs = Logs {
            bot: bot.clone(),
            limit: None,
        };
        let log = ask(&server, "admin", logs).await;
        assert_eq!(log.is_err(), shows, "{right:?}");
        run(&server, "owner", new_token()).await.unwrap();
        grant(&server, "admin", &bot, rights, Some(&["general"]))
            .await
            .unwrap();
        run(&server, "admin", new_token()).await.unwrap();
    }
    // A bot may post where they only read.
    let bot = talking(&server, "Speaker").await;
    give_token(&server, &bot.id).await;
    server.close().await;
}

/// Deleting a category opens its channels to those whom it kept out.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_manages_a_category_through_a_bot() {
    let Some(server) = workspace().await else {
        return;
    };
    let manage = Permissions::of(&[Permission::ManageChannels]);
    let closed = format!(
        "UPDATE roles SET permissions = permissions | {m} WHERE id = 'bots';
         INSERT INTO categories VALUES ('staff', 'Staff', 0);
         INSERT INTO overrides VALUES ('staff', NULL, NULL, 'admin', 0, {m})",
        m = manage.bits(),
    );
    sql(&server, &closed).await;
    let bot = run(&server, "admin", new_bot("Helper")).await.unwrap();
    let rights = TALKS.with(manage);
    // Its list of channels says nothing about categories.
    let general: &[&str] = &["general"];
    let refused = grant(&server, "admin", &bot, rights, Some(general)).await;
    assert_eq!(code(refused), Code::Denied);
    grant(&server, "owner", &bot, rights, Some(general))
        .await
        .unwrap();
    let new_token = || SetToken {
        bot: bot.clone(),
        token: token(TOKEN_PREFIX),
    };
    let refused = run(&server, "admin", new_token()).await;
    assert_eq!(code(refused), Code::Denied);
    grant(&server, "admin", &bot, TALKS, Some(general))
        .await
        .unwrap();
    run(&server, "admin", new_token()).await.unwrap();
    server.close().await;
}

/// A log can quote conversations, boards and files that the bot leaves for whoever comes next.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_gets_a_bot_next_finds_an_empty_log() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    deploy(&server, &bot.id, 1).await.unwrap();
    let quote = async || {
        let report = json!({"botId": bot.id, "status": "crashed", "message": "quoted words"});
        runner(&server, "POST", "report", Some(report)).await;
        let line = json!({"stream": "stdout", "text": "quoted words", "at": server.now()});
        let lines = json!({"botId": bot.id, "lines": [line]});
        runner(&server, "POST", "logs", Some(lines)).await;
    };
    let left = async || {
        let logs = Logs {
            bot: bot.id.clone(),
            limit: None,
        };
        let lines = ask(&server, "owner", logs).await.unwrap().len();
        (lines, look(&server, &bot.id).await.status_message.is_some())
    };
    quote().await;
    // `admin` runs its program already.
    give_token(&server, &bot.id).await;
    assert_eq!(left().await, (1, true));
    give_token_as(&server, "owner", &bot.id).await;
    assert_eq!(left().await, (0, false));
    // Both of them hold something now.
    quote().await;
    give_token_as(&server, "owner", &bot.id).await;
    assert_eq!(left().await, (1, true));
    server.close().await;
}

/// Whoever limits a bot takes everything elsewhere away, also in a private channel that still
/// has it among its people.
#[tokio::test(flavor = "multi_thread")]
async fn a_limited_bot_sees_no_private_channel_outside() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let join = format!(
        "INSERT INTO channel_members VALUES ('secret', '{}', 1)",
        bot.user
    );
    sql(&server, &join).await;
    let session = sign_in_as(&server, "owner", &bot.id).await;
    let secret = GetChannel {
        channel: id("secret"),
    };
    assert_eq!(question(&server, &session, &secret).await.0, 200);
    grant(&server, "admin", &bot.id, TALKS, Some(&["general"]))
        .await
        .unwrap();
    assert_eq!(question(&server, &session, &secret).await.0, 404);
    let own = SetToken {
        bot: bot.id,
        token: token(TOKEN_PREFIX),
    };
    run(&server, "admin", own).await.unwrap();
    server.close().await;
}

/// Whoever writes to a bot writes to those who run it, and to nobody who comes later.
#[tokio::test(flavor = "multi_thread")]
async fn a_bot_with_another_key_or_program_leaves_what_was_said_before() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let talk = async |user: &str, others: &[&str]| {
        let mut users: Vec<Id> = others.iter().map(|other| id(other)).collect();
        users.push(bot.user.clone());
        let open = OpenDirect {
            group: users.len() > 1,
            users,
        };
        run(&server, user, open).await.unwrap()
    };
    let history = |channel: &Id| History {
        channel: channel.clone(),
        from: Anchor::Newest,
        limit: None,
    };
    let seen = async |user: &str, channel: &Id| {
        let channel = GetChannel {
            channel: channel.clone(),
        };
        ask(&server, user, channel).await.unwrap()
    };
    let session = sign_in(&server, &bot.id).await;
    let old = talk("mira", &[]).await;
    let own = talk("admin", &[]).await;
    let group = talk("mira", &["owner"]).await;
    for channel in [&old, &group] {
        run(&server, "mira", text(channel.as_str(), "before"))
            .await
            .unwrap();
        assert_eq!(question(&server, &session, &history(channel)).await.0, 200);
    }

    // `admin` isn't in two of them.
    let session = sign_in(&server, &bot.id).await;
    for channel in [&old, &group] {
        assert_eq!(question(&server, &session, &history(channel)).await.0, 404);
    }
    assert_eq!(question(&server, &session, &history(&own)).await.0, 200);
    drain(&server).await;
    for channel in [&old, &group] {
        let messages = ask(&server, "mira", history(channel))
            .await
            .unwrap()
            .messages;
        assert_eq!(messages[0].body.as_deref(), Some("before"));
        let line = messages[1].system.as_ref().unwrap();
        assert_eq!(line.kind, "bot.token");
        assert_eq!(line.target.as_ref(), Some(&bot.user));
        assert_eq!(messages[1].author, id("admin"));
        assert_eq!(messages.len(), 2);
    }
    // Its name still stands over the conversation, and nobody writes to it in vain.
    let shown = seen("mira", &old).await;
    assert!(shown.archived && shown.people.contains(&bot.user));
    let refused = run(&server, "mira", text(old.as_str(), "Hello?")).await;
    assert_eq!(code(refused), Code::Denied);
    // The others in the group go on without it.
    let shown = seen("mira", &group).await;
    assert!(!shown.archived && !shown.people.contains(&bot.user));
    run(&server, "owner", text(group.as_str(), "It left"))
        .await
        .unwrap();
    assert!(!seen("admin", &own).await.archived);

    // The next word begins another one, and what is said there reaches it.
    let next = talk("mira", &[]).await;
    assert_ne!(next, old);
    assert_eq!(talk("mira", &[]).await, next);
    assert_ne!(talk("mira", &["owner"]).await, group);
    run(&server, "mira", text(next.as_str(), "again"))
        .await
        .unwrap();
    let (status, found) = question(&server, &session, &history(&next)).await;
    assert_eq!(
        (status, &found["messages"][0]["body"]),
        (200, &json!("again"))
    );

    // Writing code changes nothing yet. Another program does.
    let written = save(&bot.id, vec![file("a.ts", "x")]);
    run(&server, "admin", written).await.unwrap();
    assert_eq!(question(&server, &session, &history(&next)).await.0, 200);
    deploy(&server, &bot.id, 2).await.unwrap();
    assert_eq!(question(&server, &session, &history(&next)).await.0, 404);
    drain(&server).await;
    let messages = ask(&server, "mira", history(&next)).await.unwrap().messages;
    assert_eq!(messages[1].system.as_ref().unwrap().kind, "bot.code");

    // So does reading at all, if it couldn't before.
    let blind = TALKS.without(Permissions::of(&[Permission::ReadHistory]));
    grant(&server, "admin", &bot.id, blind, None).await.unwrap();
    let last = talk("mira", &[]).await;
    run(&server, "mira", text(last.as_str(), "unread"))
        .await
        .unwrap();
    grant(&server, "admin", &bot.id, TALKS, None).await.unwrap();
    assert_eq!(question(&server, &session, &history(&last)).await.0, 404);
    server.close().await;
}

/// Every device of whoever is named here checks all of its streams, so nobody is named who
/// has nothing to do with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_bot_that_leaves_bothers_nobody_outside() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    for (users, group) in [(vec![], false), (vec![id("owner")], true)] {
        let users = users.into_iter().chain([bot.user.clone()]).collect();
        run(&server, "mira", OpenDirect { users, group })
            .await
            .unwrap();
    }
    let own = format!(
        "SELECT count(*) FROM stream_events WHERE stream = 'user:{}' AND kind = 'own'",
        bot.user
    );
    assert_eq!(count(&server, &own).await, 0);
    give_token(&server, &bot.id).await;
    // It is told itself which conversations it still has.
    assert_eq!(count(&server, &own).await, 1);
    let mut news = PgListener::connect_with(server.state.pool()).await.unwrap();
    news.listen("aulora").await.unwrap();
    drain(&server).await;
    let (mut checks, mut streams) = (vec![], vec![]);
    let pause = Duration::from_millis(500);
    while let Ok(wake) = tokio::time::timeout(pause, news.recv()).await {
        let wake: Value = serde_json::from_str(wake.unwrap().payload()).unwrap();
        // Without a name it would be everybody.
        checks.extend(wake.get("access").cloned());
        streams.extend(wake["stream"].as_str().map(str::to_owned));
    }
    // It holds a connection, and the end of the test waits for all of them.
    drop(news);
    // One conversation is closed for `mira`. The group goes on as it was.
    assert_eq!(checks, [json!("mira")]);
    // And it did say something, to those who are in there.
    assert!(streams.contains(&"user:owner".to_owned()), "{streams:?}");
    for outside in ["workspace", "user:admin"] {
        assert!(!streams.contains(&outside.to_owned()), "{streams:?}");
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_stays_within_its_channels_and_grants() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let session = sign_in(&server, &bot.id).await;
    let say = async |channel: &str| order(&server, &session, &text(channel, "hi")).await.0;
    assert_eq!(say("general").await, 200);
    // It isn't in this one, and choosing the channel doesn't put it there.
    assert_eq!(say("secret").await, 404);
    let channels: &[&str] = &["random", "secret"];
    grant(&server, "owner", &bot.id, TALKS, Some(channels))
        .await
        .unwrap();
    assert_eq!(say("general").await, 404);
    assert_eq!(say("secret").await, 404);
    assert_eq!(say("random").await, 200);
    sql(
        &server,
        &format!(
            "INSERT INTO channel_members VALUES ('secret', '{}', 1)",
            bot.user
        ),
    )
    .await;
    assert_eq!(say("secret").await, 200);

    // An override can take from a bot, and never give to it.
    let send = Permissions::of(&[Permission::SendMessages]).bits();
    let manage = Permissions::of(&[Permission::ManageMessages]).bits();
    sql(
        &server,
        &format!(
            "INSERT INTO overrides VALUES (NULL, 'random', NULL, '{}', {manage}, {send})",
            bot.user
        ),
    )
    .await;
    assert_eq!(say("random").await, 403);
    let sent = run(&server, "mira", text("random", "mine")).await.unwrap();
    let delete = Delete { message: sent.id };
    assert_eq!(order(&server, &session, &delete).await.0, 403);

    // What only a person does.
    let open = OpenDirect {
        users: vec![id("mira")],
        group: false,
    };
    assert_eq!(order(&server, &session, &open).await.0, 403);
    let gone = aulora_api::identity::DeleteAccount {};
    let (status, body) = order(&server, &session, &gone).await;
    assert_eq!((status, &body["code"]), (403, &json!("confirm_required")));
    // A person can still talk to it.
    let open = OpenDirect {
        users: vec![bot.user],
        group: false,
    };
    run(&server, "mira", open).await.unwrap();
    server.close().await;
}

/// Subscribes and reads the snapshot, up to `Ready`.
async fn open(socket: &mut Socket, stream: &str) -> Value {
    socket.subscribe(stream, None).await;
    let Some(Server::Snapshot { data, .. }) = socket.next().await else {
        panic!("no snapshot of {stream}");
    };
    assert!(matches!(socket.next().await, Some(Server::Ready { .. })));
    data
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_that_is_switched_off_or_deleted_stops_at_once() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let api_token = give_token(&server, &bot.id).await;
    let (_, body) = exchange(&server, &api_token).await;
    let session = body["token"].as_str().unwrap().to_owned();
    let (status, sent) = order(&server, &session, &text("general", "I was here")).await;
    assert_eq!(status, 200);
    let mut program = server.connect(&session).await;
    open(&mut program, "chat:general").await;
    // Someone watches the list meanwhile.
    let (_, token) = server.sign_in("admin").await;
    let mut admin = server.connect(&token).await;
    let list: BotsSnapshot = serde_json::from_value(open(&mut admin, "bots").await).unwrap();
    assert!(list.bots[0].enabled && list.runner.hosting && !list.runner.online);

    switch(&server, &bot.id, false).await;
    run(&server, "mira", text("general", "a secret"))
        .await
        .unwrap();
    assert_eq!(
        program.next().await,
        Some(Server::SignInRequired {
            reason: Some(SessionOver::Ended)
        })
    );
    assert_eq!(program.next().await, None);
    let refused = order(&server, &session, &text("general", "x")).await;
    assert_eq!(refused.0, 401);
    assert_eq!(
        exchange(&server, &api_token).await,
        (403, json!({"error": "bot_disabled"}))
    );
    let Some(Server::Event { data, .. }) = admin.next().await else {
        panic!("no event");
    };
    let change: BotChange = serde_json::from_value(data.unwrap()).unwrap();
    assert!(!change.bot.unwrap().enabled);

    // The API token works again, and the old session doesn't.
    switch(&server, &bot.id, true).await;
    assert_eq!(exchange(&server, &api_token).await.0, 200);
    let refused = order(&server, &session, &text("general", "x")).await;
    assert_eq!(refused.0, 401);

    let gone = DeleteBot {
        bot: bot.id.clone(),
    };
    run(&server, "admin", gone.clone()).await.unwrap();
    assert_eq!(exchange(&server, &api_token).await.0, 401);
    assert_eq!(code(run(&server, "admin", gone).await), Code::NotFound);
    for left in [
        "SELECT count(*) FROM members WHERE bot_grants IS NOT NULL",
        "SELECT count(*) FROM bot_files",
        "SELECT count(*) FROM bot_revisions",
        "SELECT count(*) FROM bot_channels",
    ] {
        assert_eq!(count(&server, left).await, 0, "{left}");
    }
    // What it wrote stays, with its name. The name itself is free again.
    let found = MessagesById {
        messages: vec![serde_json::from_value(sent["id"].clone()).unwrap()],
    };
    let found = ask(&server, "mira", found).await.unwrap();
    assert_eq!(found[0].body.as_deref(), Some("I was here"));
    let users = vec![found[0].author.clone()];
    let names = ask(&server, "mira", BotNames { users }).await.unwrap();
    assert_eq!(names[0].name, "Helper");
    run(&server, "admin", new_bot("Helper")).await.unwrap();
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manager_who_loses_the_right_stops_seeing_bots() {
    let Some(server) = workspace().await else {
        return;
    };
    let (_, token) = server.sign_in("admin").await;
    let mut admin = server.connect(&token).await;
    open(&mut admin, "bots").await;
    let unassign = UnassignRole {
        user: id("admin"),
        role: id("bots"),
    };
    run(&server, "owner", unassign).await.unwrap();
    run(&server, "owner", new_bot("Later")).await.unwrap();
    assert!(matches!(
        admin.next().await,
        Some(Server::Closed { error, .. }) if error.code == Code::Denied
    ));
    assert!(admin.quiet(Duration::from_millis(300)).await);
    admin
        .send(&Client::Subscribe {
            stream: "bots".into(),
            cursor: Some(0),
        })
        .await;
    assert!(matches!(admin.next().await, Some(Server::Closed { .. })));
    server.close().await;
}

/// The log says who did what, and never a secret.
#[tokio::test(flavor = "multi_thread")]
async fn the_log_names_what_changed_and_no_value() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = run(&server, "admin", new_bot("Helper")).await.unwrap();
    let api_token = give_token(&server, &bot).await;
    let secret = "synthetic-value";
    run(&server, "admin", set(&bot, "KEY", secret))
        .await
        .unwrap();
    run(&server, "admin", save(&bot, vec![file("lib.ts", secret)]))
        .await
        .unwrap();
    deploy(&server, &bot, 3).await.unwrap();
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_log WHERE actor = 'admin' ORDER BY action")
            .fetch_all(server.state.pool())
            .await
            .unwrap();
    assert_eq!(
        actions,
        [
            "bot.create",
            "bot.deploy",
            "bot.env",
            "bot.files",
            "bot.token.rotate"
        ]
    );
    for table in [
        "audit_log",
        "bots",
        "bot_files",
        "bot_revisions",
        "receipts",
        "stream_events",
        "sessions",
    ] {
        for secret in [secret, api_token.as_str()] {
            let found = format!("SELECT count(*) FROM {table} t WHERE t::text LIKE '%{secret}%'");
            assert_eq!(count(&server, &found).await, 0, "{table}");
        }
    }
    server.close().await;
}
