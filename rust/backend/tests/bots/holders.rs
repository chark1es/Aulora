//! What somebody holds of a bot stops when they go, or lose what the bot has.
use crate::{support::Fixture, world::*};
use aulora_api::{Code, Id, access::*, bots::*, identity::DeleteAccount};
use serde_json::json;

/// Another person who manages bots.
async fn manager(server: &Fixture, name: &str) {
    server.sign_in(name).await;
    let join = format!(
        "INSERT INTO members (user_id, owner, joined_at) VALUES ('{name}', false, 4);
         INSERT INTO member_roles VALUES ('{name}', 'bots')"
    );
    sql(server, &join).await;
}

/// This person makes a token for the bot. Returns it, and a session that a program got for it.
async fn token_of(server: &Fixture, user: &str, bot: &Id) -> (String, String) {
    let token = token(TOKEN_PREFIX);
    let command = SetToken {
        bot: bot.clone(),
        token: token.clone(),
    };
    run(server, user, command).await.unwrap();
    let (status, body) = exchange(server, &token).await;
    assert_eq!(status, 200, "{body}");
    (token, body["token"].as_str().unwrap().to_owned())
}

/// The answers to a program that begins, and to one that goes on.
async fn answers(server: &Fixture, (token, session): &(String, String)) -> (u16, u16) {
    let hi = text("general", "hi");
    (
        exchange(server, token).await.0,
        order(server, session, &hi).await.0,
    )
}

const WORKS: (u16, u16) = (200, 200);
const OVER: (u16, u16) = (401, 401);

#[tokio::test(flavor = "multi_thread")]
async fn whoever_goes_takes_no_bot_along() {
    let Some(server) = workspace().await else {
        return;
    };
    let other = talking(&server, "Other").await;
    let others = token_of(&server, "admin", &other.id).await;
    for name in ["nora", "sam", "kim"] {
        manager(&server, name).await;
        let bot = talking(&server, name).await;
        let own = token_of(&server, name, &bot.id).await;
        let deploy = Deploy {
            bot: bot.id.clone(),
            revision: 1,
        };
        run(&server, name, deploy).await.unwrap();
        // The deployment ended nothing. Both a program elsewhere and this server run it.
        assert_eq!(answers(&server, &own).await, WORKS);
        let runs = runner(&server, "GET", "desired", None).await.1;
        assert_eq!(runs["bots"][0]["botId"], json!(bot.id));

        let user = id(name);
        match name {
            "nora" => {
                let ban = BanUser {
                    user,
                    reason: None,
                    duration_ms: None,
                };
                run(&server, "owner", ban).await.unwrap();
            }
            "sam" => run(&server, "owner", Kick { user }).await.unwrap(),
            _ => run(&server, name, DeleteAccount {}).await.unwrap(),
        }
        assert_eq!(answers(&server, &own).await, OVER, "{name}");
        let runs = runner(&server, "GET", "desired", None).await.1;
        assert_eq!(runs, json!({"bots": []}), "{name}");
        let shown = look(&server, &bot.id).await;
        assert_eq!(shown.lost, [Lost::Token, Lost::Code], "{name}");
        assert_eq!((shown.token_hint, shown.deployed), (None, None));
        // The token that somebody else made is nobody's loss.
        assert_eq!(answers(&server, &others).await, WORKS, "{name}");
    }
    assert!(look(&server, &other.id).await.lost.is_empty());

    // Somebody says what the bot needs, and what it doesn't.
    let bots = ask(&server, "owner", Bots {}).await.unwrap();
    let bot = bots
        .iter()
        .find(|bot| bot.name == "sam")
        .unwrap()
        .id
        .clone();
    let new = token_of(&server, "admin", &bot).await;
    assert_eq!(answers(&server, &new).await, WORKS);
    assert_eq!(look(&server, &bot).await.lost, [Lost::Code]);
    let leave = Undeploy { bot: bot.clone() };
    run(&server, "admin", leave).await.unwrap();
    assert!(look(&server, &bot).await.lost.is_empty());
    assert_eq!(answers(&server, &new).await, WORKS);
    server.close().await;
}

