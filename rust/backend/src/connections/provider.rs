//! What is particular to GitHub and Google: addresses, scopes and the token
//! requests. Written from their public documentation, which the README lists.
use super::{app, revoke::Spent, visit::Trip};
use crate::{Error, Request, Result, State};
use aulora_api::{
    Id,
    connections::{Access, Account, Service},
};
use axum::http::Method;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use url::{Url, form_urlencoded};

/// Exactly these addresses have to be registered at the services. Google's
/// picker has the one that the architecture names.
pub(super) const GITHUB_CALLBACK: &str = "/oauth/github";
pub(super) const CALENDAR_CALLBACK: &str = "/oauth/google/calendar";
pub(super) const DRIVE_CALLBACK: &str = "/oauth/google/picker";

const GITHUB_AUTHORIZE: &str = "https://github.com/login/oauth/authorize";
const GITHUB_TOKEN: &str = "https://github.com/login/oauth/access_token";
pub(crate) const GITHUB_API: &str = "https://api.github.com";
const GOOGLE_AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_REVOKE: &str = "https://oauth2.googleapis.com/revoke";
pub(crate) const GOOGLE_API: &str = "https://www.googleapis.com";

const CALENDAR_LIST: &str = "https://www.googleapis.com/auth/calendar.calendarlist.readonly";
const CALENDAR_READ: &str = "https://www.googleapis.com/auth/calendar.events.readonly";
const CALENDAR_WRITE: &str = "https://www.googleapis.com/auth/calendar.events";
/// Only when others are busy. Who unticks it still has their own events.
const CALENDAR_BUSY: &str = "https://www.googleapis.com/auth/calendar.events.freebusy";
const DRIVE_FILE: &str = "https://www.googleapis.com/auth/drive.file";

pub(crate) fn service_name(service: Service) -> &'static str {
    match service {
        Service::Github => "github",
        Service::GoogleCalendar => "google_calendar",
        Service::GoogleDrive => "google_drive",
    }
}

pub(super) fn service(name: &str) -> Result<Service> {
    Service::ALL
        .into_iter()
        .find(|service| service_name(*service) == name)
        .ok_or_else(|| anyhow::anyhow!("a stored service is unknown").into())
}

/// What the operator registered. Never printed.
pub(crate) struct Config {
    pub client_id: String,
    pub client_secret: String,
    /// Only for GitHub, like the next one.
    pub webhook_secret: Option<String>,
    pub slug: Option<String>,
}

pub(super) fn variables(service: Service) -> (&'static str, &'static str) {
    match service {
        Service::Github => ("GITHUB_APP_CLIENT_ID", "GITHUB_APP_CLIENT_SECRET"),
        Service::GoogleCalendar => ("GOOGLE_CALENDAR_CLIENT_ID", "GOOGLE_CALENDAR_CLIENT_SECRET"),
        Service::GoogleDrive => ("GOOGLE_DRIVE_CLIENT_ID", "GOOGLE_DRIVE_CLIENT_SECRET"),
    }
}

/// It needs both values. They aren't those of signing in, which stay with
/// identity.
pub(super) fn from_env(state: &State, service: Service) -> Option<Config> {
    let (id, secret) = variables(service);
    let get = |name: &str| state.env().get(name).map(str::to_owned);
    let github = |name: &str| get(name).filter(|_| service == Service::Github);
    Some(Config {
        client_id: get(id)?,
        client_secret: get(secret)?,
        webhook_secret: github("GITHUB_APP_WEBHOOK_SECRET"),
        slug: github("GITHUB_APP_SLUG"),
    })
}

/// `None` hides the service.
pub(super) async fn config(
    state: &State,
    db: &mut PgConnection,
    service: Service,
) -> Result<Option<Config>> {
    match from_env(state, service) {
        None if service == Service::Github => app::stored(state, db).await,
        config => Ok(config),
    }
}

/// [`config`] outside a transaction.
pub(crate) async fn configured(state: &State, service: Service) -> Result<Option<Config>> {
    let mut db = state.pool().acquire().await?;
    config(state, &mut db, service).await
}

