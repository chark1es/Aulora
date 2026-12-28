use aulora_api::{Code, Failure, SessionOver};
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use std::ops::{Deref, DerefMut};

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What a client is told. If its session is over, it can also have a reason.
#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    failure: Failure,
    over: Option<SessionOver>,
}

impl From<Failure> for Refused {
    fn from(failure: Failure) -> Self {
        Self {
            failure,
            over: None,
        }
    }
}

impl Deref for Refused {
    type Target = Failure;

    fn deref(&self) -> &Failure {
        &self.failure
    }
}

impl DerefMut for Refused {
    fn deref_mut(&mut self) -> &mut Failure {
        &mut self.failure
    }
}

#[derive(Debug)]
pub enum Error {
    /// Shown to the client.
    Failure(Refused),
    Database(sqlx::Error),
    /// Logged on the server. The client learns only that it can try again.
    Internal(anyhow::Error),
}

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        let failure = Failure {
            code,
            message: message.into(),
            retry_after_ms: None,
        };
        Self::Failure(failure.into())
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(Code::Invalid, message)
    }
    pub(crate) fn too_large() -> Self {
        Self::invalid("That's too much for one request.")
    }
    /// For what can't be read. It never quotes what was sent, which can hold a
    /// password or a key.
    pub(crate) fn malformed() -> Self {
        Self::invalid("The request has missing or malformed fields.")
    }
    pub fn denied() -> Self {
        Self::new(Code::Denied, "You don't have permission to do that.")
    }
    pub fn not_found() -> Self {
        Self::new(Code::NotFound, "That doesn't exist, or you can't see it.")
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(Code::Conflict, message)
    }
    /// Nobody is signed in with this, as far as the server knows.
    pub fn sign_in() -> Self {
        Self::signed_out(None)
    }
    /// The session is over. Only for whoever has shown its token.
    pub(crate) fn signed_out(over: Option<SessionOver>) -> Self {
        let failure = Failure {
            code: Code::SignInRequired,
            message: "Sign in again to continue.".into(),
            retry_after_ms: None,
        };
        Self::Failure(Refused { failure, over })
    }
    /// Why the session is over, if it is.
    pub(crate) fn over(&self) -> Option<SessionOver> {
        match self {
            Self::Failure(refused) => refused.over,
            _ => None,
        }
    }
    pub fn confirm() -> Self {
        Self::new(Code::ConfirmRequired, "Confirm that it's you first.")
    }
    pub fn rate_limited(retry_after_ms: u64) -> Self {
        let failure = Failure {
            code: Code::RateLimited,
            message: "You're doing that too often. Wait a moment and try again.".into(),
            retry_after_ms: Some(retry_after_ms),
        };
        Self::Failure(failure.into())
    }

    /// Everything is in use at this moment. Nothing was done, so trying again is safe, and
    /// every client does that by itself.
    pub(crate) fn busy() -> Self {
        let failure = Failure {
            code: Code::Unavailable,
            message: "The server is busy. Try again in a moment.".into(),
            retry_after_ms: Some(2_000),
        };
        Self::Failure(failure.into())
    }

    pub fn code(&self) -> Code {
        match self {
            Self::Failure(failure) => failure.code,
            _ => Code::Unavailable,
        }
    }

    /// The transaction lost to another one. Running it again from the start is safe.
    pub(crate) fn lost_race(&self) -> bool {
        matches!(self, Self::Database(sqlx::Error::Database(e))
            if matches!(e.code().as_deref(), Some("40001" | "40P01")))
    }

    /// What the client may know. Anything internal is logged here, once.
    pub fn into_failure(self) -> Failure {
        match self {
            Self::Failure(refused) => refused.failure,
            Self::Database(sqlx::Error::PoolTimedOut) => {
                eprintln!("busy: no database connection was free in time");
                Self::busy().into_failure()
            }
            internal => {
                eprintln!("internal error: {}", internal.detail());
                Failure {
                    code: Code::Unavailable,
                    message: "The server couldn't finish that. Try again.".into(),
                    retry_after_ms: None,
                }
            }
        }
    }

    /// For a log or the operator at the machine, never for a client.
    pub(crate) fn detail(&self) -> String {
        match self {
            Self::Failure(failure) => failure.message.clone(),
            Self::Database(e) => database_detail(e),
            Self::Internal(e) => format!("{e:#}"),
        }
    }
}

/// Postgres puts row values in `DETAIL`. They could be private, so only the
/// code, the constraint and the primary message are logged.
fn database_detail(e: &sqlx::Error) -> String {
    match e {
        sqlx::Error::Database(e) => format!(
            "database {} {} {}",
            e.code().unwrap_or_default(),
            e.constraint().unwrap_or_default(),
            e.message()
        ),
        other => format!("database {other}"),
    }
}

impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        Self::Database(e)
    }
}
impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        Self::Internal(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Internal(e.into())
    }
}

#[derive(Serialize)]
struct Told {
    #[serde(flatten)]
    failure: Failure,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<SessionOver>,
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let reason = self.over();
        let failure = self.into_failure();
        let status = match failure.code {
            Code::Invalid => StatusCode::BAD_REQUEST,
            Code::SignInRequired => StatusCode::UNAUTHORIZED,
            Code::Denied | Code::ConfirmRequired => StatusCode::FORBIDDEN,
            Code::NotFound => StatusCode::NOT_FOUND,
            Code::Conflict | Code::Expired => StatusCode::CONFLICT,
            Code::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Code::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        };
        (status, Json(Told { failure, reason })).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clients send a command again under the same ID for this code, and ask again for a
    /// query, both after the pause that is named.
    #[test]
    fn without_a_free_connection_everybody_is_told_to_come_back() {
        let failure = Error::from(sqlx::Error::PoolTimedOut).into_failure();
        assert_eq!(failure.code, Code::Unavailable);
        assert_eq!(failure.retry_after_ms, Some(2_000));
        assert!(failure.message.contains("busy"));
        let status = Error::from(sqlx::Error::PoolTimedOut).into_response();
        assert_eq!(status.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}
