use crate::{
    net::{Idp, encode},
    support::ORIGIN,
    world::{Answer, OWNER, PASSWORD, World, pair, result},
};
use aulora_api::identity::{Confirm, DeleteAccount, Unlink, VISIT_MS, path};
use aulora_backend::SETTLE;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Instant};

const MIRA: &str = "mira@example.com";
pub const IDP: &str = "https://idp.example";
const GOOGLE: &str = "https://accounts.google.com";
const VERIFIER: &str = "a-verifier-that-only-this-client-knows";
const TX: &str = "transaction-0000000001";

const OIDC: [(&str, &str); 4] = [
    ("OIDC_ISSUER", IDP),
    (
        "OIDC_DISCOVERY_URL",
        "https://idp.example/.well-known/openid-configuration",
    ),
    ("OIDC_CLIENT_ID", "client"),
    ("OIDC_CLIENT_SECRET", "secret"),
];

fn challenge() -> String {
    let digest = Sha256::digest(VERIFIER.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// A browser on its way to a provider.
struct Visit {
    page: String,
    cookie: String,
    state: String,
}

impl World {
    async fn start(&self, provider: &str) -> Answer {
        let query = format!(
            "{}?provider={provider}&return=app&challenge={}&tx={TX}",
            path::START,
            challenge()
        );
        self.get(&query).await
    }
    async fn visit(&self, provider: &str) -> Visit {
        let answer = self.start(provider).await;
        assert_eq!(answer.status, 303, "{answer:?}");
        let page = answer.location.unwrap();
        let state = result(&page)["state"].clone();
        let cookie = answer.cookie.unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
        Visit {
            page,
            cookie: pair(&cookie).to_owned(),
            state,
        }
    }
    async fn come_back(&self, route: &str, cookie: Option<&str>, query: &str) -> String {
        let url = format!("http://{}{route}?{query}", self.server.address);
        let mut request = self.http.get(url);
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        let answer = self.send(request).await;
        assert_eq!(answer.status, 303, "{answer:?}");
        answer.location.unwrap()
    }
    /// The whole way through the browser, up to the app's address.
    async fn browse(&self, provider: &str, idp: &Idp, person: Value) -> String {
        let visit = self.visit(provider).await;
        let code = idp.agree(&visit.page, self.server.now(), person);
        let query = format!("code={code}&state={}", visit.state);
        self.come_back(route(provider), Some(&visit.cookie), &query)
            .await
    }
    async fn exchange(&self, code: &str, verifier: &str) -> Answer {
        self.post(path::EXCHANGE, json!({"code": code, "verifier": verifier}))
            .await
    }
    pub async fn provider_sign_in(&self, provider: &str, idp: &Idp, person: Value) -> Answer {
        let back = self.browse(provider, idp, person).await;
        let back = result(&back);
        let code = back.get("code").unwrap_or_else(|| panic!("{back:?}"));
        self.exchange(code, VERIFIER).await
    }
}

fn route(provider: &str) -> &'static str {
    match provider {
        "oidc" => "/api/auth/oauth2/callback/oidc",
        "google" => "/api/auth/callback/google",
        "github" => "/api/auth/callback/github",
        _ => "/api/auth/callback/apple",
    }
}

pub async fn with_idp(extra: &[(&str, &str)]) -> Option<(World, String, Arc<Idp>)> {
    let (world, owner) = World::new(&[&OIDC[..], extra].concat()).await?;
    let idp = world.net.add(Idp::new(IDP, "client"));
    Some((world, owner, idp))
}

pub fn mira() -> Value {
    json!({"sub": "m-1", "email": MIRA, "email_verified": true, "name": "Mira"})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_signs_the_same_person_in_again() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    let back = world.browse("oidc", &idp, mira()).await;
    assert!(back.starts_with("aulora://auth/callback?"));
    let back = result(&back);
    assert_eq!(back["tx"], TX);
    assert_eq!(back["server"], crate::support::ORIGIN);
    // Nothing exists until the client itself collects it.
    assert_eq!(world.count("accounts").await, 1);
    let token = world.exchange(&back["code"], VERIFIER).await.ok().token();
    let me = world.me(&token).await;
    assert_eq!((me.email.as_str(), me.name.as_str()), (MIRA, "Mira"));
    assert!(me.email_verified && !me.has_password);
    assert_eq!(me.providers, ["oidc"]);
    // The identity counts from now on, not the address.
    let moved = json!({"sub": "m-1", "email": "new@example.com", "email_verified": false});
    let again = world
        .provider_sign_in("oidc", &idp, moved)
        .await
        .ok()
        .token();
    assert_eq!(world.user(&again).await, me.user);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stolen_handoff_is_worth_nothing() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    let back = world.browse("oidc", &idp, mira()).await;
    let code = result(&back)["code"].clone();
    // Whoever caught the address has no verifier, and can't use it up either.
    for guess in ["", "guess", &challenge()] {
        world.exchange(&code, guess).await.refused("invalid");
    }
    let (one, two) = tokio::join!(
        world.exchange(&code, VERIFIER),
        world.exchange(&code, VERIFIER)
    );
    let mut statuses = [one.status, two.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 400]);
    world.exchange(&code, VERIFIER).await.refused("invalid");

    let back = world.browse("oidc", &idp, mira()).await;
    world.server.advance(120_000);
    world
        .exchange(&result(&back)["code"], VERIFIER)
        .await
        .refused("invalid");
    let back = world.browse("oidc", &idp, mira()).await;
    world.server.advance(119_999);
    world.exchange(&result(&back)["code"], VERIFIER).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_callback_needs_its_browser_and_works_once() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    let route = route("oidc");
    let visit = world.visit("oidc").await;
    let code = idp.agree(&visit.page, world.server.now(), mira());
    let query = format!("code={code}&state={}", visit.state);
    let other = world.visit("oidc").await;
    let error = |location: &str| result(location)["error"].clone();
    // No cookie, another visit's cookie, and the right name with a wrong value.
    let (name, _) = visit.cookie.split_once('=').unwrap();
    let forged = format!("{name}=forged");
    for cookie in [None, Some(other.cookie.as_str()), Some(forged.as_str())] {
        let lost = world.come_back(route, cookie, &query).await;
        // It never goes to the app, because nobody knows whose visit it is.
        assert!(lost.starts_with("https://team.example/#"));
        assert_eq!(error(&lost), "state_mismatch");
    }
    // The real browser still gets through, once.
    let cookie = Some(visit.cookie.as_str());
    let (one, two) = tokio::join!(
        world.come_back(route, cookie, &query),
        world.come_back(route, cookie, &query)
    );
    let codes = [&one, &two]
        .iter()
        .filter(|location| result(location).contains_key("code"))
        .count();
    assert_eq!(codes, 1);
    let again = world.come_back(route, cookie, &query).await;
    assert_eq!(error(&again), "state_mismatch");

    // At its last moment, and just before.
    for (wait, expected) in [(VISIT_MS, Some("auth_expired")), (VISIT_MS - 1, None)] {
        let visit = world.visit("oidc").await;
        world.server.advance(wait);
        let code = idp.agree(&visit.page, world.server.now(), mira());
        let query = format!("code={code}&state={}", visit.state);
        let back = world.come_back(route, Some(&visit.cookie), &query).await;
        let back = result(&back);
        assert_eq!(back.get("error").map(String::as_str), expected);
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn providers_can_not_be_mixed_up() {
    let google = [
        ("GOOGLE_CLIENT_ID", "client"),
        ("GOOGLE_CLIENT_SECRET", "secret"),
    ];
    let Some((world, _, idp)) = with_idp(&google).await else {
        return;
    };
    world.net.add(Idp::new(GOOGLE, "client"));
    // The answer of one provider arrives as if it came from another.
    let visit = world.visit("google").await;
    let query = format!("code=stolen&state={}", visit.state);
    let cookie = Some(visit.cookie.as_str());
    let back = world.come_back(route("oidc"), cookie, &query).await;
    assert_eq!(result(&back)["error"], "invalid_provider");
    // That visit is over, also at the right place.
    let back = world.come_back(route("google"), cookie, &query).await;
    assert_eq!(result(&back)["error"], "state_mismatch");

    // RFC 9207: the answer names its issuer.
    for (issuer, promised, expected) in [
        (Some("https://evil.example"), false, Some("auth_failed")),
        (Some(IDP), false, None),
        (None, true, Some("auth_failed")),
        (Some(IDP), true, None),
    ] {
        idp.tricks.lock().unwrap().document =
            json!({"authorization_response_iss_parameter_supported": promised});
        world.server.advance(60 * 60 * 1000);
        let visit = world.visit("oidc").await;
        let code = idp.agree(&visit.page, world.server.now(), mira());
        let mut query = format!("code={code}&state={}", visit.state);
        if let Some(issuer) = issuer {
            query.push_str(&format!("&iss={issuer}"));
        }
        let back = world
            .come_back(route("oidc"), Some(&visit.cookie), &query)
            .await;
        let back = result(&back);
        assert_eq!(back.get("error").map(String::as_str), expected);
    }
    assert_eq!(world.count("handoffs").await, 2);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_that_breaks_the_rules_signs_nobody_in() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    let now = world.server.now() / 1000;
    for claims in [
        json!({"nonce": "another"}),
        json!({"nonce": null}),
        json!({"aud": "another"}),
        json!({"aud": ["client", "another"]}),
        json!({"iss": "https://evil.example"}),
        json!({"exp": now - 61}),
        json!({"iat": now + 3600}),
        json!({"sub": null}),
    ] {
        idp.tricks.lock().unwrap().claims = claims.clone();
        let back = world.browse("oidc", &idp, mira()).await;
        assert_eq!(result(&back)["error"], "auth_failed", "{claims}");
    }
    idp.tricks.lock().unwrap().claims = Value::Null;
    for (unsigned, secret_key) in [(true, false), (false, true)] {
        {
            let mut tricks = idp.tricks.lock().unwrap();
            (tricks.unsigned, tricks.secret_key) = (unsigned, secret_key);
        }
        let back = world.browse("oidc", &idp, mira()).await;
        assert_eq!(result(&back)["error"], "auth_failed");
    }
    {
        let mut tricks = idp.tricks.lock().unwrap();
        (tricks.unsigned, tricks.secret_key) = (false, false);
        // The user info is about someone else.
        tricks.user_info = Some(json!({"sub": "t-1", "email": MIRA, "email_verified": true}));
    }
    let back = world.browse("oidc", &idp, json!({"sub": "m-1"})).await;
    assert_eq!(result(&back)["error"], "auth_failed");
    assert_eq!(world.count("handoffs").await, 0);

    // Its own error text never reaches the app.
    let visit = world.visit("oidc").await;
    let query = format!("error=%3Cscript%3E&state={}", visit.state);
    let back = world
        .come_back(route("oidc"), Some(&visit.cookie), &query)
        .await;
    assert_eq!(result(&back)["error"], "auth_failed");

    // It stops answering, or it suddenly claims to be someone else.
    world.server.advance(60 * 60 * 1000);
    idp.tricks.lock().unwrap().down = true;
    let failed = world.start("oidc").await.location.unwrap();
    assert_eq!(result(&failed)["error"], "provider_unavailable");
    {
        let mut tricks = idp.tricks.lock().unwrap();
        tricks.down = false;
        tricks.document = json!({"issuer": "https://evil.example"});
    }
    let failed = world.start("oidc").await.location.unwrap();
    assert_eq!(result(&failed)["error"], "provider_unavailable");
    idp.tricks.lock().unwrap().document = json!({"token_endpoint": "http://idp.example/token"});
    let failed = world.start("oidc").await.location.unwrap();
    assert_eq!(result(&failed)["error"], "provider_unavailable");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_keys_can_change() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    world.provider_sign_in("oidc", &idp, mira()).await.ok();
    world.server.advance(31_000);
    idp.rotate("two");
    world.provider_sign_in("oidc", &idp, mira()).await.ok();
    // Asking again right away would let anyone flood the provider.
    idp.rotate("three");
    let back = world.browse("oidc", &idp, mira()).await;
    assert_eq!(result(&back)["error"], "auth_failed");
    world.server.advance(31_000);
    world.provider_sign_in("oidc", &idp, mira()).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_verified_address_joins_its_account() {
    let Some((world, owner, idp)) = with_idp(&[]).await else {
        return;
    };
    let local = world.account(MIRA).await;
    let linked = world
        .provider_sign_in("oidc", &idp, mira())
        .await
        .ok()
        .token();
    assert_eq!(world.user(&linked).await, world.user(&local).await);
    assert!(
        world
            .letter(MIRA)
            .await
            .subject
            .contains("new way to sign in")
    );
    // Mira had proven the address herself, so everything she had stays.
    assert!(world.works(&local).await);
    world.sign_in(MIRA, PASSWORD).await.ok();

    // Nobody had proven the owner's address. Whoever does gets the account
    // without the ways in that were there before.
    assert!(!world.me(&owner).await.email_verified);
    let person = json!({"sub": "o-1", "email": OWNER, "email_verified": true});
    let claimed = world.provider_sign_in("oidc", &idp, person).await.ok();
    let me = world.me(&claimed.token()).await;
    assert!(me.email_verified && !me.has_password);
    assert!(!world.works(&owner).await);
    // The client can show what went, and the mail says it too.
    let removed = json!({"password": true, "providers": [], "sessions": 1});
    assert_eq!(claimed.body["removed"], removed);
    let logged = (None, Some(me.user.to_string()), removed);
    assert_eq!(world.log("account.claim").await, [logged]);
    let text = world.letter(OWNER).await.text;
    for part in [
        "the old password",
        "signed in",
        "Forgot password",
        "account settings",
    ] {
        assert!(text.contains(part), "{text}");
    }
    world.sign_in(OWNER, PASSWORD).await.refused("invalid");
    world.server.close().await;
}

/// This sign-in ends older sessions, so its answer takes three seconds. Its
/// cookie must not, or it would replace the one of whoever came meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn the_cookie_does_not_wait_for_older_sessions_to_end() {
    let Some((world, owner, idp)) = with_idp(&[]).await else {
        return;
    };
    world.account(MIRA).await;
    // Nobody has proven the owner's address yet.
    let person = json!({"sub": "o-1", "email": OWNER, "email_verified": true});
    let back = world.browse("oidc", &idp, person).await;
    let wire = json!({"code": result(&back)["code"], "verifier": VERIFIER});
    let started = Instant::now();
    let request = world
        .request(path::EXCHANGE, &wire)
        .header("origin", ORIGIN);
    let answer = request.send().await.unwrap();
    let first = answer.headers()["set-cookie"].to_str().unwrap().to_owned();
    assert!(started.elapsed() < SETTLE);
    assert!(!world.works(&owner).await);

    // Mira signs in before the rest arrives, and nothing sets a cookie after that.
    let wire = json!({"email": MIRA, "password": PASSWORD});
    let mira = world.post_from_browser(path::SIGN_IN, wire).await.ok();
    let body: Value = serde_json::from_str(&answer.text().await.unwrap()).unwrap();
    assert!(started.elapsed() >= SETTLE);
    assert_eq!(
        (&body["type"], &body["removed"]["sessions"]),
        (&json!("session"), &json!(1))
    );
    assert!(body.get("token").is_none());
    let me = format!("{}/identity.me", aulora_api::QUERY);
    for (cookie, email) in [(first, OWNER), (mira.cookie.unwrap(), MIRA)] {
        let me = world.post_with(&me, pair(&cookie), json!({})).await.ok();
        assert_eq!(me.body["email"], email);
    }
    world.server.close().await;
}

/// From the crypto crate's fixtures, made by Better Auth for this password.
const OLD_PASSWORD: &str = "correct horse battery";
const OLD_HASH: &str = "4bea8f2b18ff7d8cbc9896467467ccff:6ab2ca6c6c2b40e0711f5a3c8bbb08284dc8feb8c3cfb569b646f116aca1847421d295c95d89a7f1ebab2f993bafb9563b415635cc4c91955e6efdb9baefbd18";

impl World {
    /// Mira's account as 1.x left it: a scrypt hash, and an address that
    /// nobody ever checked.
    pub async fn imported(&self) {
        let token = self.account(MIRA).await;
        let sql = format!(
            "UPDATE accounts SET password_hash = '{OLD_HASH}', email_verified_at = NULL
             WHERE email = '{MIRA}'"
        );
        self.sql(&sql).await.unwrap();
        self.post_as(path::SIGN_OUT, &token, json!({})).await.ok();
    }
    pub async fn link_by_hand(&self, issuer: &str, subject: &str, provider: &str) {
        let sql = format!(
            "INSERT INTO logins (issuer, subject, provider, user_id, created_at)
             SELECT '{issuer}', '{subject}', '{provider}', user_id, 1 FROM accounts
             WHERE email = '{MIRA}'"
        );
        self.sql(&sql).await.unwrap();
    }
    pub async fn connect(&self, token: &str, idp: &Idp, person: Value) -> Answer {
        let back = self.browse("oidc", idp, person).await;
        let wire = json!({"code": result(&back)["code"], "verifier": VERIFIER});
        self.post_as(path::CONNECT, token, wire).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_imported_account_keeps_everything_when_it_confirms_its_address() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    world.imported().await;
    world.link_by_hand(IDP, "m-1", "oidc").await;
    let token = world.sign_in(MIRA, OLD_PASSWORD).await.ok().token();
    let before = world.me(&token).await;
    assert!(!before.email_verified && before.has_password);
    assert_eq!(before.providers, ["oidc"]);
    let app = world.protect(&token).await;
    // It stays usable for as long as nobody confirms anything.
    world.server.advance(20 * crate::world::DAY);
    assert!(world.works(&token).await);

    let mailed = world
        .post_as(path::VERIFY_OWN, &token, json!({}))
        .await
        .ok();
    let code = world.letter(MIRA).await.code().unwrap();
    world.verify(&mailed.text("proof"), &code).await.ok();
    let after = world.me(&token).await;
    assert!(after.email_verified && after.has_password && after.factor);
    assert_eq!(
        (after.user, after.providers),
        (before.user, before.providers)
    );
    assert_eq!(after.backup_codes_left, 10);
    let asked = world.sign_in(MIRA, OLD_PASSWORD).await.ok();
    let code = app.code(world.server.now());
    world
        .answer(&asked.text("challenge"), &code)
        .await
        .ok()
        .token();
    let asked = world.provider_sign_in("oidc", &idp, mira()).await.ok();
    assert_eq!(asked.text("type"), "factor");
    assert!(asked.body.get("removed").is_none());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn connecting_a_provider_from_the_account_removes_nothing() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    world.imported().await;
    world
        .link_by_hand("https://github.com", "7", "github")
        .await;
    let token = world.sign_in(MIRA, OLD_PASSWORD).await.ok().token();
    let other = world.sign_in(MIRA, OLD_PASSWORD).await.ok().token();
    // Someone else's address, and a session that proved itself long ago.
    let theo = json!({"sub": "t-1", "email": "theo@example.com", "email_verified": true});
    world
        .connect(&token, &idp, theo.clone())
        .await
        .refused("conflict");
    world.server.advance(10 * crate::world::MINUTE);
    let back = world.browse("oidc", &idp, mira()).await;
    let wire = |verifier: &str| json!({"code": result(&back)["code"], "verifier": verifier});
    let connect = |verifier: &str| world.post_as(path::CONNECT, &token, wire(verifier));
    connect(VERIFIER).await.refused("confirm_required");
    let password = Confirm::Password(OLD_PASSWORD.into());
    world.confirm(&token, password).await.ok();
    // The refusal didn't use the visit up, and a stolen code still fails.
    connect("guess").await.refused("invalid");
    connect(VERIFIER).await.ok();
    connect(VERIFIER).await.refused("invalid");
    let me = world.me(&token).await;
    assert!(me.email_verified && me.has_password);
    assert_eq!(me.providers, ["github", "oidc"]);
    assert!(world.works(&other).await);
    let text = world.letter(MIRA).await.text;
    assert!(!text.contains("removed"), "{text}");
    let linked = world.provider_sign_in("oidc", &idp, mira()).await.ok();
    assert!(linked.body.get("removed").is_none());
    assert_eq!(world.user(&linked.token()).await, me.user);
    // Connected again, it stays as it is.
    world.connect(&token, &idp, mira()).await.ok();

    // An identity that opens another account can't be moved here.
    let person = world
        .provider_sign_in("oidc", &idp, theo)
        .await
        .ok()
        .token();
    let same = json!({"sub": "t-1", "email": MIRA, "email_verified": true});
    world.connect(&token, &idp, same).await.refused("conflict");
    assert!(world.works(&person).await);
    // Without a claim of its own, the provider proves no address.
    world
        .sql("UPDATE accounts SET email_verified_at = NULL")
        .await
        .unwrap();
    let plain = json!({"sub": "m-2", "email": MIRA});
    world.connect(&token, &idp, plain).await.ok();
    assert!(!world.me(&token).await.email_verified);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claimed_account_says_what_went_also_past_the_factor() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    world.imported().await;
    world
        .link_by_hand("https://github.com", "7", "github")
        .await;
    let token = world.sign_in(MIRA, OLD_PASSWORD).await.ok().token();
    let app = world.protect(&token).await;
    let claimed = world.provider_sign_in("oidc", &idp, mira()).await.ok();
    assert_eq!(claimed.text("type"), "factor");
    let removed = json!({"password": true, "providers": ["github"], "sessions": 1});
    assert_eq!(claimed.body["removed"], removed);
    assert!(!world.works(&token).await);
    assert!(
        world
            .letter(MIRA)
            .await
            .text
            .contains("the connection to github")
    );
    let code = app.code(world.server.now());
    let token = world
        .answer(&claimed.text("challenge"), &code)
        .await
        .ok()
        .token();
    // It happens once, and a new password is one request away.
    let first = json!({"password": PASSWORD});
    world.post_as(path::PASSWORD, &token, first).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reset_removes_providers_that_came_before_any_proof() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    world.imported().await;
    world.link_by_hand(IDP, "stranger", "oidc").await;
    let reset = async || {
        world.post(path::RESET, json!({"email": MIRA})).await.ok();
        let token = world.letter(MIRA).await.token().unwrap();
        let wire = json!({"token": token, "password": PASSWORD});
        world.post(path::RESET_FINISH, wire).await.ok()
    };
    let removed = json!({"password": false, "providers": ["oidc"], "sessions": 0});
    assert_eq!(reset().await.body, removed);
    assert!(
        world
            .letter(MIRA)
            .await
            .text
            .contains("the connection to oidc")
    );
    let token = world.sign_in(MIRA, PASSWORD).await.ok().token();
    let me = world.me(&token).await;
    assert!(me.email_verified && me.providers.is_empty());
    // Once the address is proven, a reset leaves providers alone.
    world.connect(&token, &idp, mira()).await.ok();
    world.letter(MIRA).await;
    assert!(reset().await.body.is_null());
    let token = world.sign_in(MIRA, PASSWORD).await.ok().token();
    assert_eq!(world.me(&token).await.providers, ["oidc"]);
    world.server.close().await;
}

/// Somebody else had connected their provider before. Their sign-in is almost through when
/// the reset removes it.
#[tokio::test(flavor = "multi_thread")]
async fn a_provider_that_goes_leaves_no_session_behind() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    world.imported().await;
    world.link_by_hand(IDP, "m-1", "oidc").await;
    world.post(path::RESET, json!({"email": MIRA})).await.ok();
    let token = world.letter(MIRA).await.token().unwrap();
    let back = result(&world.browse("oidc", &idp, mira()).await);
    let wire = json!({"token": token, "password": PASSWORD});
    let (late, reset) = world
        .while_held(
            MIRA,
            world.exchange(&back["code"], VERIFIER),
            world.post(path::RESET_FINISH, wire),
        )
        .await;
    assert_eq!(reset.ok().body["providers"], json!(["oidc"]));
    assert!(!world.works(&late.ok().token()).await);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unverified_address_joins_nothing_without_a_mailed_code() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    let local = world.account(MIRA).await;
    let claim = json!({"sub": "evil-1", "email": MIRA, "email_verified": false});
    let asked = world
        .provider_sign_in("oidc", &idp, claim.clone())
        .await
        .ok();
    assert_eq!(
        (asked.text("type"), asked.text("email")),
        ("verify".into(), MIRA.into())
    );
    assert!(asked.body.get("token").is_none());
    // An address without an account looks the same.
    let free = json!({"sub": "evil-2", "email": "free@example.com"});
    let other = world.provider_sign_in("oidc", &idp, free).await.ok();
    assert_eq!(other.text("type"), "verify");
    assert_eq!(world.count("logins").await, 0);
    world
        .verify(&asked.text("proof"), "00000000")
        .await
        .refused("invalid");
    // The mail went to the person who owns the address.
    let letter = world.letter(MIRA).await;
    let token = world
        .verify(&asked.text("proof"), &letter.code().unwrap())
        .await
        .ok()
        .token();
    assert_eq!(world.user(&token).await, world.user(&local).await);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_operator_can_vouch_for_a_provider() {
    let Some((world, _, idp)) = with_idp(&[("OIDC_TRUST_EMAIL", "true")]).await else {
        return;
    };
    let local = world.account(MIRA).await;
    let person = json!({"sub": "m-1", "email": MIRA});
    // The address comes from the user info, as with some providers.
    idp.tricks.lock().unwrap().user_info = Some(person);
    let token = world
        .provider_sign_in("oidc", &idp, json!({"sub": "m-1"}))
        .await
        .ok()
        .token();
    assert_eq!(world.user(&token).await, world.user(&local).await);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_does_not_replace_the_second_factor() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    let token = world
        .provider_sign_in("oidc", &idp, mira())
        .await
        .ok()
        .token();
    let app = world.protect(&token).await;
    let asked = world.provider_sign_in("oidc", &idp, mira()).await.ok();
    assert_eq!(asked.text("type"), "factor");
    let code = app.code(world.server.now());
    world
        .answer(&asked.text("challenge"), &code)
        .await
        .ok()
        .token();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_way_in_stays() {
    let Some((world, _, idp)) = with_idp(&[]).await else {
        return;
    };
    let token = world
        .provider_sign_in("oidc", &idp, mira())
        .await
        .ok()
        .token();
    let unlink = |provider: &str| Unlink {
        provider: provider.into(),
    };
    world
        .command(&token, &unlink("oidc"))
        .await
        .refused("conflict");
    world
        .command(&token, &unlink("github"))
        .await
        .refused("not_found");
    // A first password needs no old one, only a recent sign-in.
    let first = json!({"password": PASSWORD});
    world.post_as(path::PASSWORD, &token, first).await.ok();
    world.command(&token, &unlink("oidc")).await.ok();
    assert!(world.me(&token).await.providers.is_empty());
    world.sign_in(MIRA, PASSWORD).await.ok();

    // Deleted, the identity leads to a new account and never to the old one.
    let linked = world
        .provider_sign_in("oidc", &idp, mira())
        .await
        .ok()
        .token();
    let user = world.user(&linked).await;
    world.command(&linked, &DeleteAccount {}).await.ok();
    let again = world
        .provider_sign_in("oidc", &idp, mira())
        .await
        .ok()
        .token();
    assert_ne!(world.user(&again).await, user);
    // Without a password there is nothing to confirm with but a new sign-in.
    let password = Confirm::Password(PASSWORD.into());
    world.confirm(&again, password).await.refused("conflict");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn github_counts_only_a_verified_primary_address() {
    let github = [
        ("GITHUB_CLIENT_ID", "client"),
        ("GITHUB_CLIENT_SECRET", "secret"),
    ];
    let Some((world, _)) = World::new(&github).await else {
        return;
    };
    let sign_in = async |emails: Value, code: &str| {
        *world.net.github.lock().unwrap() = emails.as_array().unwrap().clone();
        let visit = world.visit("github").await;
        assert!(
            visit
                .page
                .starts_with("https://github.com/login/oauth/authorize?")
        );
        assert!(visit.page.contains("code_challenge_method=S256"));
        let query = format!("code={code}&state={}", visit.state);
        let back = world
            .come_back(route("github"), Some(&visit.cookie), &query)
            .await;
        result(&back)
    };
    let email = |email: &str, primary: bool, verified: bool| json!({"email": email, "primary": primary, "verified": verified});
    let failed = sign_in(json!([email(MIRA, true, true)]), "wrong").await;
    assert_eq!(failed["error"], "auth_failed");
    let unverified = json!([
        email(MIRA, true, false),
        email("x@example.com", false, true)
    ]);
    let back = sign_in(unverified, "github-code").await;
    let answer = world.exchange(&back["code"], VERIFIER).await.ok();
    assert_eq!(
        (answer.text("type"), answer.text("email")),
        ("verify".into(), MIRA.into())
    );
    let back = sign_in(json!([email(MIRA, true, true)]), "github-code").await;
    let token = world.exchange(&back["code"], VERIFIER).await.ok().token();
    assert_eq!(world.me(&token).await.name, "mira");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn apple_comes_back_with_a_form() {
    const APPLE: &str = "https://appleid.apple.com";
    let apple = [
        ("APPLE_CLIENT_ID", "client"),
        ("APPLE_CLIENT_SECRET", "secret"),
    ];
    let Some((world, _)) = World::new(&apple).await else {
        return;
    };
    let idp = world.net.add(Idp::new(APPLE, "client"));
    let visit = world.visit("apple").await;
    assert!(visit.page.contains("response_mode=form_post"));
    let person = json!({"sub": "a-1", "email": MIRA, "email_verified": "true"});
    let code = idp.agree(&visit.page, world.server.now(), person);
    // The browser sends no cookie with a form from another site.
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("code", &code)
        .append_pair("state", &visit.state)
        .append_pair("user", r#"{"name":{"firstName":"Mira","lastName":"Sol"}}"#)
        .finish();
    let post = |route: &str| {
        let url = format!("http://{}{route}", world.server.address);
        let request = world.http.post(url).body(form.clone());
        let request = request.header("content-type", "application/x-www-form-urlencoded");
        world.send(request.header("origin", APPLE))
    };
    assert_eq!(post(route("google")).await.status, 405);
    let answer = post(route("apple")).await;
    assert_eq!(answer.status, 303);
    let next = answer.location.unwrap();
    let (_, query) = next.split_once('?').unwrap();
    let back = world
        .come_back(route("apple"), Some(&visit.cookie), query)
        .await;
    let token = world
        .exchange(&result(&back)["code"], VERIFIER)
        .await
        .ok()
        .token();
    assert_eq!(world.me(&token).await.name, "Mira Sol");

    // Anybody can post here. What is longer than Apple's form isn't taken in, and neither is one
    // form after another.
    let fails = async |form: String| {
        let url = format!("http://{}{}", world.server.address, route("apple"));
        let request = world.http.post(url).body(form);
        let answer = world.send(request.header("origin", APPLE)).await;
        let error = answer.location.unwrap_or_default();
        let (_, error) = error.split_once("error=").unwrap_or_default();
        error.split('&').next().unwrap_or_default().to_owned()
    };
    let long = format!("code={}", "x".repeat(17 * 1024));
    assert_eq!(fails(long).await, "invalid_request");
    let mut last = String::new();
    for _ in 0..60 {
        last = fails(String::new()).await;
    }
    assert_eq!(last, "rate_limited");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_visit_starts_only_with_what_it_needs() {
    let Some((world, _, _idp)) = with_idp(&[]).await else {
        return;
    };
    let good = challenge();
    let short = encode(b"short");
    for (provider, back, challenge, tx, expected) in [
        (
            "oidc",
            "https://evil.example",
            good.as_str(),
            TX,
            "invalid_return",
        ),
        ("oidc", "", good.as_str(), TX, "invalid_return"),
        ("google", "app", good.as_str(), TX, "invalid_provider"),
        ("oidc", "app", "", TX, "invalid_request"),
        ("oidc", "app", short.as_str(), TX, "invalid_request"),
        ("oidc", "app", good.as_str(), "short", "invalid_request"),
    ] {
        let query = format!(
            "{}?provider={provider}&return={back}&challenge={challenge}&tx={tx}",
            path::START
        );
        let answer = world.get(&query).await;
        let location = answer.location.unwrap();
        assert!(answer.cookie.is_none());
        assert!(!location.contains("evil"), "{location}");
        assert_eq!(result(&location)["error"], expected);
    }
    assert_eq!(world.count("provider_visits").await, 0);
    let mut last = String::new();
    for _ in 0..35 {
        last = world.start("oidc").await.location.unwrap();
    }
    assert_eq!(result(&last)["error"], "rate_limited");

    // With IPv6, a whole /48 has four places' worth, however many it has.
    let start = async |from: &str| {
        let query = format!(
            "{}?provider=oidc&return=app&challenge={good}&tx={TX}",
            path::START
        );
        let url = format!("http://{}{query}", world.server.address);
        let request = world.http.get(url).header("x-forwarded-for", from);
        world.send(request).await.location.unwrap()
    };
    assert!(start("2001:db8:1:1::1").await.starts_with(IDP));
    world
        .sql("UPDATE rate_limits SET tokens = 1 WHERE key = 'visit:2001:db8:1::/48'")
        .await
        .unwrap();
    assert!(start("2001:db8:1:200::1").await.starts_with(IDP));
    let last = start("2001:db8:1:300::1").await;
    assert_eq!(result(&last)["error"], "rate_limited");
    assert!(start("2001:db8:2:300::1").await.starts_with(IDP));
    world.server.close().await;
}
