//! What an operator has to set up, and the short way to do it for GitHub.
//!
//! GitHub registers an app from a manifest. An owner presses a button in
//! Aulora and one at GitHub, and GitHub sends the browser back with a code that
//! gives this server the app's credentials. They are stored sealed, so nobody
//! copies them, edits a file or restarts anything. A deployment that sets the
//! variables itself keeps the last word.
use super::{
    MINUTE_MS, changed, open,
    provider::{self, CALENDAR_CALLBACK, Config, DRIVE_CALLBACK, GITHUB_API, GITHUB_CALLBACK},
    seal,
};
use crate::{
    Address, Answer, Caller, Ctx, Error, Handle, Request, Result, State, View, access,
    http::{Body, cookie},
    identity::{Params, confirmed, cookie_name, digest, secret, send_back, valid_tx, visit_cookie},
    limit, stored_id,
};
use anyhow::Context;
use aulora_api::{
    connections::{
        GetSetup, RemoveGithubApp, Service, Setup, SetupLevel, Source, StartApp, Started, path,
    },
    identity::Return,
};
use axum::{
    Json,
    extract::{Query, State as Shared},
    http::{HeaderMap, HeaderName, HeaderValue, header},
    response::{Html, IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;

pub(super) const REGISTERED: &str = "/oauth/github/app";
const WEBHOOK: &str = "/v2/github/webhook";
pub(super) const SEALED: &str = "connection.app";
/// GitHub gives an hour for the whole way.
const VISIT_MS: i64 = 60 * MINUTE_MS;
/// The longest name that GitHub takes. The owner can change it there.
const MAX_NAME: usize = 34;

/// An app that was registered from here. GitHub also sends a private key, and
/// it is thrown away, because nothing acts as the app itself.
#[derive(Serialize, Deserialize)]
struct App {
    client_id: String,
    client_secret: String,
    webhook_secret: Option<String>,
    slug: String,
    /// The app's settings at GitHub.
    manage: String,
}

async fn load(state: &State, db: &mut PgConnection) -> Result<Option<App>> {
    let sealed: Option<String> =
        sqlx::query_scalar("SELECT sealed FROM connection_apps WHERE service = 'github'")
            .fetch_optional(db)
            .await?;
    let app = sealed.map(|sealed| open(state, SEALED, "github", &sealed));
    app.transpose()
}

pub(super) async fn stored(state: &State, db: &mut PgConnection) -> Result<Option<Config>> {
    Ok(load(state, db).await?.map(|app| Config {
        client_id: app.client_id,
        client_secret: app.client_secret,
        webhook_secret: app.webhook_secret,
        slug: Some(app.slug),
    }))
}

/// **For `auloractl check` and the owner's overview.** What is set up, and what
/// is missing. It asks no other server and has no secret in it.
pub(crate) async fn setup(state: &State, db: &mut PgConnection) -> Result<Vec<Setup>> {
    let app = load(state, db).await?;
    let origin = &state.settings().origin;
    let list = Service::ALL.into_iter().map(|service| {
        let (id, secret) = provider::variables(service);
        let deployed = provider::from_env(state, service);
        let stored = app.as_ref().filter(|_| service == Service::Github);
        let source = match (&deployed, stored) {
            (Some(_), _) => Some(Source::Deployment),
            (None, Some(_)) => Some(Source::Registered),
            (None, None) => None,
        };
        let missing: Vec<String> = match source {
            Some(_) => vec![],
            None => [id, secret]
                .into_iter()
                .filter(|name| state.env().get(name).is_none())
                .map(str::to_owned)
                .collect(),
        };
        let hooked = match (&deployed, stored) {
            (Some(config), _) => config.webhook_secret.is_some(),
            (None, Some(app)) => app.webhook_secret.is_some(),
            (None, None) => false,
        };
        let level = match (source, missing.len()) {
            (Some(_), _) => SetupLevel::Ready,
            (None, 1) => SetupLevel::Incomplete,
            (None, _) => SetupLevel::Off,
        };
        let detail: String = match (level, service) {
            (SetupLevel::Ready, Service::Github) if !hooked => {
                "ready. Without GITHUB_APP_WEBHOOK_SECRET it asks GitHub every 15 minutes".into()
            }
            (SetupLevel::Ready, _) => "ready".into(),
            (SetupLevel::Incomplete, _) => format!("{} is missing", missing.join(", ")),
            (SetupLevel::Off, Service::Github) => {
                "not set up, so nobody can browse GitHub. An owner can register an app in the \
                 server settings"
                    .into()
            }
            (SetupLevel::Off, _) => format!("not set up. Set {id} and {secret}"),
        };
        let callback = match service {
            Service::Github => GITHUB_CALLBACK,
            Service::GoogleCalendar => CALENDAR_CALLBACK,
            Service::GoogleDrive => DRIVE_CALLBACK,
        };
        Setup {
            service,
            level,
            detail,
            source,
            missing,
            callback: format!("{origin}{callback}"),
            webhook: (service == Service::Github).then(|| format!("{origin}{WEBHOOK}")),
            manage_url: stored
                .filter(|_| source == Some(Source::Registered))
                .map(|app| app.manage.clone()),
        }
    });
    Ok(list.collect())
}

impl Answer for GetSetup {
    async fn run(self, view: &mut View) -> Result<Vec<Setup>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        if !access::member(view.db(), &user, false, now)
            .await?
            .is_owner()
        {
            return Err(Error::denied());
        }
        setup(&state, view.db()).await
    }
}

/// GitHub's rule for the name of an organization.
fn login(name: &str) -> bool {
    (1..=39).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !name.starts_with('-')
}

async fn free(state: &State, db: &mut PgConnection) -> Result<()> {
    if provider::from_env(state, Service::Github).is_some() {
        return Err(Error::conflict(
            "The deployment sets GITHUB_APP_CLIENT_ID. Remove it there first.",
        ));
    }
    if load(state, db).await?.is_some() {
        return Err(Error::conflict(
            "This server already has a GitHub App. Remove it first.",
        ));
    }
    Ok(())
}

fn return_name(back: Return) -> &'static str {
    match back {
        Return::App => "app",
        Return::Link => "link",
        Return::Web => "web",
    }
}
fn return_named(name: &str) -> Return {
    match name {
        "app" => Return::App,
        "link" => Return::Link,
        _ => Return::Web,
    }
}

