//! One HTTP request to the server, and what came back.

use std::fmt;

use aulora_api::{Code, Failure};
use serde::{Serialize, de::DeserializeOwned};

use crate::Secret;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// Send it to the server's own origin and follow no redirect. Send no `Origin` header:
/// the server takes a client with one for a browser, and keeps the token to itself.
#[derive(Clone)]
pub struct Request {
    pub method: Method,
    pub path: &'static str,
    /// JSON. It can hold a password.
    pub body: Option<Secret>,
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} {}", self.method, self.path)
    }
}

impl Request {
    pub(crate) fn get(path: &'static str) -> Self {
        Self {
            method: Method::Get,
            path,
            body: None,
        }
    }

    pub(crate) fn post(path: &'static str, body: &impl Serialize) -> Self {
        // The wire types are plain structs of text, which always have a JSON form.
        let body = serde_json::to_string(body).unwrap_or_default();
        Self {
            method: Method::Post,
            path,
            body: Some(Secret::new(body)),
        }
    }
}

/// What the server answered, or `None` in its place when nothing did.
pub struct Reply {
    pub status: u16,
    /// It can hold a token.
    pub body: Secret,
}

fn failed(code: Code, message: &str) -> Failure {
    Failure {
        code,
        message: message.to_owned(),
        retry_after_ms: None,
    }
}

/// The answer, or a failure that is safe to show.
pub(crate) fn read<T: DeserializeOwned>(reply: Option<Reply>) -> Result<T, Failure> {
    let Some(reply) = reply else {
        return Err(failed(
            Code::Unavailable,
            "Can’t reach the server. Check your connection and try again.",
        ));
    };
    let unreadable = || {
        failed(
            Code::Unavailable,
            "The server gave an answer that this app can’t read.",
        )
    };
    if reply.status == 200 {
        return serde_json::from_str(reply.body.expose()).map_err(|_| unreadable());
    }
    // A proxy in front of the server answers with a page of its own.
    Err(serde_json::from_str(reply.body.expose()).unwrap_or_else(|_| unreadable()))
}