/// Whoever goes can hand a bot over before, and it doesn't stop for a moment.
#[tokio::test(flavor = "multi_thread")]
async fn somebody_else_takes_over_what_runs() {
    let Some(server) = workspace().await else {
        return;
    };
    manager(&server, "nora").await;
    let bot = talking(&server, "Helper").await;
    let deploy = |revision| Deploy {
        bot: bot.id.clone(),
        revision,
    };
    let runs = async || runner(&server, "GET", "desired", None).await.1;
    assert_eq!(look(&server, &bot.id).await.deployed_by, None);
    run(&server, "nora", deploy(1)).await.unwrap();
    assert_eq!(look(&server, &bot.id).await.deployed_by, Some(id("nora")));
    let before = runs().await;
    run(&server, "admin", take_over(&bot.id, 1, Some("nora")))
        .await
        .unwrap();
    assert_eq!(look(&server, &bot.id).await.deployed_by, Some(id("admin")));
    run(&server, "owner", Kick { user: id("nora") })
        .await
        .unwrap();
    assert_eq!(runs().await, before);
    assert!(look(&server, &bot.id).await.lost.is_empty());
    server.close().await;
}

fn take_over(bot: &Id, revision: i64, holder: Option<&str>) -> TakeOver {
    TakeOver {
        bot: bot.clone(),
        revision,
        holder: holder.map(id),
    }
}

/// Whoever takes it over has looked at something that can be over by then.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_takes_over_what_has_changed_meanwhile() {
    let Some(server) = workspace().await else {
        return;
    };
    manager(&server, "nora").await;
    let bot = talking(&server, "Helper").await;
    let written = save(&bot.id, vec![file("a.ts", "x")]);
    assert_eq!(run(&server, "nora", written).await.unwrap(), 2);
    let deploy = |revision| Deploy {
        bot: bot.id.clone(),
        revision,
    };
    let now = async || {
        let bot = look(&server, &bot.id).await;
        (bot.deployed, bot.deployed_by)
    };
    let refused = async || {
        let before = now().await;
        let late = run(&server, "admin", take_over(&bot.id, 1, Some("nora"))).await;
        assert_eq!(code(late), Code::Conflict, "{before:?}");
        assert_eq!(now().await, before);
    };
    // A newer revision runs, or somebody has stopped it.
    run(&server, "nora", deploy(1)).await.unwrap();
    run(&server, "nora", deploy(2)).await.unwrap();
    refused().await;
    let stop = Undeploy {
        bot: bot.id.clone(),
    };
    run(&server, "nora", stop).await.unwrap();
    refused().await;
    assert_eq!(now().await, (None, None));
    // It is somebody else's by then.
    run(&server, "nora", deploy(1)).await.unwrap();
    run(&server, "owner", take_over(&bot.id, 1, Some("nora")))
        .await
        .unwrap();
    refused().await;
    // The answer got lost, and it goes out once more.
    run(&server, "owner", take_over(&bot.id, 1, Some("nora")))
        .await
        .unwrap();
    assert_eq!(now().await, (Some(1), Some(id("owner"))));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_loses_a_channel_loses_the_bot_that_reads_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let own = token_of(&server, "admin", &bot.id).await;
    run(&server, "owner", keep_out("random", &["admin"], &[]))
        .await
        .unwrap();
    assert_eq!(answers(&server, &own).await, OVER);
    assert_eq!(look(&server, &bot.id).await.lost, [Lost::Token]);

    // One that somebody else made goes on, whatever `admin` loses.
    let owners = token_of(&server, "owner", &bot.id).await;
    run(&server, "owner", keep_out("random", &[], &["admin"]))
        .await
        .unwrap();
    run(&server, "owner", keep_out("random", &["admin"], &[]))
        .await
        .unwrap();
    assert_eq!(answers(&server, &owners).await, WORKS);
    run(&server, "owner", keep_out("random", &[], &["admin"]))
        .await
        .unwrap();

    // A timeout ends by itself, and so it ends nothing.
    let own = token_of(&server, "admin", &bot.id).await;
    let timeout = TimeOut {
        user: id("admin"),
        duration_ms: Some(60_000),
    };
    run(&server, "owner", timeout).await.unwrap();
    assert_eq!(answers(&server, &own).await, WORKS);
    server.advance(60_000);

    // Somebody lets the bot into a channel of theirs. That is their decision, also later.
    let join = AddChannelMember {
        channel: id("secret"),
        user: bot.user.clone(),
    };
    run(&server, "owner", join).await.unwrap();
    run(&server, "owner", keep_out("general", &["mira"], &[]))
        .await
        .unwrap();
    assert_eq!(answers(&server, &own).await, WORKS);

    // A right that only the bot has left is as bad as a channel.
    let reactions = Permissions::of(&[Permission::AddReactions]);
    let less = SetRolePermissions {
        role: id("everyone"),
        permissions: Permissions::of(EVERYONE_MAY).without(reactions),
        before: None,
    };
    run(&server, "owner", less).await.unwrap();
    assert_eq!(answers(&server, &own).await, OVER);
    server.close().await;
}