pub(super) fn callback_url(state: &State, service: Service) -> String {
    let path = match service {
        Service::Github => GITHUB_CALLBACK,
        Service::GoogleCalendar => CALENDAR_CALLBACK,
        Service::GoogleDrive => DRIVE_CALLBACK,
    };
    format!("{}{path}", state.settings().origin)
}

/// What these scopes allow.
pub(crate) fn access(service: Service, scopes: &[String]) -> Access {
    let writes = scopes.iter().any(|scope| scope == CALENDAR_WRITE);
    match service {
        Service::GoogleCalendar if !writes => Access::Read,
        _ => Access::Write,
    }
}

/// Whether these scopes allow to ask when others are busy.
pub(crate) fn sees_busy(scopes: &[String]) -> bool {
    scopes.iter().any(|scope| scope == CALENDAR_BUSY)
}

/// People can untick single permissions at Google.
fn complete(service: Service, scopes: &[String]) -> bool {
    let has = |wanted: &str| scopes.iter().any(|scope| scope == wanted);
    match service {
        // Always empty: a GitHub App's permissions are set by its operator.
        Service::Github => true,
        Service::GoogleCalendar => {
            has(CALENDAR_LIST) && (has(CALENDAR_READ) || has(CALENDAR_WRITE))
        }
        Service::GoogleDrive => has(DRIVE_FILE),
    }
}

/// Never printed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Tokens {
    pub access: String,
    /// Missing only for a GitHub App whose operator switched expiry off.
    pub refresh: Option<String>,
}

/// Everything that a finished visit brought.
#[derive(Serialize, Deserialize)]
pub(super) struct Gift {
    /// Whose grant it is. Another client can't use it.
    pub client: String,
    pub account: Account,
    pub scopes: Vec<String>,
    pub tokens: Tokens,
    pub expires_at: Option<i64>,
    pub picked: Vec<String>,
}

impl Gift {
    pub fn spent(&self, service: Service) -> Spent<'_> {
        Spent {
            service,
            client: &self.client,
            account: &self.account.id,
            tokens: &self.tokens,
            expires_at: self.expires_at,
        }
    }
}

/// Why a token request brought nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refused {
    /// The code or refresh token is used up, expired or revoked.
    Dead,
    /// Anything that another try or the operator can fix.
    Unavailable,
}

/// The service's page to send the browser to. `known` is the account that has
/// to be chosen again.
pub(super) fn authorize(
    config: &Config,
    trip: &Trip<'_>,
    access: Access,
    known: Option<&Account>,
    challenge: &str,
) -> Result<Url> {
    let page = match trip.service {
        Service::Github => GITHUB_AUTHORIZE,
        _ => GOOGLE_AUTHORIZE,
    };
    let mut page = Url::parse(page).map_err(anyhow::Error::from)?;
    let mut query = page.query_pairs_mut();
    query
        .append_pair("client_id", &config.client_id)
        .append_pair("redirect_uri", trip.redirect)
        .append_pair("response_type", "code")
        .append_pair("state", trip.state)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256");
    match trip.service {
        Service::Github => {
            // The only scope of a GitHub App: a token that expires, also if
            // the operator hasn't chosen that.
            query.append_pair("scope", "offline_access");
            match known {
                Some(account) => query.append_pair("login", &account.name),
                None => query.append_pair("prompt", "select_account"),
            };
        }
        Service::GoogleCalendar => {
            let events = match access {
                Access::Read => CALENDAR_READ,
                Access::Write => CALENDAR_WRITE,
            };
            // `include_granted_scopes` stays off. It would add what the same
            // project was granted for signing in.
            query
                .append_pair(
                    "scope",
                    &format!("openid email {CALENDAR_LIST} {CALENDAR_BUSY} {events}"),
                )
                .append_pair("access_type", "offline");
            match known {
                Some(account) => query
                    .append_pair("login_hint", &account.id)
                    .append_pair("prompt", "consent"),
                None => query.append_pair("prompt", "select_account consent"),
            };
        }
        Service::GoogleDrive => {
            // The picker takes no other scope and exactly this prompt.
            query
                .append_pair("scope", DRIVE_FILE)
                .append_pair("access_type", "offline")
                .append_pair("prompt", "consent")
                .append_pair("trigger_onepick", "true")
                .append_pair("allow_multiple", "true");
            if let Some(account) = known {
                query.append_pair("login_hint", &account.name);
            }
        }
    }
    drop(query);
    Ok(page)
}

