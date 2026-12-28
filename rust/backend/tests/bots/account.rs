//! API tokens and the sessions that bots get for them.
use crate::{support::call, world::*};
use aulora_api::{Code, bots::*};
use aulora_backend::{execute, run_next};
use serde_json::json;

const MINUTE: i64 = 60_000;

#[tokio::test(flavor = "multi_thread")]
async fn a_token_is_shown_once_and_can_be_changed() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    for wrong in ["", "Bot ", "Bearer abt_x", "Bot abt_unknown"] {
        let (status, body) = http(&server, "POST", path::TOKEN, wrong, None).await;
        assert_eq!((status, &body["error"]), (401, &json!("invalid_token")));
    }
    let first = give_token(&server, &bot.id).await;
    let (status, body) = exchange(&server, &first).await;
    assert_eq!(status, 200);
    assert_eq!(body["botId"], json!(bot.id));
    assert_eq!(body["userId"], json!(bot.user));
    assert_eq!(body["name"], "Helper");
    assert_eq!(body["expiresAt"], server.now() + 60 * MINUTE);
    let session = body["token"].as_str().unwrap().to_owned();
    let hi = text("general", "hi");
    assert_eq!(order(&server, &session, &hi).await.0, 200);
    let hint = look(&server, &bot.id).await.token_hint.unwrap();
    assert!(first.ends_with(&hint) && hint.len() == 4);

    // The answer to a change can get lost. Asking again gives the same token.
    let second = token(TOKEN_PREFIX);
    let (admin, _) = server.sign_in("admin").await;
    let change = SetToken {
        bot: bot.id.clone(),
        token: second.clone(),
    };
    let change = call("change", server.now(), &change);
    for _ in 0..2 {
        execute(&server.state, &admin, &change).await.unwrap();
    }
    assert_eq!(exchange(&server, &first).await.0, 401);
    assert_eq!(order(&server, &session, &hi).await.0, 401);
    assert_eq!(exchange(&server, &second).await.0, 200);

    // A weak one, or one that another bot has.
    let other = run(&server, "admin", new_bot("Other")).await.unwrap();
    for (bad, expected) in [
        ("abt_short", Code::Invalid),
        (token(MCP_PREFIX).as_str(), Code::Invalid),
        (second.as_str(), Code::Conflict),
    ] {
        let bad = SetToken {
            bot: other.clone(),
            token: bad.into(),
        };
        assert_eq!(code(run(&server, "admin", bad).await), expected);
    }
    let (_, body) = exchange(&server, &second).await;
    let session = body["token"].as_str().unwrap().to_owned();
    let revoke = RevokeToken {
        bot: bot.id.clone(),
    };
    run(&server, "admin", revoke).await.unwrap();
    assert_eq!(exchange(&server, &second).await.0, 401);
    assert_eq!(order(&server, &session, &hi).await.0, 401);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_ends_after_an_hour_however_much_it_is_used() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let session = sign_in(&server, &bot.id).await;
    let hi = text("general", "hi");
    for _ in 0..5 {
        server.advance(11 * MINUTE);
        assert_eq!(order(&server, &session, &hi).await.0, 200);
    }
    server.advance(5 * MINUTE);
    assert_eq!(order(&server, &session, &hi).await.0, 401);
    // The usual cleanup takes it along.
    while run_next(&server.state).await.unwrap() {}
    let left = format!(
        "SELECT count(*) FROM sessions WHERE user_id = '{}' AND revoked_at IS NULL",
        bot.user
    );
    assert_eq!(count(&server, &left).await, 0);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_is_exchanged_sixty_times_a_minute() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let token = give_token(&server, &bot.id).await;
    for _ in 0..60 {
        assert_eq!(exchange(&server, &token).await.0, 200);
    }
    assert_eq!(
        exchange(&server, &token).await,
        (429, json!({"error": "rate_limited"}))
    );
    server.advance(MINUTE);
    assert_eq!(exchange(&server, &token).await.0, 200);
    server.close().await;
}

/// 1.x stored the same digest of the same token, in hexadecimal digits.
#[tokio::test(flavor = "multi_thread")]
async fn a_token_from_1x_goes_on_working() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let old = token(TOKEN_PREFIX);
    let imported = format!(
        "UPDATE bots SET token_hint = '1x1x',
            token_hash = decode(encode(sha256('{old}'::bytea), 'hex'), 'hex')
         WHERE id = '{}'",
        bot.id
    );
    sql(&server, &imported).await;
    assert_eq!(exchange(&server, &old).await.0, 200);
    server.close().await;
}
