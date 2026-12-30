//! Sign-in with a provider, through the system browser.
//!
//! 1. A client opens `start` with the digest of a verifier that it keeps. The
//!    browser gets a cookie and goes to the provider.
//! 2. The provider sends the browser back to `callback`. The state must come
//!    with the cookie of the same browser, and both work once.
//! 3. The browser hands the client a code. It works once, for two minutes, and
//!    only with the verifier. So whoever catches the code can't use it.
//!
//! Nothing is created or linked before step 3. PKCE verifier and nonce are
//! derived from the cookie, so the database alone can't finish a visit.
use super::{
    Client, MINUTE_MS, Private,
    accounts::{self, Identity, Resolved},
    digest, hex, limited, limited_from,
    oidc::Problem,
    proof::{self, Purpose},
    providers::{self, Trip},
    secret, sessions, settings, sign_in,
};
use crate::{
    Address, Caller, Ctx, Error, Result, State,
    http::{Body, cookie, taken},
};
use aulora_api::identity::{Connect, Exchange, Return, SignIn, VISIT_MS};
use axum::{
    Json, body,
    extract::{Path, Query, State as Shared},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;
use std::collections::HashMap;
use url::form_urlencoded;

/// The callback addresses of 1.x, so that no operator has to register new ones.
pub(super) const CALLBACK: &str = "/api/auth/callback/{provider}";
pub(super) const CALLBACK_OIDC: &str = "/api/auth/oauth2/callback/oidc";
const HANDOFF_MS: i64 = 2 * MINUTE_MS;
/// Of the form that Apple sends: a code, the state and a name.
const MAX_FORM: usize = 16 * 1024;

pub(crate) type Params = HashMap<String, String>;

pub(super) fn callback_url(state: &State, provider: &str) -> String {
    let path = match provider {
        "oidc" => CALLBACK_OIDC.to_owned(),
        _ => CALLBACK.replace("{provider}", provider),
    };
    format!("{}{path}", state.settings().origin)
}

/// Where the browser goes in the end. Only these three, so that nobody can
/// use the server to send people elsewhere.
fn target(state: &State, back: Return) -> (String, char) {
    let origin = &state.settings().origin;
    match back {
        Return::App => ("aulora://auth/callback".into(), '?'),
        Return::Link => (format!("{origin}/auth/return"), '#'),
        Return::Web => (format!("{origin}/"), '#'),
    }
}

fn return_name(back: Return) -> &'static str {
    match back {
        Return::App => "app",
        Return::Link => "link",
        Return::Web => "web",
    }
}

fn return_named(name: Option<&str>) -> Option<Return> {
    [Return::App, Return::Link, Return::Web]
        .into_iter()
        .find(|back| name == Some(return_name(*back)))
}

/// Tells the client how it went: a `code`, or an `error` from a fixed list.
pub(crate) fn send_back(
    state: &State,
    back: Return,
    tx: Option<&str>,
    result: (&str, &str),
) -> Response {
    let (url, mark) = target(state, back);
    let mut query = form_urlencoded::Serializer::new(String::new());
    query.append_pair(result.0, result.1);
    query.append_pair("server", &state.settings().origin);
    if let Some(tx) = tx {
        query.append_pair("tx", tx);
    }
    redirect(&format!("{url}{mark}{}", query.finish()), None)
}

/// `303`, so that a browser never repeats a POST at the new address.
pub(crate) fn redirect(url: &str, cookie: Option<HeaderValue>) -> Response {
    let Ok(location) = HeaderValue::from_str(url) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let mut response = Private(StatusCode::SEE_OTHER).into_response();
    response.headers_mut().insert(header::LOCATION, location);
    if let Some(cookie) = cookie {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    response
}

/// One cookie for each visit, so that two at once don't disturb each other.
pub(crate) fn cookie_name(visit: &str) -> String {
    format!("__Host-aulora-visit-{}", &hex(&digest(visit))[..16])
}

pub(crate) fn visit_cookie(visit: &str, value: &str, seconds: i64) -> HeaderValue {
    let name = cookie_name(visit);
    let cookie =
        format!("{name}={value}; Path=/; Max-Age={seconds}; Secure; HttpOnly; SameSite=Lax");
    HeaderValue::from_str(&cookie).expect("a cookie of ours is plain text")
}

/// A secret of this visit that only the browser's cookie leads to.
pub(crate) fn derived(purpose: &str, browser: &str, visit: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest(&format!("{purpose}:{browser}:{visit}")))
}

