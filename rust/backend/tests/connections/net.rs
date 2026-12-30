//! The network between the server and the services, with the faults that a
//! network has. The services are in [`octo`](super::octo) and
//! [`google`](super::google), written from their public documentation.
#![allow(dead_code)]
use super::{bucket::Bucket, google::Google, octo::Octo};
use aulora_backend::{Exchanging, HttpClient, Reply, Request, Sending, Unreachable};
use axum::http::HeaderMap;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};
use tokio::sync::Notify;

/// One answer of a service.
#[derive(Clone, Debug)]
pub struct Answer {
    pub status: u16,
    pub body: Value,
    pub headers: Vec<(&'static str, String)>,
}

impl Answer {
    pub fn new(status: u16, body: Value) -> Self {
        Self {
            status,
            body,
            headers: vec![],
        }
    }
    pub fn ok(body: Value) -> Self {
        Self::new(200, body)
    }
    pub fn with(mut self, name: &'static str, value: impl ToString) -> Self {
        self.headers.push((name, value.to_string()));
        self
    }
}

/// What goes wrong with a request, once.
pub enum Fault {
    /// The request never arrives.
    Lost,
    /// The service does it, and its answer never arrives.
    AnswerLost,
    /// Something else answers.
    Instead(Answer),
}

/// What somebody does in Google Calendar.
pub type Change = Box<dyn FnOnce(&mut Google) + Send>;

/// A request as a service sees it.
pub struct Call {
    pub method: String,
    /// Without the query.
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl Call {
    fn new(request: &Request) -> (String, Self) {
        let url = url::Url::parse(&request.url).unwrap();
        let headers = request.headers.iter();
        let call = Self {
            method: request.method.to_string(),
            path: url.path().to_owned(),
            query: url.query_pairs().into_owned().collect(),
            headers: headers
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect(),
            body: request.body.clone(),
        };
        (url.host_str().unwrap().to_owned(), call)
    }
    pub fn form(&self) -> HashMap<String, String> {
        assert_eq!(
            self.headers["content-type"],
            "application/x-www-form-urlencoded"
        );
        url::form_urlencoded::parse(&self.body)
            .into_owned()
            .collect()
    }
    pub fn json(&self) -> Value {
        assert_eq!(self.headers["content-type"], "application/json");
        serde_json::from_slice(&self.body).unwrap()
    }
    pub fn bearer(&self) -> Option<&str> {
        self.headers.get("authorization")?.strip_prefix("Bearer ")
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

pub fn pkce(verifier: &str) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[derive(Default)]
pub struct Net {
    now: AtomicI64,
    pub octo: Mutex<Octo>,
    pub google: Mutex<Google>,
    /// The file storage of [`held`](super::held).
    pub bucket: Bucket,
    /// Applied to the first request whose `METHOD path` contains the text.
    faults: Mutex<Vec<(String, Fault)>>,
    /// Somebody else does this right before Google gets one of the next requests about events.
    meanwhile: Mutex<Option<(usize, Change)>>,
    /// The request right before which that was.
    broke_in: Mutex<Option<String>>,
    log: Mutex<Vec<String>>,
    /// Makes every token request slow, so that others arrive meanwhile.
    pub slow_tokens: Mutex<Option<Duration>>,
    held: Mutex<Option<Held>>,
}

/// A request that is on its way until the test lets it arrive.
#[derive(Clone)]
pub struct Held {
    place: String,
    /// How many of the same go through before it.
    before: usize,
    /// The service has it already, and only its answer is held.
    is_done: bool,
    left: Arc<Notify>,
    goes: Arc<Notify>,
}

impl Held {
    /// Until it has left.
    pub async fn has_left(&self) {
        self.left.notified().await;
    }
    async fn waits(&self) {
        self.left.notify_one();
        self.goes.notified().await;
    }
    pub fn arrives(&self) {
        self.goes.notify_one();
    }
}

impl Net {
    pub fn set_now(&self, now: i64) {
        self.now.store(now, Ordering::SeqCst);
    }
    pub fn now(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }
    pub fn fail(&self, place: &str, fault: Fault) {
        self.faults.lock().unwrap().push((place.into(), fault));
    }
    /// Holds one request whose address contains the text, after so many others of them.
    pub fn hold(&self, place: &str, before: usize) -> Held {
        self.holding(place, before, false)
    }
    /// Lets one request arrive whose address contains the text, and holds its answer.
    pub fn hold_answer(&self, place: &str) -> Held {
        self.holding(place, 0, true)
    }
    fn holding(&self, place: &str, before: usize, is_done: bool) -> Held {
        let held = Held {
            place: place.into(),
            before,
            is_done,
            left: Arc::default(),
            goes: Arc::default(),
        };
        *self.held.lock().unwrap() = Some(held.clone());
        held
    }
    fn holds(&self, url: &str) -> Option<Held> {
        let mut held = self.held.lock().unwrap();
        let one = held.as_mut().filter(|one| url.contains(&one.place))?;
        if one.before > 0 {
            one.before -= 1;
            return None;
        }
        held.take()
    }
    /// Somebody else changes something before the next request, or after as many as this.
    pub fn meanwhile(&self, after: usize, change: Change) {
        *self.meanwhile.lock().unwrap() = Some((after, change));
        *self.broke_in.lock().unwrap() = None;
    }
    /// The request before which that happened. If there was none, it never happens.
    pub fn broke_in(&self) -> Option<String> {
        *self.meanwhile.lock().unwrap() = None;
        self.broke_in.lock().unwrap().take()
    }
    /// Nothing goes wrong any more.
    pub fn calm(&self) {
        self.faults.lock().unwrap().clear();
    }
    fn others(&self, line: &str) {
        // What only reads what is new is no step of a change.
        let reads = ["syncToken=", "timeMin=", "/watch"];
        let is_step = line.contains("www.googleapis.com/calendar/v3/calendars/");
        if !is_step || reads.iter().any(|part| line.contains(part)) {
            return;
        }
        let mut meanwhile = self.meanwhile.lock().unwrap();
        let Some((after, _)) = meanwhile.as_mut() else {
            return;
        };
        if *after > 0 {
            *after -= 1;
        } else if let Some((_, change)) = meanwhile.take() {
            change(&mut self.google.lock().unwrap());
            *self.broke_in.lock().unwrap() = Some(line.to_owned());
        }
    }
    /// How many requests so far had this in their `METHOD path?query`.
    pub fn count(&self, place: &str) -> usize {
        let log = self.log.lock().unwrap();
        log.iter().filter(|line| line.contains(place)).count()
    }
    /// The requests with this in their line, oldest first.
    pub fn lines(&self, place: &str) -> Vec<String> {
        let log = self.log.lock().unwrap();
        let lines = log.iter().filter(|line| line.contains(place));
        lines.cloned().collect()
    }

    fn answer(&self, request: &Request) -> Result<Answer, Unreachable> {
        let (host, call) = Call::new(request);
        let query = request.url.split_once('?').map_or("", |(_, query)| query);
        let line = format!("{} {host}{}?{query}", call.method, call.path);
        self.log.lock().unwrap().push(line.clone());
        self.others(&line);
        let fault = {
            let mut faults = self.faults.lock().unwrap();
            let at = faults.iter().position(|(place, _)| line.contains(place));
            at.map(|at| faults.remove(at).1)
        };
        if let Some(Fault::Lost) = fault {
            return Err(Unreachable);
        }
        if let Some(Fault::Instead(answer)) = fault {
            return Ok(answer);
        }
        let now = self.now();
        let answer = match host.as_str() {
            "github.com" | "api.github.com" => self.octo.lock().unwrap().answer(&host, &call, now),
            "oauth2.googleapis.com" | "www.googleapis.com" => {
                self.google.lock().unwrap().answer(&call, now)
            }
            // LiveKit, the push relay and the licensing server of `held`.
            "127.0.0.1" => Answer::ok(serde_json::json!({"rooms": []})),
            _ => panic!("a request to {host}"),
        };
        match fault {
            Some(_) => Err(Unreachable),
            None => Ok(answer),
        }
    }
}

/// Where the bucket is on the machine of `held`.
const FILES: &str = "/aulora/";

impl Net {
    /// The storage answers with bytes, and everyone else with JSON.
    fn stored(&self, request: &Request) -> Option<Request> {
        let url = url::Url::parse(&request.url).unwrap();
        let listing = url.path().trim_end_matches('/') == FILES.trim_end_matches('/');
        if url.host_str() != Some("127.0.0.1") || !(listing || url.path().starts_with(FILES)) {
            return None;
        }
        let place = &url[url::Position::BeforePath..];
        let line = format!("{} 127.0.0.1{place}", request.method);
        self.log.lock().unwrap().push(line);
        let mut inside = Request::new(request.method.clone(), format!("http://bucket.test{place}"));
        inside.headers = request.headers.clone();
        inside.body = request.body.clone();
        Some(inside)
    }
}

impl HttpClient for Net {
    fn send(&self, request: Request) -> Sending<'_> {
        Box::pin(async move { Ok(self.exchange(request).await?.0) })
    }

    fn exchange(&self, request: Request) -> Exchanging<'_> {
        Box::pin(async move {
            let slow = *self.slow_tokens.lock().unwrap();
            if let Some(time) = slow
                && (request.url.ends_with("/token") || request.url.ends_with("/access_token"))
            {
                tokio::time::sleep(time).await;
            }
            let held = self.holds(&request.url);
            if let Some(held) = held.as_ref().filter(|held| !held.is_done) {
                held.waits().await;
            }
            if let Some(inside) = self.stored(&request) {
                return Ok((self.bucket.answer(inside)?, HeaderMap::new()));
            }
            let answer = self.answer(&request)?;
            if let Some(held) = held.filter(|held| held.is_done) {
                held.waits().await;
            }
            let mut headers = HeaderMap::new();
            for (name, value) in &answer.headers {
                headers.insert(*name, value.parse().unwrap());
            }
            let location = answer
                .headers
                .iter()
                .find(|(name, _)| *name == "location")
                .map(|(_, value)| value.clone());
            let body = match answer.body {
                Value::Null => vec![],
                body => body.to_string().into_bytes(),
            };
            let reply = Reply {
                status: answer.status,
                location,
                body,
            };
            Ok((reply, headers))
        })
    }
}