pub(super) async fn start(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<StartApp>,
) -> Result<Json<Started>> {
    if !valid_tx(&wire.tx)
        || wire
            .organization
            .as_deref()
            .is_some_and(|name| !login(name))
    {
        return Err(Error::invalid(
            "The transaction or the organization's name is malformed.",
        ));
    }
    let (user, session) = (caller.user.clone(), caller.session.clone());
    let ticket = secret();
    let mut ctx = Ctx::begin(&state, Some(caller)).await?;
    let now = ctx.now;
    access::require_owner(ctx.db(), &user, now).await?;
    confirmed(&mut ctx).await?;
    free(&state, ctx.db()).await?;
    sqlx::query(
        "INSERT INTO connection_app_visits (ticket_hash, user_id, session_id, organization,
            return_to, tx, expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(digest(&ticket))
    .bind(user.as_str())
    .bind(session.as_str())
    .bind(&wire.organization)
    .bind(return_name(wire.return_to))
    .bind(&wire.tx)
    .bind(now + VISIT_MS)
    .execute(ctx.db())
    .await?;
    ctx.commit().await?;
    let origin = &state.settings().origin;
    let url = format!("{origin}{}?ticket={ticket}", path::GITHUB_APP_GO);
    Ok(Json(Started { url }))
}

/// The least that the features need. Comments on pull requests count as
/// changes of them.
fn manifest(origin: &str) -> Value {
    let host = origin.split_once("://").map_or(origin, |(_, host)| host);
    let name: String = format!("Aulora {host}").chars().take(MAX_NAME).collect();
    let mut manifest = json!({
        "name": name.trim(),
        "url": origin,
        "description": "Shows people their own issues and pull requests in Aulora.",
        "redirect_url": format!("{origin}{REGISTERED}"),
        "callback_urls": [format!("{origin}{GITHUB_CALLBACK}")],
        // Otherwise only the owner's own repositories could take part. It gives
        // nobody else access to this server.
        "public": true,
        "default_permissions": {
            "metadata": "read", "issues": "write", "pull_requests": "write",
        },
    });
    // GitHub can't reach a server without a public address. It is asked now
    // and then instead.
    if origin.starts_with("https://") {
        manifest["hook_attributes"] = json!({"url": format!("{origin}{WEBHOOK}"), "active": true});
        manifest["default_events"] = json!(["issues", "pull_request", "pull_request_review"]);
    }
    manifest
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

const STYLE: &str = "body{font:1rem/1.5 system-ui;max-width:32rem;margin:4rem auto;padding:0 1rem}\
                     button{font:inherit;padding:.5rem 1rem}";

/// Allows the page its form and exactly this style.
fn policy() -> String {
    format!(
        "default-src 'none'; style-src 'sha256-{}'; form-action https://github.com; \
         frame-ancestors 'none'; base-uri 'none'",
        STANDARD.encode(digest(STYLE))
    )
}

/// GitHub wants a form, so this is the one page that the server writes itself.
/// It has no script.
fn page(origin: &str, organization: Option<&str>, visit: &str) -> String {
    let place = match organization {
        Some(name) => format!("https://github.com/organizations/{name}/settings/apps/new"),
        None => "https://github.com/settings/apps/new".into(),
    };
    let manifest = escaped(&manifest(origin).to_string());
    format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\"><title>Register a GitHub App</title>\
         <style>{STYLE}</style>\
         <h1>Register a GitHub App</h1>\
         <p>GitHub shows you the app once more. It can read and comment on issues and pull \
         requests, only in repositories that their owners choose, and only for people who \
         connect their account.</p>\
         <form method=\"post\" action=\"{place}?state={visit}\">\
         <input type=\"hidden\" name=\"manifest\" value=\"{manifest}\">\
         <button autofocus>Continue to GitHub</button></form></html>"
    )
}

async fn limited(state: &State, address: &Address) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    let key = format!("connect-app:{}", address.as_str());
    limit::take(&mut db, state.now(), &key, 30, 30).await
}

