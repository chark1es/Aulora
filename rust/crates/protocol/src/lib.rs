//! One installation, one private Design stream for the synthetic M0b slice.
use serde::{Deserialize, Serialize};

pub const DISCOVERY: &str = "/.well-known/aulora-v2.json";
pub const CONFIG: &str = "/v2/config";
pub const AUTH_REASON: &str = "x-aulora-auth-reason";
pub const SYNC: &str = "/v2/sync";
pub const MAX_FRAME: usize = 2_500_000;
/// Longest message body in characters.
pub const MAX_BODY: usize = 4000;

pub fn discovery() -> serde_json::Value {
    serde_json::json!({"apiVersion":2,"syncPath":SYNC,"configPath":CONFIG})
}

pub fn config() -> serde_json::Value {
    serde_json::json!({"apiVersion":2,"minClientVersion":"2.0.0","capabilities":["design-v1"]})
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Send {
    pub id: String,
    pub body: String,
    pub epoch: i64,
}
impl Send {
    pub fn valid(&self) -> bool {
        (1..=64).contains(&self.id.len())
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !self.body.trim().is_empty()
            && !self.body.contains('\0')
            && self.body.chars().count() <= MAX_BODY
            && self.epoch > 0
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum Command {
    Send(Send),
    Check(Send),
    Subscribe { cursor: Option<i64> },
    Replay { cursor: i64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub seq: i64,
    pub author: String,
    pub id: String,
    pub body: String,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum Reply {
    Welcome { epoch: i64, author: String },
    Ready { cursor: i64 },
    Snapshot { head: i64, rows: Vec<Row> },
    Event(Row),
    Ack { id: String, seq: i64 },
    Conflict { id: String },
    Expired { id: String },
    Absent { id: String },
    Invalid,
    SignInRequired,
    Denied,
}