/// The same for a bot that can't read a word, but opens files and joins calls.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_loses_a_channel_loses_the_bot_that_only_sees_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let connect = Permissions::of(&[Permission::Connect]);
    let stage = format!(
        "UPDATE roles SET permissions = permissions | {} WHERE id = 'everyone';
         INSERT INTO channels (id, kind, private, created_at) VALUES ('stage', 'voice', false, 1)",
        connect.bits()
    );
    sql(&server, &stage).await;
    let bot = talking(&server, "Helper").await;
    let reads = Permissions::of(&[Permission::ReadHistory]);
    let blind = TALKS.without(reads).with(connect);
    grant(&server, "admin", &bot.id, blind, None).await.unwrap();

    let own = token_of(&server, "admin", &bot.id).await;
    let block = keep_out("random", &["admin"], &[]);
    run(&server, "owner", block).await.unwrap();
    assert_eq!(answers(&server, &own).await, OVER);
    let open = keep_out("random", &[], &["admin"]);
    run(&server, "owner", open).await.unwrap();

    // They still see this one, and may not join its calls any more.
    let own = token_of(&server, "admin", &bot.id).await;
    let mute = SetOverrides {
        scope: Scope::Channel(id("stage")),
        overrides: vec![Override {
            target: Target::Member(id("admin")),
            allow: Permissions::NONE,
            deny: connect,
        }],
        before: None,
    };
    run(&server, "owner", mute).await.unwrap();
    assert_eq!(answers(&server, &own).await, OVER);
    server.close().await;
}

/// They still see and read everything there, and lose only one right.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_loses_a_right_in_one_channel_loses_the_bot_that_has_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let manage = Permissions::of(&[Permission::ManageMessages]);
    let moderator = format!(
        "UPDATE roles SET permissions = permissions | {} WHERE id = 'bots'",
        manage.bits()
    );
    sql(&server, &moderator).await;
    let (strong, weak) = (
        talking(&server, "Strong").await,
        talking(&server, "Weak").await,
    );
    grant(&server, "admin", &strong.id, TALKS.with(manage), None)
        .await
        .unwrap();
    let strong = token_of(&server, "admin", &strong.id).await;
    let weak = token_of(&server, "admin", &weak.id).await;
    let deny = SetOverrides {
        scope: Scope::Channel(id("random")),
        overrides: vec![Override {
            target: Target::Member(id("admin")),
            allow: Permissions::NONE,
            deny: manage,
        }],
        before: None,
    };
    run(&server, "owner", deny).await.unwrap();
    assert_eq!(answers(&server, &strong).await, OVER);
    assert_eq!(answers(&server, &weak).await, WORKS);
    server.close().await;
}

/// Somebody can hold a right in one channel only. What the bot was given over their head elsewhere
/// doesn't let them keep it there.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_had_a_right_in_one_channel_only_loses_the_bot_with_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let manage = Permissions::of(&[Permission::ManageChannels]);
    let exception = format!(
        "INSERT INTO overrides VALUES (NULL, 'random', NULL, 'admin', {}, 0)",
        manage.bits()
    );
    sql(&server, &exception).await;
    let bot = talking(&server, "Helper").await;
    let (token, session) = token_of(&server, "admin", &bot.id).await;
    let works = async || {
        let hi = text("random", "hi");
        (
            exchange(&server, &token).await.0,
            order(&server, &session, &hi).await.0,
        )
    };
    // `admin` may do that in this channel, and nowhere else.
    let rights = TALKS.with(manage);
    grant(&server, "owner", &bot.id, rights, Some(&["random"]))
        .await
        .unwrap();
    assert_eq!(works().await, WORKS);
    // Nobody loses anything by a new category, also when the server looks again.
    let new = CreateCategory {
        name: "News".into(),
    };
    run(&server, "owner", new).await.unwrap();
    assert_eq!(works().await, WORKS);
    let nobody = keep_out("general", &[], &[]);
    run(&server, "owner", nobody).await.unwrap();
    assert_eq!(works().await, WORKS);

    let clear = ClearOverride {
        scope: Scope::Channel(id("random")),
        target: Target::Member(id("admin")),
    };
    run(&server, "owner", clear).await.unwrap();
    assert_eq!(works().await, OVER);
    server.close().await;
}

