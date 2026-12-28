//! Google's Drive API v3 over HTTP, as its documentation describes it and no
//! kinder: a parameter it does not list, a shared-drive item asked for without
//! `supportsAllDrives`, a chunk of the wrong size or a field nobody asked for gets
//! what Google would give. What it was sent is kept for the tests to look at.
#![allow(dead_code)]

pub mod docs;
mod fields;
mod routes;
pub mod sheets;
pub mod slides;
mod uploads;

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State as Shared},
    http::{HeaderMap, Method, StatusCode},
    response::Response,
};
use md5::{Digest, Md5};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll},
};

pub fn md5_hex(bytes: &[u8]) -> String {
    Md5::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Clone, Debug)]
pub struct Rev {
    pub id: String,
    pub bytes: Vec<u8>,
    pub modified: String,
    pub pinned: bool,
    pub user: Option<String>,
}

#[derive(Clone, Debug)]
pub struct File {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub drive: Option<String>,
    pub trashed: bool,
    pub revisions: Vec<Rev>,
    pub version: i64,
    pub permissions: Vec<Value>,
}

/// What only a Google Docs, Sheets or Slides file has.
#[derive(Clone, Debug)]
pub struct Native {
    pub modified: String,
    pub locked: bool,
    /// What an export into each type gives.
    pub exports: BTreeMap<String, Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub file: String,
    pub creates: Option<Value>,
    pub total: u64,
    pub data: Vec<u8>,
    pub fields: String,
    pub done: Option<Value>,
    pub expired: bool,
}

/// One request as it came.
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// An answer given in the place of the real one, to the next request whose method
/// and path hold these.
#[derive(Clone, Debug)]
pub struct Fault {
    pub method: &'static str,
    pub path: &'static str,
    pub does: Does,
}

