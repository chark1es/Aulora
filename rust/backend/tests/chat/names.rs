//! Whom a message names, and who is allowed to call everybody.
use crate::world::*;
use aulora_api::{Code, access::*, chat::*};

fn mention(body: &str, mentions: Mentions) -> SendMessage {
    SendMessage {
        mentions,
        ..text("general", body)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_reaches_only_who_and_what_the_author_may_name() {
    let Some(server) = workspace().await else {
        return;
    };
    let history = Permissions::of(&[Permission::ReadHistory]).bits();
    let setup = format!(
        "INSERT INTO member_roles VALUES ('theo', 'team'), ('mod', 'team'), ('mira', 'team'),
            ('owner', 'quiet');
         INSERT INTO categories VALUES ('open', 'open', 0), ('mixed', 'mixed', 1), ('bare', 'b', 2);
         UPDATE channels SET category_id = 'open' WHERE id = 'random';
         UPDATE channels SET category_id = 'mixed' WHERE id IN ('general', 'secret');
         INSERT INTO overrides VALUES (NULL, 'general', NULL, 'mod', 0, {history})"
    );
    sql(&server, &setup).await;
    let wanted = Mentions {
        users: ids(&["owner", "nobody", "stranger", "theo", "owner"]),
        // Nobody can call a role that isn't mentionable, nor everyone by role.
        roles: ids(&["team", "quiet", "everyone", "missing"]),
        channels: ids(&["random", "secret", "direct", "missing"]),
        categories: ids(&["open", "mixed", "bare", "missing"]),
        everyone: false,
        here: false,
    };
    let sent = run(&server, "theo", mention("hey", wanted.clone()))
        .await
        .unwrap();
    let seen = look(&server, "mira", &sent).await.unwrap();
    let expected = Mentions {
        users: ids(&["owner", "theo"]),
        roles: ids(&["team"]),
        channels: ids(&["random", "direct"]),
        categories: ids(&["open", "bare"]),
        everyone: false,
        here: false,
    };
    assert_eq!(seen.mentions, expected);
    assert!(seen.mentions_me);
    // Never oneself, and through a role only whoever can read it: `mod` can't.
    let named = "SELECT user_id FROM message_mentions ORDER BY user_id";
    assert_eq!(strings(&server, named).await, ["mira", "owner"]);
    assert!(!look(&server, "theo", &sent).await.unwrap().mentions_me);

    // Someone in the private channel can name it, and its category.
    let sent = run(&server, "mira", mention("hey", wanted)).await.unwrap();
    let seen = look(&server, "theo", &sent).await.unwrap();
    assert_eq!(seen.mentions.channels, ids(&["random", "secret", "direct"]));
    assert_eq!(seen.mentions.categories, ids(&["open", "mixed", "bare"]));

    let crowd: Vec<String> = (0..501).map(|n| format!("x{n}")).collect();
    let crowd: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let refused = run(&server, "mira", naming("hey", &crowd)).await;
    assert_eq!(code(refused), Code::Invalid);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_some_people_call_everybody_and_not_too_often() {
    let Some(server) = workspace().await else {
        return;
    };
    let call = |everyone, here| Mentions {
        everyone,
        here,
        ..Mentions::default()
    };
    let flags = async |user: &str, message: SendMessage| {
        let sent = run(&server, user, message).await.unwrap();
        let mentions = look(&server, "owner", &sent).await.unwrap().mentions;
        (mentions.everyone, mentions.here)
    };
    let both = "@everyone @here";
    // Without the right the text is only a text.
    assert_eq!(
        flags("mira", mention(both, call(true, true))).await,
        (false, false)
    );
    // The flag and the words have to agree, and code isn't a call.
    let quoted = mention("`@everyone`", call(true, true));
    assert_eq!(flags("mod", quoted).await, (false, false));
    assert_eq!(
        flags("mod", mention(both, call(false, false))).await,
        (false, false)
    );
    assert_eq!(
        flags("mod", mention("@everyone", call(true, true))).await,
        (true, false)
    );
    // Not in a thread, although writing it there counts too.
    let root = say(&server, "mira", "general", "root").await;
    let threaded = SendMessage {
        mentions: call(true, true),
        ..reply(&root, both)
    };
    assert_eq!(flags("mod", threaded).await, (false, false));

    // That was the third time in a minute.
    let again = mention("@here", call(false, true));
    let refused = run(&server, "mod", again.clone()).await.unwrap_err();
    assert_eq!(refused.code(), Code::RateLimited);
    let message = refused.into_failure().message;
    assert!(message.contains("everyone too often"), "{message}");
    say(&server, "mod", "general", "a text without it").await;
    server.advance(60_000);
    assert_eq!(flags("mod", again).await, (false, true));

    // In a conversation there is nobody else to call, so it costs nothing.
    sql(&server, "INSERT INTO member_roles VALUES ('mira', 'mods')").await;
    for _ in 0..4 {
        let direct = SendMessage {
            channel: id("direct"),
            ..mention(both, call(true, true))
        };
        let sent = run(&server, "mira", direct).await.unwrap();
        let seen = look(&server, "theo", &sent).await.unwrap();
        assert!(!seen.mentions.everyone && !seen.mentions.here);
    }
    server.close().await;
}