fn form(pairs: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

/// Both services take the client's secret in the form. Google reports a dead
/// token with status 400, GitHub with status 200.
async fn ask(
    state: &State,
    config: &Config,
    service: Service,
    pairs: &[(&str, &str)],
) -> Result<Value, Refused> {
    let url = match service {
        Service::Github => GITHUB_TOKEN,
        _ => GOOGLE_TOKEN,
    };
    let client = [
        ("client_id", config.client_id.as_str()),
        ("client_secret", config.client_secret.as_str()),
    ];
    let body = form(&[&client[..], pairs].concat());
    let request = Request::post(url, "application/x-www-form-urlencoded", body)
        .header("accept", "application/json");
    let reply = state.outbound().send(request).await;
    let reply = reply.map_err(|_| Refused::Unavailable)?;
    let value: Value = serde_json::from_slice(&reply.body).map_err(|_| Refused::Unavailable)?;
    match value["error"].as_str() {
        None if reply.ok() => Ok(value),
        Some("invalid_grant" | "bad_refresh_token" | "bad_verification_code") => Err(Refused::Dead),
        Some(
            "invalid_client"
            | "deleted_client"
            | "unauthorized_client"
            | "incorrect_client_credentials"
            | "redirect_uri_mismatch",
        ) => {
            let name = service_name(service);
            eprintln!("{name} refuses this server's client ID, secret or callback address");
            Err(Refused::Unavailable)
        }
        _ => Err(Refused::Unavailable),
    }
}

/// The tokens of an answer, and when the first of them expires.
fn tokens(value: &Value, now: i64) -> Result<(Tokens, Option<i64>), Refused> {
    let text = |name: &str| {
        let text = value[name].as_str().filter(|text| !text.is_empty());
        text.map(str::to_owned)
    };
    let access = text("access_token").ok_or(Refused::Unavailable)?;
    let expires_at = value["expires_in"]
        .as_i64()
        .map(|seconds| now.saturating_add(seconds.max(0).saturating_mul(1000)));
    let refresh = text("refresh_token");
    Ok((Tokens { access, refresh }, expires_at))
}

/// Trades a refresh token. GitHub ends the old pair with it.
pub(super) async fn refresh(
    state: &State,
    config: &Config,
    service: Service,
    token: &str,
) -> Result<(Tokens, Option<i64>), Refused> {
    let pairs = [("grant_type", "refresh_token"), ("refresh_token", token)];
    let value = ask(state, config, service, &pairs).await?;
    let (mut fresh, expires_at) = tokens(&value, state.now())?;
    // Google sends one only if it replaces the old one.
    fresh.refresh.get_or_insert_with(|| token.to_owned());
    Ok((fresh, expires_at))
}

/// Why a visit brought nothing, as the client hears it.
pub(super) enum Failed {
    Error(&'static str),
    /// There are tokens already, and they have to be given back.
    Unwanted(&'static str, Box<Gift>),
}

impl From<Refused> for Failed {
    fn from(refused: Refused) -> Self {
        Self::Error(match refused {
            Refused::Dead => "auth_failed",
            Refused::Unavailable => "provider_unavailable",
        })
    }
}

/// Trades the code and finds out whose account it is.
pub(super) async fn redeem(
    state: &State,
    config: &Config,
    trip: &Trip<'_>,
    code: &str,
    picked: Vec<String>,
) -> Result<Gift, Failed> {
    let mut pairs = vec![
        ("code", code),
        ("redirect_uri", trip.redirect),
        ("code_verifier", trip.verifier),
    ];
    if trip.service != Service::Github {
        pairs.push(("grant_type", "authorization_code"));
    }
    let value = ask(state, config, trip.service, &pairs).await?;
    let (tokens, expires_at) = tokens(&value, state.now())?;
    let account = match trip.service {
        Service::Github => github_account(state, &tokens.access).await,
        Service::GoogleCalendar => id_token(&value, config, state.now()),
        Service::GoogleDrive => drive_account(state, &tokens.access).await,
    };
    let scopes: Vec<String> = value["scope"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let account = account.ok_or(Failed::Error("provider_unavailable"))?;
    let gift = Gift {
        client: config.client_id.clone(),
        account,
        scopes,
        tokens,
        expires_at,
        picked,
    };
    if !complete(trip.service, &gift.scopes) {
        return Err(Failed::Unwanted("scope_missing", Box::new(gift)));
    }
    if gift.tokens.refresh.is_none() && trip.service != Service::Github {
        return Err(Failed::Unwanted("auth_failed", Box::new(gift)));
    }
    Ok(gift)
}

async fn read(state: &State, url: &str, token: &str) -> Option<Value> {
    let request = Request::get(url)
        .header("authorization", format!("Bearer {token}"))
        .header("accept", "application/json");
    let reply = state.outbound().send(request).await.ok()?;
    if !reply.ok() {
        return None;
    }
    serde_json::from_slice(&reply.body).ok()
}

async fn github_account(state: &State, token: &str) -> Option<Account> {
    let user = read(state, &format!("{GITHUB_API}/user"), token).await?;
    Some(Account {
        id: user["id"].as_u64()?.to_string(),
        name: user["login"].as_str()?.to_owned(),
    })
}

const ABOUT: &str =
    "https://www.googleapis.com/drive/v3/about?fields=user(permissionId,emailAddress)";

/// The picker's scope can't be combined with `openid`, so Drive itself says who
/// it is. The sync engine compares the same ID.
async fn drive_account(state: &State, token: &str) -> Option<Account> {
    let about = read(state, ABOUT, token).await?;
    Some(Account {
        id: about["user"]["permissionId"].as_str()?.to_owned(),
        name: about["user"]["emailAddress"].as_str()?.to_owned(),
    })
}

/// Reads an ID token that came straight from Google over TLS. OpenID Connect
/// Core 3.1.3.7 lets that stand in for checking the signature.
fn id_token(value: &Value, config: &Config, now: i64) -> Option<Account> {
    let payload = value["id_token"].as_str()?.split('.').nth(1)?;
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
    let issuer = claims["iss"].as_str()?;
    let ours = ["https://accounts.google.com", "accounts.google.com"].contains(&issuer)
        && claims["aud"] == config.client_id.as_str()
        && claims["exp"].as_i64()? > now / 1000 - 60;
    let account = Account {
        id: claims["sub"].as_str()?.to_owned(),
        name: claims["email"].as_str()?.to_owned(),
    };
    ours.then_some(account)
}

/// A cheap request that only works while the grant does.
pub(super) async fn probe(state: &State, connection: &Id) -> Result<Option<&'static str>> {
    let name: Option<String> = sqlx::query_scalar("SELECT service FROM connections WHERE id = $1")
        .bind(connection.as_str())
        .fetch_optional(state.pool())
        .await?;
    let Some(name) = name else { return Ok(None) };
    Ok(Some(match service(&name)? {
        Service::Github => "https://api.github.com/user",
        Service::GoogleCalendar => {
            "https://www.googleapis.com/calendar/v3/users/me/calendarList?maxResults=1"
        }
        Service::GoogleDrive => ABOUT,
    }))
}

/// Ends the grant at the service. With `only_this`, other tokens of the same
/// account go on. Google can't do that, so don't ask it to.
pub(super) async fn revoke(
    state: &State,
    config: &Config,
    service: Service,
    tokens: &Tokens,
    only_this: bool,
) -> Result<()> {
    let request = match service {
        Service::Github => {
            let what = if only_this { "token" } else { "grant" };
            let url = format!(
                "{GITHUB_API}/applications/{}/{what}",
                form_urlencoded::byte_serialize(config.client_id.as_bytes()).collect::<String>()
            );
            let pair = format!("{}:{}", config.client_id, config.client_secret);
            let mut request = Request::new(Method::DELETE, url)
                .header("authorization", format!("Basic {}", STANDARD.encode(pair)))
                .header("accept", "application/vnd.github+json")
                .header("content-type", "application/json");
            request.body = json!({"access_token": tokens.access})
                .to_string()
                .into_bytes();
            request
        }
        _ => {
            let token = tokens.refresh.as_deref().unwrap_or(&tokens.access);
            let body = form(&[("token", token)]);
            Request::post(GOOGLE_REVOKE, "application/x-www-form-urlencoded", body)
        }
    };
    let reply = state.outbound().send(request).await;
    // A token that the service doesn't know any more is as good as revoked.
    match reply.map(|reply| reply.status) {
        Ok(200..=299 | 400 | 404 | 422) => Ok(()),
        _ => Err(Error::new(
            aulora_api::Code::Unavailable,
            "The service didn't take the grant back.",
        )),
    }
}

/// Google stops sending to this address. A channel that is gone is fine.
pub(super) async fn stop_channel(state: &State, access: &str, channel: &Value) {
    let url = format!("{GOOGLE_API}/calendar/v3/channels/stop");
    let request = Request::post(url, "application/json", channel.to_string())
        .header("authorization", format!("Bearer {access}"));
    // It ends by itself within days, so one try is enough.
    let _ = state.outbound().send(request).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            client_id: "client".into(),
            client_secret: "synthetic".into(),
            webhook_secret: None,
            slug: None,
        }
    }

    fn page(service: Service, access: Access, known: Option<&Account>) -> Vec<(String, String)> {
        let trip = Trip {
            service,
            redirect: "https://team.example/cb",
            state: "s",
            verifier: "v",
        };
        let page = authorize(&config(), &trip, access, known, "c").unwrap();
        page.query_pairs().into_owned().collect()
    }

    fn value<'a>(page: &'a [(String, String)], name: &str) -> Option<&'a str> {
        let mut found = page.iter().filter(|(key, _)| key == name);
        let one = found.next().map(|(_, value)| value.as_str());
        assert!(found.next().is_none(), "{name} is there twice");
        one
    }

    #[test]
    fn no_service_asks_for_what_another_needs() {
        let read = page(Service::GoogleCalendar, Access::Read, None);
        let scopes = value(&read, "scope").unwrap();
        assert!(scopes.contains(CALENDAR_READ) && !scopes.contains("drive"));
        assert!(scopes.contains(CALENDAR_BUSY));
        assert!(!scopes.split(' ').any(|scope| scope == CALENDAR_WRITE));
        assert_eq!(value(&read, "include_granted_scopes"), None);
        let write = page(Service::GoogleCalendar, Access::Write, None);
        let scopes = value(&write, "scope").unwrap();
        assert!(scopes.split(' ').any(|scope| scope == CALENDAR_WRITE));
        let drive = page(Service::GoogleDrive, Access::Write, None);
        assert_eq!(value(&drive, "scope"), Some(DRIVE_FILE));
        assert_eq!(value(&drive, "trigger_onepick"), Some("true"));
        assert_eq!(value(&drive, "prompt"), Some("consent"));
        for page in [read, write, drive] {
            assert_eq!(value(&page, "access_type"), Some("offline"));
            assert_eq!(value(&page, "code_challenge_method"), Some("S256"));
        }
    }

    #[test]
    fn reconnecting_names_the_account() {
        let account = Account {
            id: "7".into(),
            name: "mira".into(),
        };
        let github = page(Service::Github, Access::Write, Some(&account));
        assert_eq!(value(&github, "login"), Some("mira"));
        let calendar = page(Service::GoogleCalendar, Access::Read, Some(&account));
        assert_eq!(value(&calendar, "login_hint"), Some("7"));
    }

    #[test]
    fn an_id_token_must_be_for_us() {
        let now = 1_800_000_000_000;
        let read = |claims: Value| {
            let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
            let answer = json!({"id_token": format!("e30.{payload}.sig")});
            id_token(&answer, &config(), now).map(|account| account.id)
        };
        let claims = |issuer: &str, audience: &str, expires: i64| json!({"iss": issuer, "aud": audience, "exp": expires, "sub": "1", "email": "a@b.example"});
        let google = "https://accounts.google.com";
        let later = now / 1000 + 60;
        assert_eq!(read(claims(google, "client", later)).as_deref(), Some("1"));
        assert_eq!(read(claims("https://idp.example", "client", later)), None);
        assert_eq!(read(claims(google, "another", later)), None);
        assert_eq!(read(claims(google, "client", now / 1000 - 600)), None);
        assert_eq!(read(json!({})), None);
    }
}
