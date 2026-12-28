use crate::world::{DAY, MINUTE, OWNER, PASSWORD, TOKEN, World};
use aulora_api::identity::{Confirm, GetMailSettings, GetSignInSettings, path};
use aulora_backend::{issue_setup_token, seed_owner};
use serde_json::{Value, json};

const MIRA: &str = "mira@example.com";

#[tokio::test(flavor = "multi_thread")]
async fn one_person_claims_the_server_with_the_token() {
    let Some(world) = World::unclaimed(&[]).await else {
        return;
    };
    for guess in ["", "synthetic-setup-toke", "synthetic-setup-token2"] {
        world.claim(guess).await.refused("invalid");
    }
    assert_eq!(world.count("accounts").await, 0);
    // A password that isn't good enough for an owner leaves it unclaimed.
    let weak = json!({
        "token": TOKEN, "workspace": "Team", "email": OWNER, "password": "abcdefgh", "name": "O",
    });
    world.post(path::CLAIM, weak).await.refused("invalid");
    let (one, two) = tokio::join!(world.claim(TOKEN), world.claim(TOKEN));
    let mut statuses = [one.status, two.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    assert_eq!(world.count("accounts").await, 1);
    world.claim(TOKEN).await.refused("conflict");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_printed_token_ends_after_a_day_or_a_newer_one() {
    let Some(world) = World::unclaimed(&[("SETUP_TOKEN", "")]).await else {
        return;
    };
    let state = &world.server.state;
    world.claim("anything-at-all").await.refused("invalid");
    let first = issue_setup_token(state, false).await.unwrap().unwrap();
    // Printing it again could only help someone else.
    assert_eq!(issue_setup_token(state, false).await.unwrap(), None);
    let second = issue_setup_token(state, true).await.unwrap().unwrap();
    world.claim(&first).await.refused("invalid");
    world.server.advance(DAY);
    world.claim(&second).await.refused("invalid");
    let third = issue_setup_token(state, false).await.unwrap().unwrap();
    // Wrong guesses can't keep the right token out.
    let mut statuses = vec![];
    for _ in 0..15 {
        statuses.push(world.claim("guess").await.status);
    }
    assert!(statuses.contains(&429));
    world.server.advance(DAY - 1);
    world.claim(&third).await.ok();
    assert_eq!(issue_setup_token(state, true).await.unwrap(), None);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_claims_are_logged_without_what_was_tried() {
    let Some(world) = World::unclaimed(&[("SETUP_TOKEN", "")]).await else {
        return;
    };
    let state = &world.server.state;
    let entry = |reason: &str| {
        let metadata = json!({"reason": reason, "address": "127.0.0.1"});
        (None, None, metadata)
    };
    let log = || world.log("setup.claim.rejected");
    let guess = "synthetic-guess";
    world.claim(guess).await.refused("invalid");
    let token = issue_setup_token(state, false).await.unwrap().unwrap();
    world.claim(guess).await.refused("invalid");
    world.server.advance(DAY);
    world.claim(&token).await.refused("invalid");
    let logged = log().await;
    assert_eq!(logged.len(), 3);
    for reason in ["missing", "invalid", "expired"] {
        assert!(logged.contains(&entry(reason)), "{logged:?}");
    }

    // A flood gets a bounded number of rows, and the last one counts the rest.
    world.server.advance(DAY);
    let token = issue_setup_token(state, true).await.unwrap().unwrap();
    for _ in 0..50 {
        world.claim(guess).await;
    }
    let flood = log().await.split_off(3);
    assert_eq!(flood.len(), 20);
    let of = |reason: &str| flood.iter().filter(|row| row.2["reason"] == reason).count();
    assert_eq!((of("invalid"), of("rate_limited")), (10, 10));
    assert_eq!(flood[19].2["more"], 30);
    // What was tried is nowhere in the log, and neither is a digest of it.
    let leaked = format!(
        "audit_log l WHERE to_jsonb(l)::text LIKE '%{guess}%' OR to_jsonb(l)::text LIKE '%{token}%'
            OR to_jsonb(l)::text LIKE '%' || encode(sha256('{guess}'), 'hex') || '%'"
    );
    assert_eq!(world.count(&leaked).await, 0);

    // The right token is no rejection, and neither is a try once there is an owner.
    world.claim(&token).await.ok();
    world.server.advance(MINUTE);
    world.claim(guess).await.refused("conflict");
    assert_eq!(log().await.len(), 23);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_automated_setup_seeds_the_owner_once() {
    let seed = [("OWNER_EMAIL", OWNER), ("OWNER_PASSWORD", PASSWORD)];
    let Some(world) = World::unclaimed(&seed).await else {
        return;
    };
    let state = &world.server.state;
    let (one, two) = tokio::join!(seed_owner(state), seed_owner(state));
    assert!(one.unwrap() != two.unwrap());
    assert!(!seed_owner(state).await.unwrap());
    assert_eq!(world.count("accounts").await, 1);
    let owner = world.sign_in(OWNER, PASSWORD).await.ok().token();
    world.query(&owner, &GetMailSettings {}).await.ok();
    world.claim(TOKEN).await.refused("conflict");
    // Mail still has to be accepted before others can join.
    assert_eq!(world.get(path::SETUP).await.body["complete"], false);
    world.server.close().await;
}

fn smtp(host: &str, user: &str, password: Option<&str>) -> Value {
    json!({
        "provider": "smtp", "sender": "Aulora <a@team.example>", "host": host, "port": 587,
        "tls": "starttls", "username": user, "password": password,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn mail_settings_keep_their_secrets() {
    let Some((world, owner)) = World::new(&[]).await else {
        return;
    };
    let mira = world.account(MIRA).await;
    let save = |wire: Value| world.post_as(path::MAIL, &owner, wire);
    let good = smtp("relay.example", "user", Some("relay-pass"));
    world
        .post_as(path::MAIL, &mira, good.clone())
        .await
        .refused("denied");
    world
        .query(&mira, &GetMailSettings {})
        .await
        .refused("denied");
    world.test_mail(&mira).await.refused("denied");
    let shown = world.query(&owner, &GetMailSettings {}).await.ok().body;
    // What the deployment set isn't shown, only that it did.
    assert_eq!(
        (&shown["source"], &shown["sender"]),
        (&json!("environment"), &json!(""))
    );

    save(good.clone()).await.ok();
    let answer = world.query(&owner, &GetMailSettings {}).await.ok().body;
    assert_eq!(
        (&answer["source"], &answer["hasPassword"]),
        (&json!("owner"), &json!(true))
    );
    assert!(!answer.to_string().contains("relay-pass"));
    let sealed = "SELECT 1 FROM mail_settings WHERE password_sealed LIKE 'aulora-sse-v1.%'";
    assert_eq!(world.sql(sealed).await, Ok(1));
    // The saved password stays with its relay and user.
    save(smtp("relay.example", "user", None)).await.ok();
    save(smtp("evil.example", "user", None))
        .await
        .refused("invalid");
    save(smtp("relay.example", "other", None))
        .await
        .refused("invalid");
    let mut plain = good.clone();
    plain["tls"] = json!("none");
    save(plain).await.refused("invalid");
    let mut injected = good.clone();
    injected["host"] = json!("relay.example\r\nEHLO x");
    save(injected).await.refused("invalid");
    let mut sender = good.clone();
    sender["sender"] = json!("nobody");
    save(sender).await.refused("invalid");
    world.server.advance(10 * MINUTE);
    save(good).await.refused("confirm_required");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_settings_never_lock_everyone_out() {
    let Some((world, owner)) = World::new(&[]).await else {
        return;
    };
    let change = |wire: Value| world.post_as(path::SETTINGS, &owner, wire);
    let local = |enabled: bool| json!({"switches": [{"method": "local", "enabled": enabled}]});
    change(local(false)).await.refused("conflict");
    let google = json!({"set": [["GOOGLE_CLIENT_ID", "id"], ["GOOGLE_CLIENT_SECRET", "hidden-1"]]});
    change(google).await.ok();
    change(local(false)).await.ok();
    world.sign_in(OWNER, PASSWORD).await.refused("denied");
    // Now Google is the only way in, by its switch and by its credentials.
    let off = json!({"switches": [{"method": "google", "enabled": false}]});
    change(off.clone()).await.refused("conflict");
    let clear = json!({"clear": ["GOOGLE_CLIENT_SECRET"]});
    change(clear).await.refused("conflict");
    // Two changes that are each fine alone.
    change(local(true)).await.ok();
    let (one, two) = tokio::join!(change(local(false)), change(off));
    let mut statuses = [one.status, two.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);

    let shown = world.query(&owner, &GetSignInSettings {}).await.ok().body;
    assert!(!shown.to_string().contains("hidden-1"));
    let setting = |key: &str| {
        let settings = shown["settings"].as_array().unwrap();
        settings.iter().find(|s| s["key"] == key).unwrap().clone()
    };
    assert_eq!(setting("GOOGLE_CLIENT_ID")["value"], "id");
    assert_eq!(setting("GOOGLE_CLIENT_SECRET")["value"], Value::Null);
    assert_eq!(setting("GOOGLE_CLIENT_SECRET")["source"], "owner");
    change(json!({"set": [["SETUP_TOKEN", "x"]]}))
        .await
        .refused("invalid");
    change(json!({"set": [["OIDC_ISSUER", "http://x"]]}))
        .await
        .refused("invalid");
    // Whichever of the two won, let Mira register.
    let on = |method: &str| json!({"method": method, "enabled": true});
    change(json!({"switches": [on("local"), on("google")]}))
        .await
        .ok();
    let mira = world.account(MIRA).await;
    world
        .post_as(path::SETTINGS, &mira, local(true))
        .await
        .refused("denied");
    world
        .query(&mira, &GetSignInSettings {})
        .await
        .refused("denied");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deployment_can_lock_its_settings_and_hides_its_values() {
    let extra = [
        ("AULORA_ALLOW_UI_ENV_OVERRIDES", "false"),
        ("OIDC_DISPLAY_NAME", "deployed-name"),
        ("AUTH_LOCAL_SIGNUP", "false"),
    ];
    let Some((world, owner)) = World::new(&extra).await else {
        return;
    };
    let set = json!({"set": [["OIDC_DISPLAY_NAME", "mine"]]});
    world
        .post_as(path::SETTINGS, &owner, set)
        .await
        .refused("denied");
    let shown = world.query(&owner, &GetSignInSettings {}).await.ok().body;
    assert_eq!(shown["locked"], true);
    assert!(!shown.to_string().contains("deployed-name"));
    world.register(MIRA).await.refused("denied");
    // An owner's own address can be confirmed at any time.
    let mailed = world
        .post_as(path::VERIFY_OWN, &owner, json!({}))
        .await
        .ok();
    let code = world.letter(OWNER).await.code().unwrap();
    let answer = world.verify(&mailed.text("proof"), &code).await.ok();
    assert!(answer.body.is_null());
    assert!(world.me(&owner).await.email_verified);
    world
        .post_as(path::VERIFY_OWN, &owner, json!({}))
        .await
        .refused("conflict");
    world
        .confirm(&owner, Confirm::Password(PASSWORD.into()))
        .await
        .ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_owner_changes_is_logged_without_its_values() {
    let Some((world, owner)) = World::new(&[]).await else {
        return;
    };
    let user = Some(world.user(&owner).await.to_string());
    // Claiming has no caller yet, so the log names the new owner.
    let claimed = (user.clone(), user.clone(), json!({}));
    assert_eq!(world.log("setup.claim").await, [claimed]);
    let entry = |metadata: Value| [(user.clone(), None, metadata)];
    assert_eq!(world.log("email.sendTest").await, entry(json!({})));

    let change = json!({
        "set": [["OIDC_DISPLAY_NAME", "hidden-1"]], "clear": ["GOOGLE_CLIENT_ID"],
        "switches": [{"method": "github", "enabled": true}],
    });
    world.post_as(path::SETTINGS, &owner, change).await.ok();
    let mail = smtp("hidden-2.example", "hidden-3", Some("hidden-4"));
    world.post_as(path::MAIL, &owner, mail).await.ok();
    for (action, metadata) in [
        (
            "instance.env.override",
            json!({"keys": ["OIDC_DISPLAY_NAME"]}),
        ),
        ("instance.env.reset", json!({"keys": ["GOOGLE_CLIENT_ID"]})),
        (
            "instance.authProviders.update",
            json!({"methods": ["github"]}),
        ),
        ("email.settings.update", json!({"provider": "smtp"})),
    ] {
        assert_eq!(world.log(action).await, entry(metadata), "{action}");
    }
    let values = "SELECT 1 FROM audit_log a WHERE a::text LIKE '%hidden-%'";
    assert_eq!(world.sql(values).await, Ok(0));

    // A refused change leaves no entry.
    let refused = json!({"set": [["SETUP_TOKEN", "x"]]});
    world
        .post_as(path::SETTINGS, &owner, refused)
        .await
        .refused("invalid");
    assert_eq!(world.log("instance.env.override").await.len(), 1);
    world.server.close().await;
}