pub(super) async fn go(
    address: Address,
    Shared(state): Shared<State>,
    Query(params): Query<Params>,
) -> Result<Response> {
    limited(&state, &address).await?;
    let ticket = params.get("ticket").map(String::as_str).unwrap_or_default();
    let (visit, browser) = (secret(), secret());
    let organization = sqlx::query_scalar::<_, Option<String>>(
        "UPDATE connection_app_visits SET ticket_hash = NULL, state_hash = $2, cookie_hash = $3
         WHERE ticket_hash = $1 AND expires_at > $4 RETURNING organization",
    )
    .bind(digest(ticket))
    .bind(digest(&visit))
    .bind(digest(&browser))
    .bind(state.now())
    .fetch_optional(state.pool())
    .await?;
    let Some(organization) = organization else {
        let error = ("error", "auth_expired");
        return Ok(send_back(&state, Return::Web, None, error));
    };
    let html = page(&state.settings().origin, organization.as_deref(), &visit);
    let mut response = Html(html).into_response();
    let headers = response.headers_mut();
    let cookie = visit_cookie(&visit, &browser, VISIT_MS / 1000);
    headers.insert(header::SET_COOKIE, cookie);
    let policy = HeaderValue::from_str(&policy()).context("the policy is no header")?;
    headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    let fixed: [(HeaderName, &'static str); 3] = [
        (header::CACHE_CONTROL, "no-store"),
        // GitHub sees which server it is, and not the ticket in the address.
        (header::REFERRER_POLICY, "strict-origin"),
        (header::X_FRAME_OPTIONS, "DENY"),
    ];
    for (name, value) in fixed {
        headers.insert(name, HeaderValue::from_static(value));
    }
    Ok(response)
}

pub(super) async fn come_back(
    address: Address,
    Shared(state): Shared<State>,
    headers: HeaderMap,
    Query(params): Query<Params>,
) -> Result<Response> {
    let get = |name: &str| params.get(name).map(String::as_str);
    let lost = |error| Ok(send_back(&state, Return::Web, None, ("error", error)));
    if limited(&state, &address).await.is_err() {
        return lost("rate_limited");
    }
    let Some(visit) = get("state") else {
        return lost("invalid_request");
    };
    let Some(browser) = cookie(&headers, &cookie_name(visit)) else {
        return lost("state_mismatch");
    };
    let row = sqlx::query_as::<_, (String, String, String, String, i64)>(
        "DELETE FROM connection_app_visits WHERE state_hash = $1 AND cookie_hash = $2
         RETURNING user_id, session_id, return_to, tx, expires_at",
    )
    .bind(digest(visit))
    .bind(digest(browser))
    .fetch_optional(state.pool())
    .await?;
    let Some((user, session, back, tx, expires_at)) = row else {
        return lost("state_mismatch");
    };
    let result = match get("code") {
        _ if expires_at <= state.now() => Err("auth_expired"),
        Some(code) => register(&state, &user, &session, code).await?,
        None => Err("auth_cancelled"),
    };
    let result = match result {
        Ok(()) => ("done", "github-app"),
        Err(error) => ("error", error),
    };
    let mut response = send_back(&state, return_named(&back), Some(&tx), result);
    let cleared = visit_cookie(visit, "", 0);
    response.headers_mut().insert(header::SET_COOKIE, cleared);
    Ok(response)
}

/// Trades GitHub's code for the app and keeps it.
async fn register(
    state: &State,
    user: &str,
    session: &str,
    code: &str,
) -> Result<std::result::Result<(), &'static str>> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if !(1..=128).contains(&code.len()) || !code.bytes().all(plain) {
        return Ok(Err("invalid_request"));
    }
    let request = Request::post(
        format!("{GITHUB_API}/app-manifests/{code}/conversions"),
        "application/json",
        "{}",
    )
    .header("accept", "application/vnd.github+json");
    let Ok(reply) = state.outbound().send(request).await else {
        return Ok(Err("provider_unavailable"));
    };
    if !reply.ok() {
        return Ok(Err("auth_failed"));
    }
    let Some(app) = app(&reply.body) else {
        return Ok(Err("provider_unavailable"));
    };
    let user = stored_id(user.to_owned())?;
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    // The way took a while. The person must still be here, and an owner.
    let here = sqlx::query(
        "SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.id = $1 AND s.revoked_at IS NULL AND s.expires_at > $2
            AND u.disabled_at IS NULL FOR SHARE OF s",
    )
    .bind(session)
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    if here.is_none() || access::require_owner(ctx.db(), &user, now).await.is_err() {
        return Ok(Err("auth_failed"));
    }
    if free(state, ctx.db()).await.is_err() {
        return Ok(Err("already_registered"));
    }
    let saved = sqlx::query(
        "INSERT INTO connection_apps (service, sealed, created_at) VALUES ('github', $1, $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(seal(state, SEALED, "github", &app)?)
    .bind(now)
    .execute(ctx.db())
    .await?;
    if saved.rows_affected() == 0 {
        return Ok(Err("already_registered"));
    }
    let metadata = json!({"service": Service::Github, "app": app.slug, "by": user});
    access::audit(&mut ctx, "connections.registerApp", None, metadata).await?;
    changed(&mut ctx, &user, Service::Github);
    ctx.commit().await?;
    Ok(Ok(()))
}