/// The server began to compare more rights. What was noted until then says nothing about them.
#[tokio::test(flavor = "multi_thread")]
async fn an_update_that_compares_more_stops_no_bot_that_was_let_in() {
    let Some(server) = workspace().await else {
        return;
    };
    let manage = Permissions::of(&[Permission::ManageMessages]);
    let pin = Permissions::of(&[Permission::PinMessages]).bits();
    let moderator = format!(
        "UPDATE roles SET permissions = permissions | {} WHERE id = 'bots'",
        manage.bits()
    );
    sql(&server, &moderator).await;
    let strong = TALKS.with(manage);
    let bots = [
        talking(&server, "Invited").await,
        talking(&server, "Raised").await,
        talking(&server, "Around").await,
    ];
    let [invited, raised, around] = &bots;
    grant(
        &server,
        "owner",
        &invited.id,
        strong,
        Some(&["general", "secret"]),
    )
    .await
    .unwrap();
    grant(&server, "admin", &around.id, strong, None)
        .await
        .unwrap();
    let mut held = Vec::new();
    for bot in &bots {
        held.push(token_of(&server, "admin", &bot.id).await);
    }
    // Somebody let the first one into a private channel, and gave the second one a right that
    // `admin` has nowhere. The third one goes around what `admin` was denied in one channel.
    let before = format!(
        "INSERT INTO channel_members VALUES ('secret', '{invited}', 1);
         UPDATE members SET bot_grants = bot_grants | {pin} WHERE user_id = '{raised}';
         INSERT INTO overrides VALUES (NULL, 'random', NULL, 'admin', 0, {manage});
         UPDATE bot_holders SET beyond = ARRAY['channel:10485761:secret'] WHERE bot_id = '{first}';
         UPDATE bot_holders SET above = {pin} WHERE bot_id = '{second}'",
        invited = invited.user,
        raised = raised.user,
        manage = manage.bits(),
        first = invited.id,
        second = raised.id,
    );
    sql(&server, &before).await;
    sql(
        &server,
        include_str!("../../migrations/1704_bot_rights.sql"),
    )
    .await;
    drain(&server).await;
    assert_eq!(answers(&server, &held[0]).await, WORKS);
    assert_eq!(answers(&server, &held[1]).await, WORKS);
    assert_eq!(answers(&server, &held[2]).await, OVER);
    // Nor does a new channel, where the second one has its right again.
    let news = CreateChannel {
        kind: ChannelKind::Text,
        name: "news".into(),
        topic: None,
        category: None,
        private: false,
        members: vec![],
        roles: vec![],
        overrides: vec![],
    };
    run(&server, "owner", news).await.unwrap();
    assert_eq!(answers(&server, &held[1]).await, WORKS);
    server.close().await;
}

