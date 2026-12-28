//! People sign in after the move with what they had before.
use crate::{
    content::{self, fixtures, workspace},
    export::sha256,
    support::call,
    world::{Server, World, real},
};
use aulora_api::{Code, access::RedeemInvite, identity::path};
use aulora_backend::execute;
use ring::hmac;
use serde_json::{Value, json};

/// The code that an authenticator app shows now.
fn code(now: i64) -> String {
    let secret = fixtures()["factor"]["secret"].as_str().unwrap().to_owned();
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret.as_bytes());
    let tag = hmac::sign(&key, &(now / 30_000).to_be_bytes());
    let tag = tag.as_ref();
    let at = usize::from(tag[19] & 15);
    let word = u32::from_be_bytes(tag[at..at + 4].try_into().unwrap());
    format!("{:06}", (word & 0x7fff_ffff) % 1_000_000)
}

async fn password(server: &Server, email: &str, password: &str) -> Value {
    let body = json!({"email": email, "password": password});
    server.post(path::SIGN_IN, &body).await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unverified_account_keeps_its_password_and_its_second_factor() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    assert!(world.verify(0).await.unwrap().verified);
    let server = world.serve().await.unwrap();
    let recorded = fixtures();
    let right = recorded["passwords"][0]["password"].as_str().unwrap();

    let refused = password(&server, "mira@example.com", "wrong").await;
    assert_eq!(refused["code"], "invalid", "{refused}");
    // The password alone isn't enough.
    let first = password(&server, "Mira@example.com", right).await;
    assert_eq!(first["type"], "factor", "{first}");
    assert_eq!(world.count("sessions").await, 0);
    let answer = |challenge: &Value, code: &str| json!({"challenge": challenge, "code": code});
    let wrong = answer(&first["challenge"], "not-a-code");
    let refused = server.post(path::FACTOR, &wrong).await;
    assert_eq!(refused["code"], "invalid", "{refused}");
    let now = code(server.state.now());
    let done = server
        .post(path::FACTOR, &answer(&first["challenge"], &now))
        .await;
    assert_eq!(done["type"], "session", "{done}");
    assert_eq!(done["user"], "mira");

    // A backup code from 1.x works too, and only once.
    let backup = recorded["factor"]["codes"][0].as_str().unwrap();
    for expected in ["session", "invalid"] {
        let next = password(&server, "mira@example.com", right).await;
        let done = server
            .post(path::FACTOR, &answer(&next["challenge"], backup))
            .await;
        let result = done.get("type").or(done.get("code"));
        assert_eq!(result.unwrap(), expected, "{done}");
    }
    // An enrollment that was never confirmed protects nothing, as before.
    let ada = password(&server, "ada@example.com", right).await;
    assert_eq!(ada["type"], "session", "{ada}");
    world.close().await;
}

/// 1.x and Better Auth disagreed with themselves about some accounts. Each is
/// decided for more protection, and the report names the person.
#[tokio::test(flavor = "multi_thread")]
async fn contradictions_about_a_second_factor_are_settled_and_reported() {
    let Some(world) = World::new().await else {
        return;
    };
    let mut export = workspace();
    let on = json!({"twoFactorEnabled": true});
    // Switched on without anything to ask for.
    content::user(&mut export, "none", "none@example.com", on.clone());
    content::account(&mut export, "x1", "none", "credential", "none");
    // Switched on and never confirmed.
    content::user(&mut export, "open", "open@example.com", on.clone());
    content::account(&mut export, "x2", "open", "credential", "open");
    content::factor(&mut export, "y2", "open", json!({"verified": false}));
    // Switched off, but the confirmed factor is still there.
    content::user(&mut export, "kept", "kept@example.com", json!({}));
    content::account(&mut export, "x3", "kept", "credential", "kept");
    content::factor(&mut export, "y3", "kept", json!({"verified": true}));
    // A provider never asked for it.
    content::user(&mut export, "both", "both@example.com", on.clone());
    content::account(&mut export, "x4", "both", "github", "4713");
    content::factor(&mut export, "y4", "both", json!({"verified": true}));
    // Damaged, so 1.x couldn't check a code either.
    content::user(&mut export, "torn", "torn@example.com", on);
    content::account(&mut export, "x5", "torn", "credential", "torn");
    content::factor(&mut export, "y5", "torn", json!({"secret": "00ff"}));
    let digest = export.write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    let mut told: Vec<&str> = report
        .of_kind("expected")
        .map(|note| note.id.as_str())
        .collect();
    told.sort_unstable();
    assert_eq!(told, ["both", "kept", "none", "open", "torn"], "{report}");
    for (id, state) in [
        ("none", "recovery_required"),
        ("open", "recovery_required"),
        ("kept", "verified"),
        ("both", "verified"),
        ("torn", "recovery_required"),
    ] {
        let row = format!("factors WHERE account = '{id}' AND state = '{state}'");
        assert_eq!(world.count(&row).await, 1, "{id}");
    }

    let server = world.serve().await.unwrap();
    let recorded = fixtures();
    let right = recorded["passwords"][0]["password"].as_str().unwrap();
    for (email, field, expected) in [
        ("none@example.com", "code", "denied"),
        ("open@example.com", "code", "denied"),
        ("kept@example.com", "type", "factor"),
    ] {
        let answer = password(&server, email, right).await;
        assert_eq!(answer[field], expected, "{email} {answer}");
    }
    world.close().await;
}

/// The server must know every provider that people used.
#[tokio::test(flavor = "multi_thread")]
async fn a_provider_that_is_not_set_up_stops_the_move() {
    let Some(mut world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    let right = world.settings.env.clone();
    world.set("GITHUB_CLIENT_SECRET", "");
    world.import(&real(&digest)).await.unwrap();
    let report = world.verify(0).await.unwrap();
    assert!(!report.verified);
    let named = report.of_kind("difference").any(|note| note.id == "github");
    assert!(named, "{report}");
    // Setting it up is enough. Nothing has to be imported again.
    world.settings.env = right;
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}

/// The export has only the plain hash of a typed code, and the database must
/// not keep that.
#[tokio::test(flavor = "multi_thread")]
async fn a_typed_invite_code_still_lets_people_in() {
    let Some(world) = World::new().await else {
        return;
    };
    let mut export = workspace();
    // What 1.x stored for `welcome-team`.
    let hash = sha256(b"WE1C0METEAM");
    let invite = json!({
        "code": hash, "createdBy": "owner", "maxUses": 0.0, "uses": 0.0, "kind": "code",
        "codeHint": "team",
    });
    export.row("invites", "typed", invite);
    let digest = export.write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    let typed = "invites WHERE id = 'typed'";
    assert_eq!(world.count(typed).await, 1);
    let plain = format!("{typed} AND code_mac = sha256('WE1C0METEAM')");
    assert_eq!(world.count(&plain).await, 0);

    // Ada has an account and was never a member.
    let server = world.serve().await.unwrap();
    let ada = server.caller("ada").await;
    let redeem = async |op: &str, code: &str| {
        let command = RedeemInvite { code: code.into() };
        let call = call(op, server.state.now(), &command);
        execute(&server.state, &ada, &call).await
    };
    let wrong = redeem("wrong", "welcome-teams").await.unwrap_err();
    assert_eq!(wrong.code(), Code::NotFound);
    assert_eq!(redeem("right", "welcome-team").await.unwrap(), true);
    assert_eq!(world.count("members WHERE user_id = 'ada'").await, 1);
    let used = format!("{typed} AND uses = 1");
    assert_eq!(world.count(&used).await, 1);
    world.close().await;
}
