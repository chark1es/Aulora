//! Accounts, sign-in, second factors and sessions. See the README beside this
//! file for the rules that hold it together.
mod accounts;
mod deletion;
mod factor;
mod oidc;
mod password;
mod proof;
mod providers;
mod reset;
mod sessions;
mod settings;
mod setup;
mod sign_in;
mod visit;

pub(crate) use accounts::{rename, ways_in};
pub(crate) use oidc::Cache;
pub(crate) use proof::code_counts;
pub(crate) use reset::reset_counts;
pub(crate) use sessions::{confirmed, end_for_bot, start_for_bot};
pub(crate) use settings::{can_be_saved, for_legacy, group_role_map, offered};
pub use {
    factor::recover_factor,
    setup::{issue_setup_token, seed_owner},
};
// Connected accounts go through the browser in the same way.
pub(crate) use visit::{
    Params, cookie_name, derived, parse_challenge, provider_error, redirect, send_back, valid_tx,
    visit_cookie,
};

use crate::{Address, Error, Job, Module, Result, Run, State, administration, limit};
use aulora_api::identity::path;
use aulora_crypto::scope;
use axum::{
    Router,
    extract::FromRequestParts,
    http::{HeaderValue, header, request::Parts},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;

const MINUTE_MS: i64 = 60 * 1000;

/// 256 random bits, for tokens that a client keeps.
pub(crate) fn secret() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

/// Only for random secrets. What someone could guess needs a fingerprint.
pub(crate) fn digest(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A key for a limit on one email address, without storing the address. Nobody
/// can look for an address in it, not even with a copy of the database.
fn email_key(state: &State, action: &str, email: &str) -> Result<String> {
    let data = format!("{action}:{email}");
    let digest = state.keys().fingerprint("address", data.as_bytes());
    Ok(format!("{action}:{}", digest.map_err(anyhow::Error::from)?))
}

/// Counts an attempt on a connection of its own, so that failures count too.
async fn limited(state: &State, key: &str, burst: u32, per_minute: u32) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    limit::take(&mut db, state.now(), key, burst, per_minute).await
}

/// The same for everybody at this address, and in the networks around it.
async fn limited_from(
    state: &State,
    what: &str,
    from: &Address,
    burst: u32,
    per_minute: u32,
) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    limit::take_from(&mut db, state.now(), what, from, burst, per_minute).await
}

/// Who gets a new session: a native client, which keeps the token itself, or a
/// page of ours, which gets a cookie. Browsers send `Origin` with every POST,
/// so a page of another site is refused before anything happens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Client {
    Native,
    Browser,
}

impl FromRequestParts<State> for Client {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &State) -> Result<Self> {
        // Every route that starts or finishes a sign-in passes here.
        let Ok(address) = Address::from_request_parts(parts, state).await;
        let client = match parts.headers.get(header::ORIGIN) {
            None => Self::Native,
            Some(origin) if origin == state.settings().origin.as_str() => Self::Browser,
            Some(_) => return Err(Error::denied()),
        };
        let env = {
            let mut db = state.pool().acquire().await?;
            administration::environment(state, &mut db).await?
        };
        let per_minute = env
            .get("AUTH_RATE_LIMIT_MAX")
            .and_then(|max| max.parse().ok())
            .filter(|max| *max > 0)
            .unwrap_or(120);
        limited_from(state, "auth", &address, per_minute, per_minute).await?;
        Ok(client)
    }
}

/// Keeps answers with secrets in them out of every cache.
pub(crate) struct Private<T>(pub(crate) T);

impl<T: IntoResponse> IntoResponse for Private<T> {
    fn into_response(self) -> Response {
        let mut response = self.0.into_response();
        let headers = response.headers_mut();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
        response
    }
}

#[derive(Serialize, Deserialize)]
struct Prune {}

impl Job for Prune {
    const KIND: &'static str = "identity.prune";
    const EVERY: Option<Duration> = Some(Duration::from_secs(60 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let now = run.state.now();
        for sql in [
            "DELETE FROM factor_challenges WHERE expires_at <= $1",
            "DELETE FROM email_proofs WHERE expires_at <= $1",
            "DELETE FROM password_resets WHERE expires_at <= $1",
            "DELETE FROM provider_visits WHERE expires_at <= $1",
            "DELETE FROM handoffs WHERE expires_at <= $1",
        ] {
            sqlx::query(sql).bind(now).execute(run.state.pool()).await?;
        }
        sessions::end_expired(run).await
    }
}

pub fn module() -> Module {
    let routes = Router::new()
        .route(path::METHODS, get(settings::methods))
        .route(path::REGISTER, post(sign_in::register))
        .route(path::VERIFY, post(proof::verify))
        .route(path::RESEND, post(proof::resend))
        .route(path::VERIFY_OWN, post(proof::verify_own))
        .route(path::SIGN_IN, post(sign_in::password))
        .route(path::FACTOR, post(sign_in::factor))
        .route(path::START, get(visit::start))
        .route(visit::CALLBACK, get(visit::callback).post(visit::posted))
        .route(visit::CALLBACK_OIDC, get(visit::callback_oidc))
        .route(path::EXCHANGE, post(visit::exchange))
        .route(path::CONNECT, post(visit::connect))
        .route(path::RESET, post(reset::forgot))
        .route(path::RESET_FINISH, post(reset::finish))
        .route(path::SIGN_OUT, post(sessions::sign_out))
        .route(path::CONFIRM, post(sessions::confirm))
        .route(path::PASSWORD, post(password::change))
        .route(path::FACTOR_ENROLL, post(factor::enroll))
        .route(path::FACTOR_ENABLE, post(factor::enable))
        .route(path::FACTOR_CODES, post(factor::codes))
        .route(path::FACTOR_REMOVE, post(factor::remove))
        .route(path::SETUP, get(setup::status))
        .route(path::CLAIM, post(setup::claim))
        .route(path::SETTINGS, post(settings::change))
        .route(path::PROBE, post(settings::probe));
    Module::new()
        .migration(
            110,
            "factors",
            include_str!("../../migrations/0110_factors.sql"),
        )
        .migration(
            111,
            "accounts",
            include_str!("../../migrations/0111_accounts.sql"),
        )
        .migration(
            112,
            "one name of the workspace",
            include_str!("../../migrations/0112_workspace_name.sql"),
        )
        .sealed("factors", "totp_secret", "factor.totp", "account")
        .sealed("factors", "backup_codes", "factor.backup", "account")
        .sealed("setting_overrides", "sealed", scope::ENV_OVERRIDE, "key")
        .marked("email_proofs", "code_hash")
        .append_only("factor_removals")
        .append_only("factor_verifications")
        .query::<aulora_api::identity::GetMe>()
        .query::<aulora_api::identity::Sessions>()
        .query::<aulora_api::identity::GetSignInSettings>()
        .command::<aulora_api::identity::RevokeSession>()
        .command::<aulora_api::identity::RevokeOthers>()
        .command::<aulora_api::identity::Unlink>()
        .command::<aulora_api::identity::DeleteAccount>()
        .command::<aulora_api::identity::RecoverFactor>()
        .job::<Prune>()
        .job::<reset::Forgotten>()
        .routes(routes)
}
