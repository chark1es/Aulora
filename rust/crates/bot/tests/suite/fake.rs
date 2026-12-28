//! A server with prepared answers, which remembers what it was asked.
use aulora_bot::{
    Bot, Id,
    api::{bots::path, chat::Message},
};
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

/// The server's clock, far away from that of the machine.
pub const NOW: i64 = 1_900_000_000_000;

#[derive(Clone, Debug)]
pub struct Seen {
    pub path: String,
    pub authorization: String,
    pub body: Value,
}

#[derive(Default)]
struct Script {
    seen: Vec<Seen>,
    answers: HashMap<String, VecDeque<(u16, String)>>,
    sessions: u32,
}

#[derive(Clone)]
pub struct Fake {
    pub url: String,
    script: Arc<Mutex<Script>>,
}

/// Prepared answers first. Without one, a token gives another session each time.
async fn answer(
    State(script): State<Arc<Mutex<Script>>>,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    let mut script = script.lock().unwrap();
    let path = uri.path().to_owned();
    let authorization = headers["authorization"].to_str().unwrap().to_owned();
    script.seen.push(Seen {
        path: path.clone(),
        authorization,
        body: serde_json::from_str(&body).unwrap_or(Value::Null),
    });
    if let Some((status, body)) = script.answers.get_mut(&path).and_then(VecDeque::pop_front) {
        return (StatusCode::from_u16(status).unwrap(), body);
    }
    assert_eq!(path, path::TOKEN, "nothing was prepared");
    script.sessions += 1;
    (StatusCode::OK, access(script.sessions).to_string())
}

pub fn access(session: u32) -> Value {
    json!({
        "token": format!("session-{session}"), "expiresAt": NOW + 3_600_000,
        "userId": "bot_b1", "botId": "b1", "name": "Helper",
    })
}

impl Fake {
    pub async fn start() -> Self {
        let script = Arc::new(Mutex::new(Script::default()));
        let router = Router::new().fallback(answer).with_state(script.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self { url, script }
    }

    pub fn bot(&self) -> Bot {
        // With a slash, as people copy addresses.
        Bot::new(&format!("{}/", self.url), "abt_synthetic").unwrap()
    }

    pub fn will(&self, path: &str, status: u16, body: Value) {
        self.will_say(path, status, &body.to_string());
    }
    /// Not JSON, as from a proxy.
    pub fn will_say(&self, path: &str, status: u16, body: &str) {
        let mut script = self.script.lock().unwrap();
        let answers = script.answers.entry(path.into()).or_default();
        answers.push_back((status, body.into()));
    }

    pub fn seen(&self, path: &str) -> Vec<Seen> {
        let script = self.script.lock().unwrap();
        let seen = script.seen.iter().filter(|seen| seen.path == path);
        seen.cloned().collect()
    }
}

pub fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

pub fn failure(code: &str) -> Value {
    json!({"code": code, "message": format!("because of {code}")})
}

/// Written by `mira`, in a thread if there is one.
pub fn message(name: &str, body: &str, thread: Option<&str>) -> Value {
    let message = Message {
        id: id(name),
        channel: id("general"),
        seq: 1,
        author: id("mira"),
        at: NOW,
        body: Some(body.into()),
        thread: thread.map(id),
        reply_to: None,
        attachments: vec![],
        mentions: Default::default(),
        mentions_me: false,
        reactions: vec![],
        replies: None,
        edited_at: None,
        deleted_at: None,
        pinned_at: None,
        system: None,
    };
    serde_json::to_value(message).unwrap()
}
