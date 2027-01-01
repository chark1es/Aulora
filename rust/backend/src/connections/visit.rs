//! The way through the browser to a grant.
//!
//! 1. `start` belongs to a signed-in client. It returns an address that works
//!    once.
//! 2. `go` opens in the system browser, gives it a cookie and sends it on.
//! 3. The service sends the browser back. State and cookie must belong
//!    together, and both work once. The server trades the code.
//! 4. The browser hands the client a code of ours. `collect` takes it only
//!    from the same session and with the verifier, so nobody can make someone
//!    else's browser connect an account to theirs.
//!
//! Nothing is connected before the client then activates it.
use super::{
    ACCOUNT, GIFT, MINUTE_MS, Trouble, addon, open,
    provider::{self, Failed, Gift},
    revoke, seal, service_name,
};
use crate::{
    Address, Caller, Ctx, Error, Result, State, access,
    http::{Body, cookie},
    identity::{
        Params, Private, cookie_name, derived, digest, parse_challenge, provider_error, redirect,
        secret, send_back, valid_tx, visit_cookie,
    },
    limit, new_id, stored_id,
};
use aulora_api::{
    connections::{Access, Account, Collect, Pending, Service, Start, Started, path},
    identity::Return,
};
use axum::{
    Json,
    extract::{Query, State as Shared},
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::json;

const VISIT_MS: i64 = 10 * MINUTE_MS;
/// More would be a mistake or an attack, and Google's address has to fit it.
const MAX_PICKED: usize = 500;

/// One way to a service and back.
pub(super) struct Trip<'a> {
    pub service: Service,
    pub redirect: &'a str,
    pub state: &'a str,
    /// The PKCE verifier. Only its digest leaves with the browser.
    pub verifier: &'a str,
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

fn access_name(access: Access) -> &'static str {
    match access {
        Access::Read => "read",
        Access::Write => "write",
    }
}

pub(super) async fn start(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<Start>,
) -> Result<Json<Started>> {
    if provider::configured(&state, wire.service).await?.is_none() {
        return Err(Trouble::NotConfigured.into());
    }
    let challenge = parse_challenge(&wire.challenge)
        .filter(|_| valid_tx(&wire.tx))
        .ok_or_else(|| Error::invalid("The verifier's digest or the transaction is malformed."))?;
    let user = caller.user.clone();
    {
        let mut db = state.pool().acquire().await?;
        let key = format!("connect:{user}");
        limit::take(&mut db, state.now(), &key, 20, 20).await?;
    }
    let ticket = secret();
    let session = caller.session.clone();
    let mut ctx = Ctx::begin(&state, Some(caller)).await?;
    let now = ctx.now;
    let member = access::participant(ctx.db(), &user, now).await?;
    if member.is_bot() {
        return Err(Error::denied());
    }
    access::require_addon(ctx.db(), addon(wire.service)).await?;
    sqlx::query(
        "INSERT INTO connection_visits (id, user_id, session_id, service, access, return_to, tx,
            challenge, ticket_hash, expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(new_id(now).as_str())
    .bind(user.as_str())
    .bind(session.as_str())
    .bind(service_name(wire.service))
    .bind(access_name(wire.access))
    .bind(return_name(wire.return_to))
    .bind(&wire.tx)
    .bind(challenge)
    .bind(digest(&ticket))
    .bind(now + VISIT_MS)
    .execute(ctx.db())
    .await?;
    ctx.commit().await?;
    let origin = &state.settings().origin;
    let url = format!("{origin}{}?ticket={ticket}", path::GO);
    Ok(Json(Started { url }))
}

async fn limited(state: &State, action: &str, address: &Address) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    limit::take_from(&mut db, state.now(), action, address, 60, 60).await
}

type Known = (Option<String>, Option<String>, Option<String>, Vec<String>);

/// The account that was connected before, and what it allowed.
async fn known(
    state: &State,
    user: &str,
    service: Service,
) -> Result<(Option<Account>, Option<Access>)> {
    let row = sqlx::query_as::<_, Known>(
        "SELECT id, account_id, account_name, scopes FROM connections
         WHERE user_id = $1 AND service = $2",
    )
    .bind(user)
    .bind(service_name(service))
    .fetch_optional(state.pool())
    .await?;
    let Some((Some(id), Some(account), Some(name), scopes)) = row else {
        return Ok((None, None));
    };
    let name = open(state, ACCOUNT, &id, &name)?;
    let access = provider::access(service, &scopes);
    Ok((Some(Account { id: account, name }), Some(access)))
}

