use crate::world::{MINUTE, OWNER, PASSWORD, TOKEN, World};
use aulora_api::identity::{RevokeOthers, path};
use aulora_backend::recover_factor;
use serde_json::json;

const MIRA: &str = "mira@example.com";

#[tokio::test(flavor = "multi_thread")]
async fn nobody_joins_before_there_is_an_owner_and_mail() {
    let Some(world) = World::unclaimed(&[]).await else {
        return;
    };
    world.register(MIRA).await.refused("conflict");
    let setup = world.get(path::SETUP).await.body;
    assert_eq!(setup, json!({"claimed": false, "complete": false}));
    let owner = world.claim(TOKEN).await.ok().token();
    // D7: an owner isn't enough. A relay must have accepted mail.
    world.register(MIRA).await.refused("conflict");
    *world.net.mail_down.lock().unwrap() = true;
    world.test_mail(&owner).await.refused("conflict");
    let setup = world.get(path::SETUP).await.body;
    assert_eq!(
        (&setup["claimed"], &setup["complete"]),
        (&json!(true), &json!(false))
    );
    world.register(MIRA).await.refused("conflict");
    *world.net.mail_down.lock().unwrap() = false;
    world.test_mail(&owner).await.ok();
    let setup = world.get(path::SETUP).await.body;
    assert_eq!(
        (&setup["claimed"], &setup["complete"]),
        (&json!(true), &json!(true))
    );
    // What the page for signing in shows, and nothing else about the workspace.
    let shown = setup["workspace"].as_object().unwrap();
    let mut keys: Vec<&str> = shown.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["description", "iconSeed", "logo", "name"]);
    assert!(shown["name"].is_string() && shown["logo"] == false);
    world.register(MIRA).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_exists_only_after_the_mailed_code() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let proof = world
        .register(" Mira@Example.COM ")
        .await
        .ok()
        .text("proof");
    assert_eq!(world.count("accounts").await, 1);
    let letter = world.letter(MIRA).await;
    let code = letter.code().unwrap();
    // Eight digits can be guessed, so their digest needs the server's key.
    let digests: Vec<Vec<u8>> = sqlx::query_scalar("SELECT code_hash FROM email_proofs")
        .fetch_all(world.server.state.pool())
        .await
        .unwrap();
    assert_eq!(digests.len(), 1);
    assert!(digests[0].starts_with(b"aulora-mac-v1.1."));
    // Nor does a limit tell which addresses were typed.
    let keys: Vec<String> =
        sqlx::query_scalar("SELECT key FROM rate_limits WHERE key LIKE 'mail:%'")
            .fetch_all(world.server.state.pool())
            .await
            .unwrap();
    assert!(!keys.is_empty());
    assert!(
        keys.iter()
            .all(|key| key.starts_with("mail:aulora-mac-v1.1."))
    );
    // The code alone, or the secret alone, opens nothing.
    world.verify("guess", &code).await.refused("invalid");
    world.verify(&proof, "00000000x").await.refused("invalid");
    let token = world.verify(&proof, &code).await.ok().token();
    let me = world.me(&token).await;
    assert_eq!((me.email.as_str(), me.email_verified), (MIRA, true));
    assert!(me.has_password && !me.factor);
    world.verify(&proof, &code).await.refused("invalid");
    // The token is random, so a plain digest of it is enough.
    let plain = "SELECT token_hash FROM sessions WHERE length(token_hash) <> 32";
    assert_eq!(world.sql(plain).await, Ok(0));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_taken_address_looks_like_a_free_one() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    world.account(MIRA).await;
    let taken = world.register(MIRA).await.ok();
    let free = world.register("theo@example.com").await.ok();
    let shape = |body: &serde_json::Value| -> Vec<String> {
        body.as_object().unwrap().keys().cloned().collect()
    };
    assert_eq!(shape(&taken.body), shape(&free.body));
    assert_eq!(taken.body["expiresAt"], free.body["expiresAt"]);
    world.drain().await;
    let letters = world.take_letters();
    assert_eq!(letters.len(), 2);
    let mine = letters.iter().find(|letter| letter.to == MIRA).unwrap();
    assert_eq!(mine.code(), None);
    assert!(mine.text.contains("already has one"));
    // Asking for the code again looks the same too, and gives none.
    for proof in [taken.text("proof"), free.text("proof")] {
        world.post(path::RESEND, json!({"proof": proof})).await.ok();
    }
    world.drain().await;
    let again = world.take_letters();
    assert_eq!(again.iter().filter(|l| l.code().is_some()).count(), 1);
    assert_eq!(again.len(), 2);
    for code in ["00000000", "12345678"] {
        world
            .verify(&taken.text("proof"), code)
            .await
            .refused("invalid");
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_dies_after_five_tries_and_at_its_time() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let wrong = |code: &str| {
        if code == "11111111" {
            "22222222"
        } else {
            "11111111"
        }
    };
    let proof = world.register(MIRA).await.ok().text("proof");
    let code = world.letter(MIRA).await.code().unwrap();
    for _ in 0..5 {
        world.verify(&proof, wrong(&code)).await.refused("invalid");
    }
    world.verify(&proof, &code).await.refused("invalid");
    // No code would work any more, so there is no new one, and the answer says what to do.
    let again = world.post(path::RESEND, json!({"proof": proof})).await;
    again.refused("conflict");
    assert!(again.text("message").contains("Start again"));
    world.drain().await;
    assert!(world.take_letters().is_empty());
    // Before that, a new code doesn't bring new tries.
    let proof = world.register(MIRA).await.ok().text("proof");
    let code = world.letter(MIRA).await.code().unwrap();
    for _ in 0..4 {
        world.verify(&proof, wrong(&code)).await.refused("invalid");
    }
    world.post(path::RESEND, json!({"proof": proof})).await.ok();
    let code = world.letter(MIRA).await.code().unwrap();
    world.verify(&proof, wrong(&code)).await.refused("invalid");
    world.verify(&proof, &code).await.refused("invalid");

    let answer = world.register(MIRA).await.ok();
    let (proof, end) = (
        answer.text("proof"),
        answer.body["expiresAt"].as_i64().unwrap(),
    );
    let code = world.letter(MIRA).await.code().unwrap();
    world.server.advance(end - world.server.now());
    world.verify(&proof, &code).await.refused("invalid");

    let answer = world.register(MIRA).await.ok();
    let (proof, end) = (
        answer.text("proof"),
        answer.body["expiresAt"].as_i64().unwrap(),
    );
    let code = world.letter(MIRA).await.code().unwrap();
    world.server.advance(end - world.server.now() - 1);
    world.verify(&proof, &code).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_at_once_make_one_account_and_one_session() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let proof = world.register(MIRA).await.ok().text("proof");
    let code = world.letter(MIRA).await.code().unwrap();
    let (one, two) = tokio::join!(world.verify(&proof, &code), world.verify(&proof, &code));
    assert_eq!(
        [one.status, two.status]
            .iter()
            .filter(|s| **s == 200)
            .count(),
        1
    );
    assert_eq!(world.count("sessions").await, 2);

    // Two registrations of one address, both with a good code.
    const THEO: &str = "theo@example.com";
    let first = world.register(THEO).await.ok().text("proof");
    let first_code = world.letter(THEO).await.code().unwrap();
    let second = world.register(THEO).await.ok().text("proof");
    let second_code = world.letter(THEO).await.code().unwrap();
    let (one, two) = tokio::join!(
        world.verify(&first, &first_code),
        world.verify(&second, &second_code)
    );
    let mut statuses = [one.status, two.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    assert_eq!(world.count("accounts").await, 3);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_passwords_and_unknown_people_look_the_same() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    world.account(MIRA).await;
    world
        .sql("UPDATE accounts SET password_hash = NULL WHERE email = 'owner@example.com'")
        .await
        .unwrap();
    let wrong = world.sign_in(MIRA, "wrong password").await;
    assert_eq!(wrong.status, 400);
    for (email, password) in [
        ("nobody@example.com", PASSWORD),
        (OWNER, PASSWORD),
        ("not an address", PASSWORD),
        (MIRA, ""),
    ] {
        let answer = world.sign_in(email, password).await;
        assert_eq!((answer.status, &answer.body), (wrong.status, &wrong.body));
    }
    world.sign_in(MIRA, PASSWORD).await.ok();
    // Someone who is blocked learns nothing either.
    world
        .sql("UPDATE users SET disabled_at = 1 WHERE id = (SELECT user_id FROM accounts WHERE email = 'mira@example.com')")
        .await
        .unwrap();
    let blocked = world.sign_in(MIRA, PASSWORD).await;
    assert_eq!((blocked.status, blocked.body), (wrong.status, wrong.body));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn guesses_are_counted_for_every_address_alike() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    world.account(MIRA).await;
    // A right password in between starts the count again.
    for _ in 0..3 {
        for _ in 0..4 {
            world.sign_in(MIRA, "wrong").await.refused("invalid");
        }
        world.sign_in(MIRA, PASSWORD).await.ok();
    }
    world.server.advance(10 * MINUTE);
    for email in [MIRA, "nobody@example.com"] {
        for _ in 0..10 {
            world.sign_in(email, "wrong").await.refused("invalid");
        }
        let limited = world.sign_in(email, PASSWORD).await;
        assert_eq!(limited.status, 429);
        assert!(limited.body["retryAfterMs"].as_u64().unwrap() > 0);
    }
    // One address of the network that tries many accounts.
    let mut statuses = vec![];
    for i in 0..15 {
        let email = format!("person{i}@example.com");
        statuses.push(world.sign_in(&email, "wrong").await.status);
    }
    assert!(statuses.contains(&429));
    world.server.close().await;
}

/// From the crypto crate's fixtures, made by Better Auth for this password.
const OLD_PASSWORD: &str = "correct horse battery";
const OLD_HASH: &str = "4bea8f2b18ff7d8cbc9896467467ccff:6ab2ca6c6c2b40e0711f5a3c8bbb08284dc8feb8c3cfb569b646f116aca1847421d295c95d89a7f1ebab2f993bafb9563b415635cc4c91955e6efdb9baefbd18";

#[tokio::test(flavor = "multi_thread")]
async fn a_hash_from_1x_works_and_is_replaced() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    world.account(MIRA).await;
    let import = format!("UPDATE accounts SET password_hash = '{OLD_HASH}' WHERE email = '{MIRA}'");
    world.sql(&import).await.unwrap();
    world
        .sign_in(MIRA, "Correct horse battery")
        .await
        .refused("invalid");
    let kept = "SELECT 1 FROM accounts WHERE password_hash LIKE '$argon2id$%' AND email = 'mira@example.com'";
    assert_eq!(world.sql(kept).await, Ok(0));
    world.sign_in(MIRA, OLD_PASSWORD).await.ok();
    assert_eq!(world.sql(kept).await, Ok(1));
    world.sign_in(MIRA, OLD_PASSWORD).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_the_password_ends_the_other_sessions() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let token = world.account(MIRA).await;
    let other = world.sign_in(MIRA, PASSWORD).await.ok().token();
    let change = |current: &str, password: &str| {
        let wire = json!({"current": current, "password": password});
        world.post_as(path::PASSWORD, &token, wire)
    };
    change("wrong", "Second-pass-2").await.refused("invalid");
    change(PASSWORD, "short").await.refused("invalid");
    assert!(world.works(&other).await);
    change(PASSWORD, "Second-pass-2").await.ok();
    assert!(world.works(&token).await && !world.works(&other).await);
    assert!(world.letter(MIRA).await.subject.contains("changed"));
    world.sign_in(MIRA, PASSWORD).await.refused("invalid");
    world.sign_in(MIRA, "Second-pass-2").await.ok();

    // Two changes from the same password: one wins.
    let (one, two) = tokio::join!(
        change("Second-pass-2", "Third-pass-3"),
        change("Second-pass-2", "Fourth-pass-4")
    );
    let won = [one.status, two.status]
        .iter()
        .filter(|s| **s == 200)
        .count();
    assert_eq!(won, 1);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_can_flood_a_mailbox() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let forgot = || world.post(path::RESET, json!({"email": MIRA}));
    let mut sent = 0;
    for _ in 0..12 {
        for answer in [world.register(MIRA).await, forgot().await] {
            sent += u32::from(answer.status == 200);
        }
        world.server.advance(MINUTE);
    }
    // Five at once, and then one every ten minutes, whatever they are for.
    assert_eq!(sent, 6);
    world.server.close().await;
}

