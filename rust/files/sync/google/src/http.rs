//! One request: its place in the quota, its token, its deadline and its trace.

use crate::{AccessToken, GoogleDrive, TokenError, error, trace::Event};
use aulora_drive_sync::{Call, DriveError, Reply};
pub(crate) use reqwest::Method;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;

/// The most of an answer that is not a file's content. A full page of revisions is
/// well under this.
const MOST_JSON: usize = 16 * 1024 * 1024;

/// One path segment: an ID that somebody handed over can add no other.
pub(crate) fn segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => out.push(char::from(byte)),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Each has an address of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Service {
    #[default]
    Drive,
    Docs,
    Sheets,
    Slides,
}

/// A request as the API reference names it.
pub(crate) struct Request {
    service: Service,
    /// Must not be sent again by anything, also not on a connection that just ended.
    once: bool,
    pub method: &'static str,
    pub verb: Method,
    pub path: String,
    pub file: Option<String>,
    query: Vec<(&'static str, String)>,
    headers: Vec<(&'static str, String)>,
    body: Option<Value>,
    paged: bool,
}

impl Request {
    pub fn new(method: &'static str, verb: Method, path: impl Into<String>) -> Self {
        Self {
            service: Service::Drive,
            once: false,
            method,
            verb,
            path: path.into(),
            file: None,
            query: Vec::new(),
            headers: Vec::new(),
            body: None,
            paged: false,
        }
    }

    pub fn at(mut self, service: Service) -> Self {
        self.service = service;
        self
    }

    pub fn once(mut self) -> Self {
        self.once = true;
        self
    }

    /// The file it is about, for the trace.
    pub fn of(mut self, file: &str) -> Self {
        self.file = Some(file.to_owned());
        self
    }

    pub fn query(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.query.push((name, value.into()));
        self
    }

    pub fn page(self, token: Option<&str>) -> Self {
        match token {
            None => self,
            Some(token) => Self {
                paged: true,
                ..self.query("pageToken", token)
            },
        }
    }

    pub fn header(mut self, name: &'static str, value: String) -> Self {
        self.headers.push((name, value));
        self
    }

    pub fn body(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }

    fn all_drives(&self) -> bool {
        let name = |(name, _): &(&str, String)| *name == "supportsAllDrives";
        self.query.iter().any(name)
    }
}

/// An answer whose status is in hand, and when it has to be read by.
pub(crate) struct Answer {
    pub response: reqwest::Response,
    pub status: u16,
}

impl GoogleDrive {
    /// Send, and read a JSON answer.
    pub(crate) async fn json<T: DeserializeOwned>(
        &self,
        call: &Call,
        request: Request,
    ) -> Reply<T> {
        let read = |answer: Answer| async {
            let body = read_up_to(answer.response, MOST_JSON).await?;
            serde_json::from_slice(&body).map_err(|_| DriveError::Unreadable)
        };
        self.send(call, request, read).await
    }

    /// Send, and take a success for the answer.
    pub(crate) async fn done(&self, call: &Call, request: Request) -> Reply<()> {
        self.send(call, request, |_| async { Ok(()) }).await
    }

    /// Send, and read content of at most `max` bytes.
    pub(crate) async fn media(&self, call: &Call, request: Request, max: usize) -> Reply<Vec<u8>> {
        let read = |answer: Answer| read_up_to(answer.response, max);
        self.send(call, request, read).await
    }

    /// One request within the call's deadline, its answer included. Whatever is not
    /// a 2xx is an error. When time runs out the connection is closed.
    pub(crate) async fn send<T, F>(
        &self,
        call: &Call,
        request: Request,
        read: impl Fn(Answer) -> F,
    ) -> Reply<T>
    where
        F: Future<Output = Reply<T>>,
    {
        let started = Instant::now();
        let until = started + Duration::from_millis(u64::try_from(call.timeout_ms).unwrap_or(0));
        let mut status = None;
        let reply = tokio::time::timeout_at(until, async {
            let _slot = self
                .quota
                .enter(&call.grant, until)
                .await
                .ok_or(DriveError::RateLimited)?;
            let mut token = self.token(call, None).await?;
            let mut answer = self.once(&request, &token).await?;
            if answer.status == 401 {
                // Expired on the way. Google has done nothing with the request.
                token = self.token(call, Some(&token)).await?;
                answer = self.once(&request, &token).await?;
            }
            status = Some(answer.status);
            if (200..300).contains(&answer.status) {
                self.quota.answered(&call.grant);
                return read(answer).await;
            }
            Err(self.refused(call, answer, request.paged).await)
        })
        .await
        .unwrap_or(Err(DriveError::Timeout));
        self.trace.record(Event {
            method: request.method,
            file: request.file.clone(),
            grant: call.grant.clone(),
            shared_drive: call.shared_drive.clone(),
            all_drives: request.all_drives(),
            status,
            outcome: outcome(&reply),
            took: started.elapsed(),
            left: None,
        });
        reply
    }

    /// Read an error's body for its reason, and remember a limit.
    pub(crate) async fn refused(&self, call: &Call, answer: Answer, paged: bool) -> DriveError {
        let status = answer.status;
        let after = answer.response.headers().get("retry-after");
        let after = after.and_then(|v| v.to_str().ok()?.parse().ok());
        let body = read_up_to(answer.response, 64 * 1024).await;
        let error = error::of(status, &body.unwrap_or_default(), paged);
        if error == DriveError::RateLimited {
            self.quota
                .limited(&call.grant, after.map(Duration::from_secs));
        }
        error
    }

    pub(crate) async fn token(
        &self,
        call: &Call,
        rejected: Option<&AccessToken>,
    ) -> Reply<AccessToken> {
        let token = self.tokens.access(&call.grant, rejected).await;
        token.map_err(|error| match error {
            TokenError::Revoked => DriveError::Denied,
            TokenError::Unavailable => DriveError::Transport,
        })
    }

    async fn once(&self, request: &Request, token: &AccessToken) -> Reply<Answer> {
        let url = format!("{}{}", self.endpoint.of(request.service), request.path);
        // The client for uploads keeps no connection, see there.
        let client = if request.once {
            &self.uploads
        } else {
            &self.client
        };
        let mut sent = client
            .request(request.verb.clone(), url)
            .query(&request.query)
            .bearer_auth(&token.0);
        for (name, value) in &request.headers {
            sent = sent.header(*name, value);
        }
        if let Some(body) = &request.body {
            sent = sent
                .header("content-type", "application/json; charset=UTF-8")
                .body(body.to_string());
        }
        let response = sent.send().await.map_err(|e| error::failed(&e))?;
        Ok(Answer {
            status: response.status().as_u16(),
            response,
        })
    }
}

pub(crate) fn outcome<T>(reply: &Reply<T>) -> String {
    match reply {
        Ok(_) => "ok".into(),
        Err(error) => error.to_string(),
    }
}

/// The body, refusing to hold more than `max` bytes of it.
pub(crate) async fn read_up_to(mut response: reqwest::Response, max: usize) -> Reply<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(part) = response.chunk().await.map_err(|e| error::failed(&e))? {
        if body.len() + part.len() > max {
            return Err(DriveError::Unreadable);
        }
        body.extend_from_slice(&part);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::segment;

    #[test]
    fn an_id_stays_one_segment() {
        assert_eq!(segment("1a_B-9"), "1a_B-9");
        assert_eq!(segment("../x?y=1#z"), "%2E%2E%2Fx%3Fy%3D1%23z");
    }
}