/// Before that, only channels were compared, and only where a bot could read.
#[tokio::test(flavor = "multi_thread")]
async fn an_update_compares_once_what_nobody_compared_before() {
    let Some(server) = workspace().await else {
        return;
    };
    let (seeing, known) = (
        talking(&server, "Seeing").await,
        talking(&server, "Known").await,
    );
    let bad = token_of(&server, "admin", &seeing.id).await;
    let good = token_of(&server, "admin", &known.id).await;
    let before = format!(
        "INSERT INTO channel_members VALUES ('secret', '{}', 1), ('secret', '{}', 1);
         UPDATE bot_holders SET looked = false;
         UPDATE bot_holders SET beyond = ARRAY['channel:10485761:secret'] WHERE bot_id = '{}'",
        seeing.user, known.user, known.id
    );
    sql(&server, &before).await;
    drain(&server).await;
    assert_eq!(answers(&server, &bad).await, OVER);
    assert_eq!(answers(&server, &good).await, WORKS);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_channel_shows_nobody_more_through_a_bot() {
    let Some(server) = workspace().await else {
        return;
    };
    let view = Permissions::of(&[Permission::ViewChannel]).bits();
    let closed = format!(
        "INSERT INTO categories VALUES ('staff', 'Staff', 0);
         INSERT INTO overrides VALUES ('staff', NULL, NULL, 'admin', 0, {view})"
    );
    sql(&server, &closed).await;
    let bot = talking(&server, "Helper").await;
    let own = token_of(&server, "admin", &bot.id).await;
    let make = |category: Option<&str>, private: bool, members: Vec<Id>| CreateChannel {
        kind: ChannelKind::Text,
        name: format!("news-{}-{private}", category.unwrap_or("all")),
        topic: None,
        category: category.map(id),
        private,
        members,
        roles: vec![],
        overrides: vec![],
    };
    // Everybody reads the first one, and the bot was let into the second.
    run(&server, "owner", make(None, false, vec![]))
        .await
        .unwrap();
    run(&server, "owner", make(None, true, vec![bot.user.clone()]))
        .await
        .unwrap();
    assert_eq!(answers(&server, &own).await, WORKS);
    // Nobody let it into this one, and `admin` would read there with it.
    run(&server, "owner", make(Some("staff"), false, vec![]))
        .await
        .unwrap();
    assert_eq!(answers(&server, &own).await, OVER);

    // Nor does a bot get eyes that whoever has its token doesn't have.
    grant(&server, "admin", &bot.id, TALKS, Some(&["general"]))
        .await
        .unwrap();
    let own = token_of(&server, "admin", &bot.id).await;
    let refused = grant(&server, "owner", &bot.id, TALKS, None).await;
    let failure = refused.unwrap_err().into_failure();
    assert_eq!(failure.code, Code::Denied);
    assert!(failure.message.contains("Make a new token"), "{failure:?}");
    assert_eq!(answers(&server, &own).await, WORKS);
    let owners = token_of(&server, "owner", &bot.id).await;
    grant(&server, "owner", &bot.id, TALKS, None).await.unwrap();
    assert_eq!(answers(&server, &owners).await, WORKS);
    server.close().await;
}

/// After an update or a move from 1.x nobody has looked yet who still belongs here.
#[tokio::test(flavor = "multi_thread")]
async fn the_server_looks_once_at_what_was_there_before() {
    let Some(server) = workspace().await else {
        return;
    };
    let (gone, here) = (
        talking(&server, "Gone").await,
        talking(&server, "Here").await,
    );
    let theirs = token_of(&server, "admin", &gone.id).await;
    let own = token_of(&server, "admin", &here.id).await;
    let before = format!(
        "UPDATE bot_holders SET beyond = NULL, above = NULL;
         UPDATE bot_holders SET user_id = 'former' WHERE bot_id = '{}'",
        gone.id
    );
    sql(&server, &before).await;
    drain(&server).await;
    assert_eq!(answers(&server, &theirs).await, OVER);
    assert_eq!(answers(&server, &own).await, WORKS);
    let unseen = "SELECT count(*) FROM bot_holders WHERE beyond IS NULL AND lost_at IS NULL";
    assert_eq!(count(&server, unseen).await, 0);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_manages_bots_gets_a_mail_when_one_needs_them() {
    let mail = [
        ("RESEND_API_KEY", "synthetic"),
        ("AULORA_EMAIL_FROM", "Aulora <aulora@team.example>"),
    ];
    let Some(server) = workspace_with(&mail).await else {
        return;
    };
    manager(&server, "nora").await;
    sql(
        &server,
        "INSERT INTO accounts (user_id, email, name, created_at)
            SELECT id, id || '@example.com', id, 1 FROM users
            WHERE id IN ('owner', 'admin', 'mira', 'nora')",
    )
    .await;
    let bots = [talking(&server, "One").await, talking(&server, "Two").await];
    for bot in &bots {
        token_of(&server, "nora", &bot.id).await;
    }
    let letters = "SELECT count(*) FROM jobs WHERE kind = 'mail.send'";
    assert_eq!(count(&server, letters).await, 0);
    run(&server, "owner", Kick { user: id("nora") })
        .await
        .unwrap();
    // One letter about both bots, to the owner and to `admin`.
    assert_eq!(count(&server, letters).await, 2);
    // Once nobody has to do anything any more, it isn't sent.
    for bot in bots {
        run(&server, "admin", RevokeToken { bot: bot.id })
            .await
            .unwrap();
    }
    drain(&server).await;
    assert_eq!(count(&server, letters).await, 0);
    server.close().await;
}