#[derive(Clone, Debug)]
pub enum Does {
    /// An error in Google's shape, before anything happens.
    Fail(u16, &'static str),
    /// The same with a `Retry-After`.
    Limit(u16, &'static str, u32),
    /// It is carried out, and the connection ends without an answer.
    Lose,
    /// It is carried out, and the answer breaks off after its first byte.
    Break,
    /// No answer ever.
    Hang,
    /// Only this many bytes of a chunk arrive.
    Take(usize),
    /// A raw answer: status, header, body.
    Raw(u16, Option<(&'static str, &'static str)>, &'static str),
}

#[derive(Default)]
pub struct State {
    pub files: BTreeMap<String, File>,
    pub sessions: BTreeMap<String, Session>,
    /// `(log, file, removed)`, in order. A token is a place in it.
    pub changes: Vec<(String, String, bool)>,
    pub seen: Vec<Seen>,
    pub faults: VecDeque<Fault>,
    /// Requests that no part of the documentation allows.
    pub violations: Vec<String>,
    pub next: u64,
    pub page: usize,
    pub tokens: Vec<String>,
    /// Requests that were cut off before they were answered.
    pub cut: u64,
    /// Google Docs, Sheets and Slides by ID. Each is among `files` too.
    pub natives: BTreeMap<String, Native>,
    /// What the Docs among them hold.
    pub docs: BTreeMap<String, docs::Document>,
    /// What the Sheets among them hold.
    pub books: BTreeMap<String, sheets::Book>,
    /// What the Slides among them hold.
    pub decks: BTreeMap<String, slides::Presentation>,
    /// Why requests to change one were refused.
    pub refusals: Vec<String>,
    /// Another user's write, made just before the final chunk is taken.
    pub before_final: VecDeque<(String, Vec<u8>)>,
}

#[derive(Clone)]
pub struct Google {
    pub origin: String,
    state: Arc<Mutex<State>>,
}

/// Counts a handler that is dropped with its connection.
struct Cut(Arc<Mutex<State>>, bool);

impl Drop for Cut {
    fn drop(&mut self) {
        if self.1 {
            self.0.lock().unwrap().cut += 1;
        }
    }
}

impl Google {
    pub async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let google = Self {
            origin: format!("http://{}", listener.local_addr().unwrap()),
            state: Arc::new(Mutex::new(State {
                next: 1,
                page: 2,
                tokens: vec!["token-1".into()],
                ..State::default()
            })),
        };
        let router = Router::new().fallback(handle).with_state(google.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        google
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn fault(&self, method: &'static str, path: &'static str, does: Does) {
        self.state().faults.push_back(Fault { method, path, does });
    }

    /// A file in My Drive or on a shared drive, with one revision.
    pub fn create(&self, id: &str, drive: Option<&str>, bytes: &[u8]) {
        let owner = json!({ "id": "p-mira", "type": "user", "role": "owner",
            "emailAddress": "mira@example.test", "allowFileDiscovery": false });
        let file = File {
            id: id.into(),
            name: format!("{id}.pdf"),
            mime: "application/pdf".into(),
            drive: drive.map(str::to_owned),
            trashed: false,
            revisions: Vec::new(),
            version: 10,
            permissions: vec![owner],
        };
        self.state().files.insert(id.into(), file);
        self.write(id, bytes, "account-mira");
    }

    /// A Google Docs, Sheets or Slides file, which has no revisions with bytes.
    pub fn create_native(&self, id: &str, drive: Option<&str>, kind: &str, name: &str) {
        self.create(id, drive, b"");
        let mut state = self.state();
        let file = state.files.get_mut(id).unwrap();
        file.name = name.into();
        file.mime = format!("application/vnd.google-apps.{kind}");
        file.revisions.clear();
        let native = Native {
            modified: "2027-01-01T00:00:00.000Z".into(),
            locked: false,
            exports: BTreeMap::new(),
        };
        state.natives.insert(id.into(), native);
    }

    /// A Google Doc with these tabs, each a title and its paragraphs.
    pub fn create_doc(&self, id: &str, name: &str, tabs: &[(&str, &[&str])]) {
        self.create_native(id, None, "document", name);
        let doc = docs::Document::new(tabs);
        self.state().docs.insert(id.into(), doc);
    }

    /// A Google Sheet with these sheets.
    pub fn create_book(&self, id: &str, name: &str, sheets: Vec<sheets::Sheet>) {
        self.create_native(id, None, "spreadsheet", name);
        let book = sheets::Book {
            sheets,
            ..sheets::Book::default()
        };
        self.state().books.insert(id.into(), book);
    }

    /// A Google Slides presentation.
    pub fn create_deck(&self, id: &str, name: &str, deck: slides::Presentation) {
        self.create_native(id, None, "presentation", name);
        self.state().decks.insert(id.into(), deck);
    }

    /// Something that happens to a presentation in Google.
    pub fn in_deck<T>(&self, id: &str, what: impl FnOnce(&mut slides::Presentation) -> T) -> T {
        what(self.state().decks.get_mut(id).unwrap())
    }

    /// Something that happens to a Sheet in Google.
    pub fn in_book<T>(&self, id: &str, what: impl FnOnce(&mut sheets::Book) -> T) -> T {
        let mut state = self.state();
        state.touch(id);
        what(state.books.get_mut(id).unwrap())
    }

    /// Something that happens to a Doc in Google.
    pub fn in_doc<T>(&self, id: &str, what: impl FnOnce(&mut docs::Document) -> T) -> T {
        what(self.state().docs.get_mut(id).unwrap())
    }

    /// Somebody writes in it. From then on an export into `mime` gives these bytes.
    pub fn write_native(&self, id: &str, second: u32, mime: &str, bytes: &[u8]) {
        let mut state = self.state();
        let native = state.natives.get_mut(id).unwrap();
        native.modified = format!("2027-01-01T00:00:{second:02}.000Z");
        native.exports.insert(mime.into(), bytes.to_vec());
    }

    /// A content write. Gives the new revision's ID.
    pub fn write(&self, file: &str, bytes: &[u8], user: &str) -> String {
        self.state().write(file, bytes, user)
    }

    pub fn head(&self, file: &str) -> Vec<u8> {
        self.state().files[file]
            .revisions
            .last()
            .unwrap()
            .bytes
            .clone()
    }

    /// The requests whose path holds this.
    pub fn seen(&self, path: &str) -> Vec<Seen> {
        let state = self.state();
        let of = state.seen.iter().filter(|s| s.path.contains(path));
        of.cloned().collect()
    }
}

impl State {
    /// Its content changed just now.
    pub fn touch(&mut self, id: &str) {
        self.next += 1;
        let second = self.next;
        if let Some(native) = self.natives.get_mut(id) {
            native.modified = format!(
                "2027-01-02T{:02}:{:02}:{:02}.000Z",
                second / 3600 % 24,
                second / 60 % 60,
                second % 60
            );
        }
    }

    pub fn id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{:05}", self.next)
    }

    pub fn write(&mut self, file: &str, bytes: &[u8], user: &str) -> String {
        let id = self.id("r");
        let second = self.next;
        let entry = self.files.get_mut(file).unwrap();
        entry.revisions.push(Rev {
            id: id.clone(),
            bytes: bytes.to_vec(),
            modified: format!(
                "2027-01-01T{:02}:{:02}:{:02}.000Z",
                second / 3600 % 24,
                second / 60 % 60,
                second % 60
            ),
            pinned: false,
            user: Some(user.into()),
        });
        entry.version += 2;
        let log = entry.drive.clone().unwrap_or_else(|| "user".into());
        self.changes.push((log, file.into(), false));
        id
    }

    fn fault(&mut self, method: &Method, path: &str) -> Option<Does> {
        let due = |f: &Fault| f.method == method.as_str() && path.contains(f.path);
        let at = self.faults.iter().position(due)?;
        self.faults.remove(at).map(|f| f.does)
    }
}

/// Boxed, since a response is large for an error.
pub type Refusal = Box<Response>;
pub type Answer = Result<Response, Refusal>;

pub fn answer(status: u16, body: Option<Value>) -> Response {
    let builder = Response::builder().status(StatusCode::from_u16(status).unwrap());
    match body {
        None => builder.body(Body::empty()).unwrap(),
        Some(body) => builder
            .header("content-type", "application/json; charset=UTF-8")
            .body(Body::from(body.to_string()))
            .unwrap(),
    }
}

/// Google's error shape.
pub fn error(status: u16, reason: &str) -> Response {
    let location = if reason == "invalidPageToken" {
        "pageToken"
    } else {
        ""
    };
    let reason = if location.is_empty() {
        reason
    } else {
        "invalid"
    };
    let item = json!({ "domain": "global", "reason": reason, "message": "synthetic",
        "locationType": "parameter", "location": location });
    let body = json!({ "error": { "code": status, "message": "synthetic", "errors": [item] } });
    answer(status, Some(body))
}

pub fn refuse(status: u16, reason: &str) -> Refusal {
    Box::new(error(status, reason))
}

/// A parsed request, on its way to a route.
pub struct Asked {
    pub method: Method,
    pub path: String,
    pub query: BTreeMap<String, String>,
    /// With names that come more than once.
    pub pairs: Vec<(String, String)>,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Asked {
    pub fn all(&self, name: &str) -> Vec<String> {
        let found = self.pairs.iter().filter(|(known, _)| known == name);
        found.map(|(_, value)| value.clone()).collect()
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.query.get(name).map(String::as_str)
    }

    pub fn is(&self, name: &str) -> bool {
        self.get(name) == Some("true")
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

fn decoded(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let hex = |b: &[u8]| u8::from_str_radix(std::str::from_utf8(b).ok()?, 16).ok();
        match first {
            b'%' if after.len() >= 2 => {
                bytes.push(hex(&after[..2]).unwrap());
                rest = &after[2..];
            }
            b'+' => {
                bytes.push(b' ');
                rest = after;
            }
            other => {
                bytes.push(other);
                rest = after;
            }
        }
    }
    String::from_utf8(bytes).unwrap()
}

async fn asked(request: Request) -> Asked {
    let (parts, body) = request.into_parts();
    let query = parts.uri.query().unwrap_or_default();
    let pairs = query.split('&').filter_map(|pair| pair.split_once('='));
    let pairs: Vec<_> = pairs.map(|(k, v)| (decoded(k), decoded(v))).collect();
    Asked {
        method: parts.method,
        path: parts.uri.path().to_owned(),
        query: pairs.iter().cloned().collect(),
        pairs,
        headers: parts.headers,
        body: to_bytes(body, usize::MAX)
            .await
            .unwrap_or_default()
            .to_vec(),
    }
}

async fn handle(Shared(google): Shared<Google>, request: Request) -> Response {
    let mut cut = Cut(google.state.clone(), true);
    let asked = asked(request).await;
    let does = {
        let mut state = google.state();
        let text = |v: &axum::http::HeaderValue| v.to_str().unwrap_or_default().to_owned();
        let headers = asked.headers.iter().map(|(k, v)| (k.to_string(), text(v)));
        let seen = Seen {
            method: asked.method.to_string(),
            path: asked.path.clone(),
            query: asked.query.clone(),
            headers: headers.collect(),
            body: asked.body.clone(),
        };
        state.seen.push(seen);
        state.fault(&asked.method, &asked.path)
    };
    let response = match &does {
        Some(Does::Fail(status, reason)) => error(*status, reason),
        Some(Does::Limit(status, reason, after)) => {
            let mut limited = error(*status, reason);
            let value = after.to_string().parse().unwrap();
            limited.headers_mut().insert("retry-after", value);
            limited
        }
        Some(Does::Hang) => std::future::pending().await,
        Some(Does::Raw(status, header, body)) => {
            let mut raw = Response::builder().status(*status);
            if let Some((name, value)) = header {
                raw = raw.header(*name, *value);
            }
            raw.body(Body::from(*body)).unwrap()
        }
        does => {
            let take = match does {
                Some(Does::Take(n)) => Some(*n),
                _ => None,
            };
            let mut state = google.state();
            let given = routes::route(&google.origin, &mut state, &asked, take);
            given.unwrap_or_else(|refused| *refused)
        }
    };
    cut.1 = false;
    let broken = match does {
        Some(Does::Lose) => Broken::Unsent,
        Some(Does::Break) => Broken::Started,
        _ => return response,
    };
    Response::builder()
        .status(200)
        .header("content-length", "10")
        .body(Body::new(broken))
        .unwrap()
}

/// A body that fails, so that the connection is torn down: before anything of the
/// answer has left, or once its status and first byte have.
enum Broken {
    Started,
    /// Pending once, which is when the server flushes what it has.
    Sent,
    Unsent,
}

impl axum::body::HttpBody for Broken {
    type Data = axum::body::Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        match *self {
            Self::Started => {
                *self = Self::Sent;
                let first = axum::body::Bytes::from_static(b"{");
                Poll::Ready(Some(Ok(http_body::Frame::data(first))))
            }
            Self::Sent => {
                *self = Self::Unsent;
                context.waker().wake_by_ref();
                Poll::Pending
            }
            Self::Unsent => Poll::Ready(Some(Err(std::io::Error::other("lost")))),
        }
    }
}
