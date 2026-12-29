use crate::world::{MINUTE, OWNER, PASSWORD, World};
use aulora_api::identity::{Confirm, GetMe, RecoverFactor, path};
use aulora_backend::recover_factor;
use serde_json::{Value, json};

const MIRA: &str = "mira@example.com";

#[tokio::test(flavor = "multi_thread")]
async fn a_factor_protects_once_a_code_confirmed_it() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let mira = world.account(MIRA).await;
    let enrolled = world
        .post_as(path::FACTOR_ENROLL, &mira, json!({}))
        .await
        .ok();
    assert!(
        enrolled
            .text("uri")
            .starts_with("otpauth://totp/Aulora:mira%40example.com?secret=")
    );
    // Nothing is asked yet, and a wrong code changes nothing.
    world.sign_in(MIRA, PASSWORD).await.ok().token();
    let wrong = json!({"code": "000000"});
    world
        .post_as(path::FACTOR_ENABLE, &mira, wrong)
        .await
        .refused("invalid");
    assert!(!world.me(&mira).await.factor);

    let app = world.protect(&mira).await;
    assert_eq!(app.codes.len(), 10);
    let me = world.me(&mira).await;
    assert!(me.factor && me.backup_codes_left == 10);
    // The secret and the codes are sealed.
    let row: (String, String) = sqlx::query_as("SELECT totp_secret, backup_codes FROM factors")
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    assert!(row.0.starts_with("aulora-sse-v1.") && row.1.starts_with("aulora-sse-v1."));
    // It can't be replaced while it is on.
    world
        .post_as(path::FACTOR_ENROLL, &mira, json!({}))
        .await
        .refused("conflict");

    let asked = world.sign_in(MIRA, PASSWORD).await.ok();
    assert_eq!(asked.body["type"], "factor");
    assert!(asked.body.get("token").is_none() && asked.cookie.is_none());
    let challenge = asked.text("challenge");
    let code = app.code(world.server.now());
    let token = world.answer(&challenge, &code).await.ok().token();
    assert!(world.works(&token).await);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_from_the_app_works_once() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let mira = world.account(MIRA).await;
    let app = world.protect(&mira).await;
    let challenge = async || world.sign_in(MIRA, PASSWORD).await.ok().text("challenge");
    let (one, two) = (challenge().await, challenge().await);
    let code = app.code(world.server.now());
    let (first, second) = tokio::join!(world.answer(&one, &code), world.answer(&two, &code));
    let mut statuses = [first.status, second.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 400]);
    // Also later in its window, and an older code after a newer one.
    let old = app.code(world.server.now() - 30_000);
    for used in [&code, &old] {
        let next = challenge().await;
        world.answer(&next, used).await.refused("invalid");
    }
    world.server.advance(30_000);
    let next = challenge().await;
    let fresh = app.code(world.server.now());
    world.answer(&next, &fresh).await.ok();
    // And a challenge works once.
    world.server.advance(30_000);
    let fresh = app.code(world.server.now());
    world
        .answer(&next, &fresh)
        .await
        .refused("sign_in_required");
    // Rewinding the used step in the database is refused.
    let rewind = world.sql("UPDATE factors SET used_step = 0").await;
    assert!(rewind.unwrap_err().contains("cannot become new again"));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_code_works_once_even_twice_at_once() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let mira = world.account(MIRA).await;
    let app = world.protect(&mira).await;
    let challenge = async || world.sign_in(MIRA, PASSWORD).await.ok().text("challenge");
    let (one, two) = (challenge().await, challenge().await);
    let code = &app.codes[0];
    let (first, second) = tokio::join!(world.answer(&one, code), world.answer(&two, code));
    let mut statuses = [first.status, second.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 400]);
    // Two different codes at once both count, and neither comes back.
    let (one, two) = (challenge().await, challenge().await);
    let typed = app.codes[1].to_uppercase();
    let (first, second) = tokio::join!(
        world.answer(&one, &typed),
        world.answer(&two, &app.codes[2])
    );
    let token = first.ok().token();
    second.ok();
    assert_eq!(world.me(&token).await.backup_codes_left, 7);

    let rotated = world
        .post_as(path::FACTOR_CODES, &token, json!({}))
        .await
        .ok();
    let codes: Vec<String> = serde_json::from_value(rotated.body["codes"].clone()).unwrap();
    assert_eq!(codes.len(), 10);
    let next = challenge().await;
    world.answer(&next, &app.codes[3]).await.refused("invalid");
    world.answer(&next, &codes[3]).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_codes_rest_the_factor_and_a_challenge_ends() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let mira = world.account(MIRA).await;
    let app = world.protect(&mira).await;
    let challenge = async || world.sign_in(MIRA, PASSWORD).await.ok().text("challenge");
    let first = challenge().await;
    for _ in 0..5 {
        world.answer(&first, "wrong-codes").await.refused("invalid");
    }
    // A new challenge doesn't help. The factor itself rests.
    let second = challenge().await;
    let limited = world.answer(&second, &app.code(world.server.now())).await;
    assert_eq!(limited.status, 429);
    assert_eq!(limited.body["retryAfterMs"], 15 * MINUTE);
    world.server.advance(15 * MINUTE);
    let late = app.code(world.server.now());
    world
        .answer(&second, &late)
        .await
        .refused("sign_in_required");

    let asked = world.sign_in(MIRA, PASSWORD).await.ok();
    let end = asked.body["expiresAt"].as_i64().unwrap();
    world.server.advance(end - world.server.now());
    let code = app.code(world.server.now());
    world
        .answer(&asked.text("challenge"), &code)
        .await
        .refused("sign_in_required");
    let asked = world.sign_in(MIRA, PASSWORD).await.ok();
    let end = asked.body["expiresAt"].as_i64().unwrap();
    world.server.advance(end - world.server.now() - 1);
    let code = app.code(world.server.now());
    world.answer(&asked.text("challenge"), &code).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_factor_itself_confirms_and_removes() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let mira = world.account(MIRA).await;
    // This session proved a password just now, and that was enough until here.
    let other = world.sign_in(MIRA, PASSWORD).await.ok().token();
    let app = world.protect(&mira).await;
    world
        .post_as(path::FACTOR_CODES, &other, json!({}))
        .await
        .refused("confirm_required");
    let password = Confirm::Password(PASSWORD.into());
    world.confirm(&other, password).await.refused("invalid");
    let change = json!({"current": PASSWORD, "password": "Second-pass-2"});
    world
        .post_as(path::PASSWORD, &other, change)
        .await
        .refused("confirm_required");

    let remove = |code: &str| world.post_as(path::FACTOR_REMOVE, &other, json!({"code": code}));
    remove("000000").await.refused("invalid");
    assert!(world.me(&mira).await.factor);
    remove(&app.code(world.server.now())).await.ok();
    assert!(!world.me(&mira).await.factor);
    assert!(world.letter(MIRA).await.subject.contains("removed"));
    world.sign_in(MIRA, PASSWORD).await.ok().token();
    // The grant was used up, and says why.
    let grants = "SELECT 1 FROM factor_removals r JOIN factor_verifications v ON v.id = r.proof
        WHERE r.used_at IS NOT NULL AND r.reason = 'authorized_removal' AND v.kind = 'code'";
    assert_eq!(world.sql(grants).await, Ok(1));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_database_keeps_a_factor_that_nobody_may_remove() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let mira = world.account(MIRA).await;
    world.protect(&mira).await;
    for sql in [
        "DELETE FROM factors",
        "UPDATE factors SET state = 'pending'",
        "UPDATE factors SET totp_secret = 'aulora-sse-v1.1.a.b'",
        "TRUNCATE factors",
        "DELETE FROM users",
    ] {
        assert!(world.sql(sql).await.is_err(), "{sql}");
    }
    assert!(world.me(&mira).await.factor);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_factor_is_recovered_by_an_owner_or_the_operator() {
    let Some((world, owner)) = World::new(&[]).await else {
        return;
    };
    let mira = world.account(MIRA).await;
    let theo = world.account("theo@example.com").await;
    world.protect(&mira).await;
    let user = world.user(&mira).await;
    let recover = RecoverFactor { user };
    world.command(&theo, &recover).await.refused("denied");
    world.server.advance(10 * MINUTE);
    world
        .command(&owner, &recover)
        .await
        .refused("confirm_required");
    world
        .confirm(&owner, Confirm::Password(PASSWORD.into()))
        .await
        .ok();
    // Not a way around their own factor.
    let own = RecoverFactor {
        user: world.user(&owner).await,
    };
    world.command(&owner, &own).await.refused("invalid");
    world.command(&owner, &recover).await.ok();
    assert!(!world.works(&mira).await);
    assert!(world.letter(MIRA).await.subject.contains("removed"));
    // The password is still needed.
    world.sign_in(MIRA, "wrong").await.refused("invalid");
    world.sign_in(MIRA, PASSWORD).await.ok().token();

    world
        .confirm(&owner, Confirm::Password(PASSWORD.into()))
        .await
        .ok();
    world.protect(&owner).await;
    let state = &world.server.state;
    assert!(recover_factor(state, "nobody@example.com").await.is_err());
    recover_factor(state, OWNER).await.unwrap();
    // Nobody wanted these devices gone, so they don't delete what somebody wrote there.
    let refused = world.query(&owner, &GetMe {}).await;
    assert_eq!((refused.status, refused.body.get("reason")), (401, None));
    world.sign_in(OWNER, PASSWORD).await.ok().token();
    let (mira, boss) = (Some(recover.user.to_string()), Some(own.user.to_string()));
    let expected = [
        (boss.clone(), mira, json!({"by": "owner"})),
        (None, boss, json!({"by": "operator"})),
    ];
    assert_eq!(world.log("factor.recover").await, expected);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_factor_that_came_unreadable_blocks_until_recovery() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let mira = world.account(MIRA).await;
    let user = world.user(&mira).await;
    let import = format!(
        "INSERT INTO factors (account, state, created_at) VALUES ('{user}', 'recovery_required', 1)"
    );
    world.sql(&import).await.unwrap();
    let blocked = world.sign_in(MIRA, PASSWORD).await;
    blocked.refused("denied");
    assert_eq!(blocked.body.get("token"), None::<&Value>);
    world.sign_in(MIRA, "wrong").await.refused("invalid");
    // Nor can a session from before enroll another one over it.
    world
        .post_as(path::FACTOR_ENROLL, &mira, json!({}))
        .await
        .refused("confirm_required");
    recover_factor(&world.server.state, MIRA).await.unwrap();
    world.sign_in(MIRA, PASSWORD).await.ok().token();
    world.server.close().await;
}