pub(crate) async fn forgot(world: &World, email: &str) -> String {
    world.post(path::RESET, json!({"email": email})).await.ok();
    world.letter(email).await.token().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reset_works_once_and_ends_every_session() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let session = world.account(MIRA).await;
    let unknown = json!({"email": "nobody@example.com"});
    world.post(path::RESET, unknown).await.ok();
    world.drain().await;
    assert!(world.take_letters().is_empty());

    let token = forgot(&world, MIRA).await;
    let finish = |token: &str, password: &str| {
        world.post(
            path::RESET_FINISH,
            json!({"token": token, "password": password}),
        )
    };
    finish("guess", "Second-pass-2").await.refused("invalid");
    // A bad password doesn't use up the link.
    finish(&token, "short").await.refused("invalid");
    assert!(world.works(&session).await);
    let (one, two) = tokio::join!(
        finish(&token, "Second-pass-2"),
        finish(&token, "Third-pass-3")
    );
    let won = [one.status, two.status]
        .iter()
        .filter(|s| **s == 200)
        .count();
    assert_eq!(won, 1);
    finish(&token, "Fourth-pass-4").await.refused("invalid");
    assert!(!world.works(&session).await);
    world.sign_in(MIRA, PASSWORD).await.refused("invalid");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reset_ends_with_its_hour_and_with_a_newer_password() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    world.account(MIRA).await;
    let finish = |token: String| {
        let wire = json!({"token": token, "password": PASSWORD});
        world.post(path::RESET_FINISH, wire)
    };
    let token = forgot(&world, MIRA).await;
    // The job made the link at this very moment.
    world.server.advance(60 * MINUTE);
    finish(token).await.refused("invalid");
    let token = forgot(&world, MIRA).await;
    world.server.advance(60 * MINUTE - 1);
    finish(token).await.ok();
    world.drain().await;
    world.take_letters();

    // Two links are out. Using one ends the other.
    let first = forgot(&world, MIRA).await;
    let second = forgot(&world, MIRA).await;
    finish(second).await.ok();
    finish(first).await.refused("invalid");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reset_never_clears_the_second_factor() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let session = world.account(MIRA).await;
    let app = world.protect(&session).await;
    let waiting = world.sign_in(MIRA, PASSWORD).await.ok().text("challenge");
    let token = forgot(&world, MIRA).await;
    let wire = json!({"token": token, "password": "Second-pass-2"});
    let answer = world.post(path::RESET_FINISH, wire).await.ok();
    // It signs nobody in.
    assert!(answer.body.is_null() && answer.cookie.is_none());
    assert_eq!(
        world
            .sql("SELECT 1 FROM factors WHERE state = 'verified'")
            .await,
        Ok(1)
    );
    // A sign-in with the old password that only lacked the code is over.
    let code = app.code(world.server.now());
    world
        .answer(&waiting, &code)
        .await
        .refused("sign_in_required");
    let answer = world.sign_in(MIRA, "Second-pass-2").await.ok();
    assert_eq!(answer.body["type"], "factor");
    let challenge = answer.text("challenge");
    world.answer(&challenge, &code).await.ok().token();
    world.server.close().await;
}

