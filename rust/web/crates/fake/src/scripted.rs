//! Streams, commands and queries of a feature whose rules this server doesn't
//! know. A test says what they contain and answer:
//!
//! - `POST /test/play` with a `stream`, its new `snapshot`, and the `kind` and
//!   `data` of the event that says so. Without a `kind` nobody hears of it, as when
//!   the server was started again with other settings. The first one offers the
//!   feature, by the name before the colon.
//! - `POST /test/answer` with a `name` and an `output` or a `failure`. It holds
//!   until there is another one. `once` puts it before that one.
use aulora_api::{Failure, Server};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

type Answer = Result<Value, Failure>;

#[derive(Default)]
pub struct Script {
    streams: BTreeMap<String, (i64, Value)>,
    answers: BTreeMap<String, (VecDeque<Answer>, Option<Answer>)>,
}

impl Script {
    pub fn capabilities(&self) -> Vec<String> {
        let own = self.streams.keys();
        let own = own.map(|name| name.split(':').next().unwrap_or(name).to_owned());
        ["chat".to_owned()].into_iter().chain(own).collect()
    }

    pub fn has(&self, stream: &str) -> bool {
        self.streams.contains_key(stream)
    }

    /// Like the server: whoever has the last event gets nothing new.
    pub fn open(&self, stream: &str, cursor: Option<i64>) -> Vec<Server> {
        let Some((head, data)) = self.streams.get(stream) else {
            return vec![];
        };
        let snapshot = Server::Snapshot {
            stream: stream.into(),
            head: *head,
            data: data.clone(),
        };
        let ready = Server::Ready {
            stream: stream.into(),
            cursor: *head,
        };
        let news = (cursor != Some(*head)).then_some(snapshot);
        news.into_iter().chain([ready]).collect()
    }

    pub fn play(&mut self, args: &Value) -> Option<Server> {
        let stream = args["stream"].as_str()?;
        let (head, snapshot) = self
            .streams
            .entry(stream.into())
            .or_insert((0, json!(null)));
        snapshot.clone_from(&args["snapshot"]);
        let kind = args["kind"].as_str()?;
        *head += 1;
        Some(Server::Event {
            stream: stream.into(),
            seq: *head,
            kind: kind.into(),
            data: Some(args["data"].clone()),
        })
    }

    pub fn expect(&mut self, args: &Value) -> bool {
        let Some(name) = args["name"].as_str() else {
            return false;
        };
        let answer = match serde_json::from_value::<Failure>(args["failure"].clone()) {
            Ok(failure) => Err(failure),
            Err(_) => Ok(args["output"].clone()),
        };
        let (first, always) = self.answers.entry(name.into()).or_default();
        if args["once"] == json!(true) {
            first.push_back(answer);
        } else {
            *always = Some(answer);
        }
        true
    }

    /// `None` for what no test has said anything about.
    pub fn answer(&mut self, name: &str) -> Option<Answer> {
        let (first, always) = self.answers.get_mut(name)?;
        first.pop_front().or_else(|| always.clone())
    }
}

pub fn stream(frame: &Server) -> Option<&str> {
    match frame {
        Server::Event { stream, .. } => Some(stream),
        _ => None,
    }
}
