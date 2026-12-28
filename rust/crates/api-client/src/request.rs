//! One HTTP request to the server, and how to read what came back.

use std::fmt;

use aulora_api::{Code, Failure};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use zeroize::Zeroize;

use crate::{Reply, Secret};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// Send it to the server's own origin and follow no redirect. A native client sends no
/// `Origin` header: the server takes a client with one for a browser, and keeps the
/// token to itself.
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

    pub fn post(path: &'static str, body: &impl Serialize) -> Self {
        // The wire types are plain structs of text, which always have a JSON form.
        let body = serde_json::to_string(body).unwrap_or_default();
        Self {
            method: Method::Post,
            path,
            body: Some(Secret::new(body)),
        }
    }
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
    // It can hold a token.
    let body = Secret::new(reply.body);
    let unreadable = || {
        failed(
            Code::Unavailable,
            "The server gave an answer that this app can’t read.",
        )
    };
    if reply.status == 200 {
        return opened(&body).ok_or_else(unreadable);
    }
    // A proxy in front of the server answers with a page of its own.
    Err(opened(&body).unwrap_or_else(unreadable))
}

/// Through a [`Value`], as every page reads: a second reader costs the web client room. That
/// has a copy of whatever is secret, so nothing of it stays in memory.
fn opened<T: DeserializeOwned>(body: &Secret) -> Option<T> {
    let mut value: Value = serde_json::from_slice(body.expose().as_bytes()).ok()?;
    let found = aulora_api::read(&value);
    wipe(&mut value);
    found
}

fn wipe(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(all) => all.iter_mut().for_each(wipe),
        Value::Object(all) => all.values_mut().for_each(wipe),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn no_text_of_an_answer_stays() {
        let mut answer = json!({"token": "secret", "more": [{"code": "123"}, 5, null, true]});
        wipe(&mut answer);
        let empty = json!({"token": "", "more": [{"code": ""}, 5, null, true]});
        assert_eq!(answer, empty);
    }

    #[test]
    fn an_answer_is_read_or_said_to_be_unreadable() {
        let reply = |status, body: &str| {
            Some(Reply {
                status,
                body: body.into(),
            })
        };
        assert_eq!(read::<Vec<u8>>(reply(200, "[1, 2]")), Ok(vec![1, 2]));
        let refused = r#"{"code": "denied", "message": "No."}"#;
        let refused = read::<()>(reply(403, refused)).unwrap_err();
        assert_eq!(
            (refused.code, refused.message.as_str()),
            (Code::Denied, "No.")
        );
        for (status, body) in [(200, "<html>"), (502, "<html>"), (200, "{}")] {
            let failure = read::<Vec<u8>>(reply(status, body)).unwrap_err();
            assert_eq!(failure.code, Code::Unavailable);
        }
    }
}