pub(super) async fn go(
    address: Address,
    Shared(state): Shared<State>,
    Query(params): Query<Params>,
) -> Result<Response> {
    let lost = |error| Ok(send_back(&state, Return::Web, None, ("error", error)));
    if limited(&state, "connect-go", &address).await.is_err() {
        return lost("rate_limited");
    }
    let ticket = params.get("ticket").map(String::as_str).unwrap_or_default();
    let (visit, browser) = (secret(), secret());
    let row = sqlx::query_as::<_, (String, String, String, String, String)>(
        "UPDATE connection_visits SET ticket_hash = NULL, state_hash = $2, cookie_hash = $3
         WHERE ticket_hash = $1 AND expires_at > $4
         RETURNING user_id, service, access, return_to, tx",
    )
    .bind(digest(ticket))
    .bind(digest(&visit))
    .bind(digest(&browser))
    .bind(state.now())
    .fetch_optional(state.pool())
    .await?;
    let Some((user, service, access, back, tx)) = row else {
        return lost("auth_expired");
    };
    let service = provider::service(&service)?;
    let Some(config) = provider::configured(&state, service).await? else {
        let error = ("error", "invalid_provider");
        return Ok(send_back(&state, return_named(&back), Some(&tx), error));
    };
    let (account, before) = known(&state, &user, service).await?;
    let asked = match access.as_str() {
        "read" => Access::Read,
        _ => Access::Write,
    };
    let verifier = derived("connect", &browser, &visit);
    let trip = Trip {
        service,
        redirect: &provider::callback_url(&state, service),
        state: &visit,
        verifier: &verifier,
    };
    // Connecting again never takes away what was allowed before.
    let access = before.map_or(asked, |before| before.max(asked));
    let challenge = URL_SAFE_NO_PAD.encode(digest(&verifier));
    let page = provider::authorize(&config, &trip, access, account.as_ref(), &challenge)?;
    let cookie = visit_cookie(&visit, &browser, VISIT_MS / 1000 + 30);
    Ok(redirect(page.as_str(), Some(cookie)))
}

pub(super) async fn github(
    address: Address,
    shared: Shared<State>,
    headers: HeaderMap,
    Query(params): Query<Params>,
) -> Result<Response> {
    come_back(&address, &shared.0, Service::Github, &headers, &params).await
}
pub(super) async fn calendar(
    address: Address,
    shared: Shared<State>,
    headers: HeaderMap,
    Query(params): Query<Params>,
) -> Result<Response> {
    let service = Service::GoogleCalendar;
    come_back(&address, &shared.0, service, &headers, &params).await
}
pub(super) async fn drive(
    address: Address,
    shared: Shared<State>,
    headers: HeaderMap,
    Query(params): Query<Params>,
) -> Result<Response> {
    let service = Service::GoogleDrive;
    come_back(&address, &shared.0, service, &headers, &params).await
}

/// A visit whose browser has come back.
struct Visit {
    id: String,
    user: String,
    service: String,
    expires_at: i64,
}

async fn come_back(
    address: &Address,
    state: &State,
    service: Service,
    headers: &HeaderMap,
    params: &Params,
) -> Result<Response> {
    let get = |name: &str| params.get(name).map(String::as_str);
    let lost = |error| Ok(send_back(state, Return::Web, None, ("error", error)));
    if limited(state, "connect-back", address).await.is_err() {
        return lost("rate_limited");
    }
    let Some(secret_state) = get("state") else {
        return lost("invalid_request");
    };
    let Some(browser) = cookie(headers, &cookie_name(secret_state)) else {
        return lost("state_mismatch");
    };
    // Used up now, so a copy of the address does nothing. Without the right
    // cookie it stays, so that a stranger can't spoil someone's visit.
    let row = sqlx::query_as::<_, (String, String, String, String, String, i64)>(
        "UPDATE connection_visits SET state_hash = NULL, cookie_hash = NULL
         WHERE state_hash = $1 AND cookie_hash = $2
         RETURNING id, user_id, service, return_to, tx, expires_at",
    )
    .bind(digest(secret_state))
    .bind(digest(browser))
    .fetch_optional(state.pool())
    .await?;
    let Some((id, user, started, back, tx, expires_at)) = row else {
        return lost("state_mismatch");
    };
    let visit = Visit {
        id,
        user,
        service: started,
        expires_at,
    };
    let result = if expires_at <= state.now() {
        Err("auth_expired")
    } else if visit.service != service_name(service) {
        Err("invalid_provider")
    } else if let Some(error) = get("error") {
        Err(provider_error(error))
    } else {
        let verifier = derived("connect", browser, secret_state);
        let trip = Trip {
            service,
            redirect: &provider::callback_url(state, service),
            state: secret_state,
            verifier: &verifier,
        };
        receive(state, &visit, &trip, params).await?
    };
    if result.is_err() {
        sqlx::query("DELETE FROM connection_visits WHERE id = $1")
            .bind(&visit.id)
            .execute(state.pool())
            .await?;
    }
    let result = match &result {
        Ok(code) => ("code", code.as_str()),
        Err(error) => ("error", *error),
    };
    let mut response = send_back(state, return_named(&back), Some(&tx), result);
    let cleared = visit_cookie(secret_state, "", 0);
    response.headers_mut().insert(header::SET_COOKIE, cleared);
    Ok(response)
}