fn app(body: &[u8]) -> Option<App> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let text = |name: &str| value[name].as_str().map(str::to_owned);
    Some(App {
        client_id: text("client_id")?,
        client_secret: text("client_secret")?,
        webhook_secret: text("webhook_secret"),
        slug: text("slug").filter(|slug| login(slug))?,
        manage: text("html_url").filter(|url| url.starts_with("https://github.com/"))?,
    })
}

impl Handle for RemoveGithubApp {
    /// Grants of the old app end with the first use under another one, or at
    /// once when the owner deletes the app at GitHub.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::require_owner(ctx.db(), &user, now).await?;
        confirmed(ctx).await?;
        let gone = sqlx::query("DELETE FROM connection_apps WHERE service = 'github'")
            .execute(ctx.db())
            .await?;
        if gone.rows_affected() == 0 {
            return Err(Error::not_found());
        }
        let metadata = json!({"service": Service::Github});
        access::audit(ctx, "connections.removeApp", None, metadata).await?;
        changed(ctx, &user, Service::Github);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_asks_for_little_and_fits_github() {
        let long = format!("https://{}.example", "team".repeat(20));
        let asked = manifest(&long);
        assert_eq!(asked["name"].as_str().unwrap().len(), MAX_NAME);
        assert_eq!(
            asked["callback_urls"],
            json!([format!("{long}/oauth/github")])
        );
        assert_eq!(
            asked["hook_attributes"]["url"],
            format!("{long}/v2/github/webhook")
        );
        let permissions = json!({"metadata": "read", "issues": "write", "pull_requests": "write"});
        assert_eq!(asked["default_permissions"], permissions);
        // Nobody can reach this one from outside.
        let local = manifest("http://localhost:38200");
        assert!(local["hook_attributes"].is_null() && local["default_events"].is_null());
    }

    #[test]
    fn nothing_breaks_out_of_the_page() {
        let html = page("https://team.example", Some("octo"), "state");
        assert!(html.contains("action=\"https://github.com/organizations/octo/settings/apps/new?"));
        assert!(html.contains("&quot;redirect_url&quot;") && !html.contains("<script"));
        assert_eq!(escaped("\"<a>&"), "&quot;&lt;a&gt;&amp;");
        for bad in ["", "-a", "a/b", "a\"b", &"a".repeat(40)] {
            assert!(!login(bad), "{bad}");
        }
    }
}
