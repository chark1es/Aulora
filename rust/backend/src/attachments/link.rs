//! Addresses that work without a session for a few minutes, so that a picture or a
//! player can load them by itself. A token only says who asked for what. Whether
//! they still may is checked again whenever bytes go out.
use crate::{Caller, Error, Result, State};
use aulora_api::{Code, Id};
use aulora_crypto::Context;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

/// As in 1.x.
pub(crate) const LASTS_MS: i64 = 5 * 60 * 1000;
const SCOPE: &str = "file.link";

/// Sealed, so that an address in a log or a history names nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Ticket {
    /// What it opens, in the feature's own words.
    #[serde(rename = "w")]
    pub what: String,
    #[serde(rename = "u")]
    pub user: Id,
    #[serde(rename = "s")]
    session: Id,
    #[serde(rename = "e")]
    until: i64,
}

pub(crate) fn issue(state: &State, caller: &Caller, what: String, now: i64) -> Result<String> {
    let ticket = Ticket {
        what,
        user: caller.user.clone(),
        session: caller.session.clone(),
        until: now + LASTS_MS,
    };
    let text = serde_json::to_string(&ticket)?;
    let sealed = state.keys().seal_string(&Context::new(SCOPE), &text);
    Ok(URL_SAFE_NO_PAD.encode(sealed.map_err(anyhow::Error::from)?))
}

fn ended() -> Error {
    Error::new(Code::Denied, "That address has ended. Ask for a new one.")
}

/// Reads a token that hasn't ended.
pub(crate) fn redeem(state: &State, token: &str) -> Result<Ticket> {
    let sealed = URL_SAFE_NO_PAD.decode(token).map_err(|_| ended())?;
    let sealed = String::from_utf8(sealed).map_err(|_| ended())?;
    let text = state
        .keys()
        .open_string(&Context::new(SCOPE), &sealed)
        .map_err(|_| ended())?;
    let ticket: Ticket = serde_json::from_str(&text).map_err(|_| ended())?;
    if ticket.until <= state.now() {
        return Err(ended());
    }
    Ok(ticket)
}

impl Ticket {
    pub(crate) fn session(&self) -> &Id {
        &self.session
    }

    /// Whether the session that asked for it still stands. Signing out ends every
    /// address at once.
    pub(crate) async fn stands(&self, db: &mut PgConnection, now: i64) -> Result<()> {
        match stands(db, &self.user, &self.session, now).await? {
            true => Ok(()),
            false => Err(ended()),
        }
    }
}

/// Whether this person is still signed in with this session.
pub(super) async fn stands(
    db: &mut PgConnection,
    user: &Id,
    session: &Id,
    now: i64,
) -> Result<bool> {
    let found = sqlx::query(
        "SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.id = $1
            AND s.user_id = $2 AND s.revoked_at IS NULL AND s.expires_at > $3
            AND u.disabled_at IS NULL",
    )
    .bind(session.as_str())
    .bind(user.as_str())
    .bind(now)
    .fetch_optional(db)
    .await?;
    Ok(found.is_some())
}