/// Drive's file IDs. Anything else in the list is dropped.
fn picked(service: Service, params: &Params) -> Vec<String> {
    let list = params
        .get("picked_file_ids")
        .filter(|_| service == Service::GoogleDrive);
    let valid = |id: &&str| {
        (1..=256).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    let mut ids: Vec<String> = list
        .into_iter()
        .flat_map(|list| list.split(','))
        .map(str::trim)
        .filter(valid)
        .take(MAX_PICKED)
        .map(str::to_owned)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Trades the service's code and keeps the grant for the client.
async fn receive(
    state: &State,
    visit: &Visit,
    trip: &Trip<'_>,
    params: &Params,
) -> Result<std::result::Result<String, &'static str>> {
    let Some(code) = params.get("code") else {
        return Ok(Err("invalid_request"));
    };
    let Some(config) = provider::configured(state, trip.service).await? else {
        return Ok(Err("invalid_provider"));
    };
    let picked = picked(trip.service, params);
    let gift = match provider::redeem(state, &config, trip, code, picked).await {
        Ok(gift) => gift,
        Err(Failed::Error(error)) => return Ok(Err(error)),
        Err(Failed::Unwanted(error, gift)) => {
            give_back(state, trip.service, &gift).await?;
            return Ok(Err(error));
        }
    };
    let (account, _) = known(state, &visit.user, trip.service).await?;
    if account.is_some_and(|account| account.id != gift.account.id) {
        give_back(state, trip.service, &gift).await?;
        return Ok(Err("wrong_account"));
    }
    let handoff = secret();
    // The session may have ended meanwhile, or everything that this account had ever granted: until
    // now the visit has the accounts of which `revoke` says that, one on each line.
    let kept = sqlx::query(
        "UPDATE connection_visits v SET code_hash = $2, gift = $3, account_id = $4
         WHERE v.id = $1
            AND (v.account_id IS NULL OR $4 <> ALL (string_to_array(v.account_id, chr(10))))
            AND EXISTS (SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id
            WHERE s.id = v.session_id AND s.revoked_at IS NULL AND s.expires_at > $5
                AND u.disabled_at IS NULL)",
    )
    .bind(&visit.id)
    .bind(digest(&handoff))
    .bind(seal(state, GIFT, &visit.id, &gift)?)
    .bind(&gift.account.id)
    .bind(state.now())
    .execute(state.pool())
    .await?;
    if kept.rows_affected() == 0 || visit.expires_at <= state.now() {
        give_back(state, trip.service, &gift).await?;
        return Ok(Err("auth_expired"));
    }
    Ok(Ok(handoff))
}

async fn give_back(state: &State, service: Service, gift: &Gift) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    revoke::retire(&mut ctx, &gift.spent(service), false, json!([])).await?;
    ctx.commit().await
}

/// Gives the client what the browser brought. Asking again gives the same
/// answer, so that a lost reply costs nothing. It ends with the activation.
pub(super) async fn collect(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<Collect>,
) -> Result<Response> {
    let row = sqlx::query_as::<_, (String, String, String, i64)>(
        "UPDATE connection_visits SET collected = true WHERE code_hash = $1 AND challenge = $2
            AND user_id = $3 AND session_id = $4 AND expires_at > $5
         RETURNING id, service, gift, expires_at",
    )
    .bind(digest(&wire.code))
    .bind(digest(&wire.verifier))
    .bind(caller.user.as_str())
    .bind(caller.session.as_str())
    .bind(state.now())
    .fetch_optional(state.pool())
    .await?;
    let (id, service, gift, expires_at) =
        row.ok_or_else(|| Error::invalid("This connection has ended. Start again."))?;
    let gift: Gift = open(&state, GIFT, &id, &gift)?;
    let service = provider::service(&service)?;
    let pending = Pending {
        id: stored_id(id)?,
        service,
        access: provider::access(service, &gift.scopes),
        account: gift.account,
        picked: gift.picked.len(),
        expires_at,
    };
    Ok(Private(Json(pending)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_drive_brings_files_and_only_real_ids_count() {
        let long = "x".repeat(300);
        let list = format!("a1_-B,,../x,{long}, c2 ,a1_-B");
        let params = Params::from([("picked_file_ids".to_owned(), list)]);
        assert_eq!(picked(Service::GoogleDrive, &params), ["a1_-B", "c2"]);
        assert!(picked(Service::GoogleCalendar, &params).is_empty());
        assert!(picked(Service::GoogleDrive, &Params::new()).is_empty());
    }
}