pub(crate) fn parse_challenge(text: &str) -> Option<Vec<u8>> {
    let lower = |b: &u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    if text.len() != 64 || !text.as_bytes().iter().all(lower) {
        return None;
    }
    (0..32)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok())
        .collect()
}

pub(crate) fn valid_tx(tx: &str) -> bool {
    (22..=64).contains(&tx.len())
        && tx
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn problem_name(problem: Problem) -> &'static str {
    match problem {
        Problem::Unavailable | Problem::WrongIssuer => "provider_unavailable",
        Problem::Untrusted => "auth_failed",
    }
}

pub(super) async fn start(
    address: Address,
    Shared(state): Shared<State>,
    Query(params): Query<Params>,
) -> Result<Response> {
    let get = |name: &str| params.get(name).map(String::as_str);
    let tx = get("tx").filter(|tx| valid_tx(tx));
    let Some(back) = return_named(get("return")) else {
        return Ok(send_back(
            &state,
            Return::Web,
            tx,
            ("error", "invalid_return"),
        ));
    };
    let fail = |error| Ok(send_back(&state, back, tx, ("error", error)));
    let one = limited_from(&state, "visit", &address, 30, 30).await;
    if one.is_err() || limited(&state, "visit", 600, 600).await.is_err() {
        return fail("rate_limited");
    }
    let challenge = get("challenge").and_then(parse_challenge);
    let (Some(tx), Some(challenge)) = (tx, challenge) else {
        return fail("invalid_request");
    };
    let config = {
        let mut db = state.pool().acquire().await?;
        let settings = settings::load(&state, &mut db).await?;
        get("provider").and_then(|id| settings.provider(id))
    };
    let Some(config) = config else {
        return fail("invalid_provider");
    };
    let (visit, browser) = (secret(), secret());
    let verifier = derived("pkce", &browser, &visit);
    let trip = Trip {
        redirect: &callback_url(&state, config.id),
        state: &visit,
        nonce: &derived("nonce", &browser, &visit),
        verifier: &verifier,
    };
    let s256 = URL_SAFE_NO_PAD.encode(digest(&verifier));
    let page = match providers::authorize(&state, &config, &trip, &s256).await {
        Ok(page) => page,
        Err(problem) => return fail(problem_name(problem)),
    };
    sqlx::query(
        "INSERT INTO provider_visits (state_hash, cookie_hash, provider, return_to, challenge,
            tx, expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(digest(&visit))
    .bind(digest(&browser))
    .bind(config.id)
    .bind(return_name(back))
    .bind(challenge)
    .bind(tx)
    .bind(state.now() + VISIT_MS)
    .execute(state.pool())
    .await?;
    let cookie = visit_cookie(&visit, &browser, VISIT_MS / 1000 + 30);
    Ok(redirect(page.as_str(), Some(cookie)))
}

/// Apple comes back with a POST from its own site, and then the browser holds
/// the cookie back. Another redirect makes it a plain visit, with the cookie.
pub(super) async fn posted(
    address: Address,
    Shared(state): Shared<State>,
    Path(provider): Path<String>,
    body: body::Body,
) -> Response {
    if provider != "apple" {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let lost = |error| send_back(&state, Return::Web, None, ("error", error));
    // Anybody can send something here, so nothing is read before this.
    let one = limited_from(&state, "callback-form", &address, 60, 60).await;
    if one.is_err() {
        return lost("rate_limited");
    }
    let Ok(sent) = taken(&state, &address, body, MAX_FORM).await else {
        return lost("invalid_request");
    };
    let form: Params = form_urlencoded::parse(&sent.bytes).into_owned().collect();
    let mut query = form_urlencoded::Serializer::new(String::new());
    for name in ["code", "state", "error", "iss"] {
        if let Some(value) = form.get(name) {
            query.append_pair(name, value);
        }
    }
    if let Some(name) = form.get("user").and_then(|user| apple_name(user)) {
        query.append_pair("name", &name);
    }
    let url = callback_url(&state, "apple");
    redirect(&format!("{url}?{}", query.finish()), None)
}

/// Apple shares the name only here and only the first time. It is just a
/// suggestion for the display name, so it needs no proof.
fn apple_name(user: &str) -> Option<String> {
    let user: Value = serde_json::from_str(user).ok()?;
    let part = |name: &str| user["name"][name].as_str().unwrap_or_default().to_owned();
    accounts::name(&format!("{} {}", part("firstName"), part("lastName"))).ok()
}

pub(super) async fn callback(
    address: Address,
    shared: Shared<State>,
    Path(provider): Path<String>,
    headers: HeaderMap,
    Query(params): Query<Params>,
) -> Result<Response> {
    // The generic provider has a path of its own.
    if provider == "oidc" {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    come_back(&address, &shared.0, &provider, &headers, &params).await
}

pub(super) async fn callback_oidc(
    address: Address,
    shared: Shared<State>,
    headers: HeaderMap,
    Query(params): Query<Params>,
) -> Result<Response> {
    come_back(&address, &shared.0, "oidc", &headers, &params).await
}

/// An error that a client may show. Anything else could be someone's text.
pub(crate) fn provider_error(error: &str) -> &'static str {
    match error {
        "access_denied" | "user_cancelled_authorize" | "user_cancelled_login" => "auth_cancelled",
        "temporarily_unavailable" | "server_error" => "provider_unavailable",
        _ => "auth_failed",
    }
}

type Row = (String, String, Vec<u8>, String, i64);

async fn come_back(
    address: &Address,
    state: &State,
    provider: &str,
    headers: &HeaderMap,
    params: &Params,
) -> Result<Response> {
    let get = |name: &str| params.get(name).map(String::as_str);
    let lost = |error| Ok(send_back(state, Return::Web, None, ("error", error)));
    if limited_from(state, "callback", address, 60, 60)
        .await
        .is_err()
    {
        return lost("rate_limited");
    }
    let Some(visit) = get("state") else {
        return lost("invalid_request");
    };
    let Some(browser) = cookie(headers, &cookie_name(visit)) else {
        return lost("state_mismatch");
    };
    // Gone with the first use, so a copy of the address does nothing. Without
    // the right cookie it stays, so a stranger can't spoil someone's visit.
    let row = sqlx::query_as::<_, Row>(
        "DELETE FROM provider_visits WHERE state_hash = $1 AND cookie_hash = $2
         RETURNING provider, return_to, challenge, tx, expires_at",
    )
    .bind(digest(visit))
    .bind(digest(browser))
    .fetch_optional(state.pool())
    .await?;
    let Some((started, back, challenge, tx, expires_at)) = row else {
        return lost("state_mismatch");
    };
    let back = return_named(Some(&back)).unwrap_or(Return::Web);
    let result = if expires_at <= state.now() {
        Err("auth_expired")
    } else if started != provider {
        Err("invalid_provider")
    } else if let Some(error) = get("error") {
        Err(provider_error(error))
    } else {
        hand_off(state, provider, &challenge, (visit, browser), params).await?
    };
    let result = match &result {
        Ok(code) => ("code", code.as_str()),
        Err(error) => ("error", *error),
    };
    let mut response = send_back(state, back, Some(&tx), result);
    let cleared = visit_cookie(visit, "", 0);
    response.headers_mut().insert(header::SET_COOKIE, cleared);
    Ok(response)
}

/// Asks the provider who came back, and keeps the answer for the client.
async fn hand_off(
    state: &State,
    provider: &str,
    challenge: &[u8],
    (visit, browser): (&str, &str),
    params: &Params,
) -> Result<std::result::Result<String, &'static str>> {
    let get = |name: &str| params.get(name).map(String::as_str);
    let Some(code) = get("code") else {
        return Ok(Err("invalid_request"));
    };
    let config = {
        let mut db = state.pool().acquire().await?;
        settings::load(state, &mut db).await?.provider(provider)
    };
    let Some(config) = config else {
        return Ok(Err("invalid_provider"));
    };
    let trip = Trip {
        redirect: &callback_url(state, provider),
        state: visit,
        nonce: &derived("nonce", browser, visit),
        verifier: &derived("pkce", browser, visit),
    };
    let back = providers::Return {
        code,
        issuer: get("iss"),
        name: get("name"),
    };
    let identity = match providers::identify(state, &config, &trip, &back).await {
        Ok(identity) => identity,
        Err(problem) => return Ok(Err(problem_name(problem))),
    };
    let code = secret();
    sqlx::query(
        "INSERT INTO handoffs (code_hash, challenge, identity, expires_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(digest(&code))
    .bind(challenge)
    .bind(serde_json::to_value(identity)?)
    .bind(state.now() + HANDOFF_MS)
    .execute(state.pool())
    .await?;
    Ok(Ok(code))
}

/// Uses up a handoff. A wrong verifier leaves it, so that a stranger can't
/// spoil it, and so does a request that fails later.
async fn collect(ctx: &mut Ctx, code: &str, verifier: &str) -> Result<Identity> {
    let now = ctx.now;
    let identity: Option<Value> = sqlx::query_scalar(
        "DELETE FROM handoffs WHERE code_hash = $1 AND challenge = $2 AND expires_at > $3
         RETURNING identity",
    )
    .bind(digest(code))
    .bind(digest(verifier))
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    let identity =
        identity.ok_or_else(|| Error::invalid("This sign-in has ended. Start again."))?;
    Ok(serde_json::from_value(identity)?)
}

/// Trades the code for a session, with the verifier that only the client has.
pub(super) async fn exchange(
    client: Client,
    Shared(state): Shared<State>,
    Body(wire): Body<Exchange>,
) -> Result<Response> {
    let mut ctx = Ctx::begin(&state, None).await?;
    let identity = collect(&mut ctx, &wire.code, &wire.verifier).await?;
    let mut ended = false;
    let sign_in = match accounts::resolve(&mut ctx, &identity, false).await? {
        Resolved::User(user, removed) => {
            ended = removed.is_some();
            let sign_in =
                sign_in::proven(&mut ctx, &user, sessions::Proof::Provider, &wire.device).await?;
            sign_in::noting(sign_in, removed)
        }
        Resolved::Unproven(email) => {
            proof::limit_mail(&state, ctx.db(), &email).await?;
            let mailed = proof::ask(&mut ctx, &email, Purpose::Provider(&identity)).await?;
            SignIn::Verify(mailed)
        }
    };
    ctx.commit().await?;
    Ok(if ended {
        sessions::respond_settled(client, sign_in)
    } else {
        sessions::respond(client, sign_in)
    })
}

/// Connects the provider to the account of whoever is signed in.
pub(super) async fn connect(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<Connect>,
) -> Result<Json<()>> {
    let mut ctx = Ctx::begin(&state, Some(caller)).await?;
    let identity = collect(&mut ctx, &wire.code, &wire.verifier).await?;
    accounts::connect(&mut ctx, &identity).await?;
    ctx.commit().await?;
    Ok(Json(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_challenge_is_a_digest_in_lower_case() {
        let good = hex(&digest("verifier"));
        assert_eq!(parse_challenge(&good), Some(digest("verifier")));
        for bad in ["", &good[1..], &good.to_uppercase(), &"é".repeat(32)] {
            assert_eq!(parse_challenge(bad), None, "{bad}");
        }
    }

    #[test]
    fn errors_come_from_a_list() {
        assert_eq!(provider_error("access_denied"), "auth_cancelled");
        assert_eq!(provider_error("<script>"), "auth_failed");
    }

    #[test]
    fn secrets_of_a_visit_need_its_cookie() {
        let one = derived("pkce", "browser", "visit");
        assert_eq!(one.len(), 43);
        assert_ne!(one, derived("nonce", "browser", "visit"));
        assert_ne!(one, derived("pkce", "another", "visit"));
        assert!(!valid_tx("short") && !valid_tx(&"a b".repeat(10)) && valid_tx(&"a".repeat(22)));
    }

    #[test]
    fn apple_shares_a_name_once() {
        let user = r#"{"name":{"firstName":"Mira","lastName":"Sol"},"email":"x"}"#;
        assert_eq!(apple_name(user).as_deref(), Some("Mira Sol"));
        assert_eq!(apple_name("{}"), None);
        assert_eq!(apple_name("junk"), None);
    }
}