/// It has shown the old password and the code, and has no session yet.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_in_its_last_step_does_not_survive_the_end_of_all_sessions() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let session = world.account(MIRA).await;
    let app = world.protect(&session).await;
    let challenge = world.sign_in(MIRA, PASSWORD).await.ok().text("challenge");
    let token = forgot(&world, MIRA).await;
    let wire = json!({"token": token, "password": "Second-pass-2"});
    let code = app.code(world.server.now());
    let (late, reset) = world
        .while_held(
            MIRA,
            world.answer(&challenge, &code),
            world.post(path::RESET_FINISH, wire),
        )
        .await;
    reset.ok();
    assert!(!world.works(&late.ok().token()).await);

    // The same when the factor itself goes. Neither waits for the other for good.
    let waiting = world.sign_in(MIRA, "Second-pass-2").await.ok();
    let challenge = waiting.text("challenge");
    let (late, recovered) = world
        .while_held(
            MIRA,
            world.answer(&challenge, &app.codes[0]),
            recover_factor(&world.server.state, MIRA),
        )
        .await;
    recovered.unwrap();
    assert!(!world.works(&late.ok().token()).await);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_everywhere_else_also_ends_a_sign_in_that_waits() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let session = world.account(MIRA).await;
    let app = world.protect(&session).await;
    let waiting = world.sign_in(MIRA, PASSWORD).await.ok().text("challenge");
    world.command(&session, &RevokeOthers {}).await.ok();
    let late = world.answer(&waiting, &app.codes[0]).await;
    late.refused("sign_in_required");
    assert!(world.works(&session).await);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn passwords_can_be_switched_off_everywhere() {
    let extra = [
        ("AUTH_LOCAL_ENABLED", "false"),
        ("GOOGLE_CLIENT_ID", "client"),
        ("GOOGLE_CLIENT_SECRET", "secret"),
    ];
    let Some((world, owner)) = World::new(&extra).await else {
        return;
    };
    let methods = world.get(path::METHODS).await.ok().body;
    assert_eq!(
        (&methods["local"], &methods["register"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(
        methods["providers"],
        json!([{"id": "google", "name": "Google"}])
    );
    world.sign_in(OWNER, PASSWORD).await.refused("denied");
    world.register(MIRA).await.refused("denied");
    let forgotten = json!({"email": OWNER});
    world.post(path::RESET, forgotten).await.refused("denied");
    let change = json!({"current": PASSWORD, "password": "Second-pass-2"});
    world
        .post_as(path::PASSWORD, &owner, change)
        .await
        .refused("denied");
    world.server.close().await;
}

/// It matters most on the evening of a move, when everybody signs in again.
#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_cant_keep_somebody_from_signing_in() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let sign_in = async |from: &str, password: &str| {
        let wire = json!({"email": OWNER, "password": password});
        let request = world.request(path::SIGN_IN, &wire);
        world.send(request.header("x-forwarded-for", from)).await
    };
    for _ in 0..10 {
        sign_in("203.0.113.9", "wrong").await.refused("invalid");
    }
    assert_eq!(sign_in("203.0.113.9", PASSWORD).await.status, 429);
    sign_in("198.51.100.7", PASSWORD).await.ok();
    // Somebody with many addresses is slowed down as well, after 200 tries. Checking so many
    // passwords would take long, so this leaves out most of them.
    sign_in("192.0.2.1", "wrong").await.refused("invalid");
    world
        .sql("UPDATE rate_limits SET tokens = 1 WHERE tokens = 199")
        .await
        .unwrap();
    sign_in("192.0.2.2", "wrong").await.refused("invalid");
    assert_eq!(sign_in("192.0.2.3", "wrong").await.status, 429);
    world.server.close().await;
}

/// One customer of a provider has up to 65,536 places. Together they get what four have.
#[tokio::test(flavor = "multi_thread")]
async fn many_places_of_one_network_cant_lock_somebody_out() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let sign_in = async |from: &str, password: &str| {
        let wire = json!({"email": OWNER, "password": password});
        let request = world.request(path::SIGN_IN, &wire);
        world.send(request.header("x-forwarded-for", from)).await
    };
    sign_in("2001:db8:1:1::1", "wrong").await.refused("invalid");
    // The first of the 40 tries of a /48 for one account. This leaves out most others.
    let spent = world.sql("UPDATE rate_limits SET tokens = 1 WHERE tokens = 39");
    assert_eq!(spent.await, Ok(1));
    let other = sign_in("2001:db8:1:200::1", "wrong").await;
    other.refused("invalid");
    assert_eq!(sign_in("2001:db8:1:300::1", "wrong").await.status, 429);
    // The account has nearly all of its 200 left, so its owner gets in from elsewhere.
    let left = world.sql("UPDATE rate_limits SET tokens = tokens WHERE tokens = 198");
    assert_eq!(left.await, Ok(1));
    sign_in("2001:db8:2:1::1", PASSWORD).await.ok();
    sign_in("198.51.100.7", PASSWORD).await.ok();
    assert_eq!(sign_in("2001:db8:1:400::1", "wrong").await.status, 429);
    world.server.close().await;
}
