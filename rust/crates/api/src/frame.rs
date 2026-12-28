use crate::{Call, Failure, Id, SessionOver, read};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What a client sends over the socket. The server handles these in order. The
/// answers can come in another one, because a command that takes access away is
/// answered some seconds after it is done. Match them by `op`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Client {
    Command(Call),
    /// Asks what became of an operation that never got its answer. `Absent`
    /// is final for every older epoch: a late copy can't commit after it.
    Check(Call),
    Subscribe {
        stream: String,
        /// The last event applied, or nothing for a fresh snapshot.
        cursor: Option<i64>,
    },
    Unsubscribe {
        stream: String,
    },
    /// Presence, typing and the like. Never stored, never acknowledged.
    Signal {
        stream: String,
        kind: String,
        data: Value,
    },
    /// Whether someone is at this device. A new connection counts as active, so
    /// send it only when it changes: nobody touched the device for five minutes
    /// or its window is hidden, and then again when they are back.
    Activity {
        active: bool,
    },
    /// Asks for a `Pong`. A page can't see the pings that its browser answers,
    /// so this is how it learns that a quiet connection still works. Any frame
    /// from the server proves the same, so send it only after a silence.
    Ping,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Server {
    Welcome {
        epoch: i64,
        user: Id,
        session: Id,
    },
    Done {
        op: Id,
        output: Value,
    },
    Failed {
        op: Id,
        error: Failure,
    },
    /// The answer to `Check` when nothing was committed.
    Absent {
        op: Id,
    },
    /// Replaces everything held for the stream.
    Snapshot {
        stream: String,
        head: i64,
        data: Value,
    },
    /// `data` is missing when this account may not see the event. The cursor
    /// still moves past it.
    Event {
        stream: String,
        seq: i64,
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
    },
    /// Caught up to `cursor`.
    Ready {
        stream: String,
        cursor: i64,
    },
    Signal {
        stream: String,
        kind: String,
        data: Value,
    },
    /// The subscription is over. On `Denied` or `NotFound`, purge what was cached.
    Closed {
        stream: String,
        error: Failure,
    },
    Pong,
    /// The frame couldn't be read.
    Invalid,
    /// The session is over. The server closes the socket after this.
    SignInRequired {
        /// Why, if the server knows.
        #[serde(
            default,
            deserialize_with = "crate::reason",
            skip_serializing_if = "Option::is_none"
        )]
        reason: Option<SessionOver>,
    },
}

/// Takes a text out of a frame.
fn text(frame: &mut Map<String, Value>, name: &str) -> Option<String> {
    match frame.remove(name)? {
        Value::String(text) => Some(text),
        _ => None,
    }
}

impl Server {
    /// Reads one as its `Deserialize` does, in less code, and without a copy of its `data`,
    /// which can have some megabytes. `None` for one of a newer server, too.
    pub fn parse(frame: &[u8]) -> Option<Self> {
        let Value::Object(mut frame) = serde_json::from_slice(frame).ok()? else {
            return None;
        };
        let kind = text(&mut frame, "type")?;
        let id = |frame: &mut Map<String, Value>, name: &str| Id::new(text(frame, name)?);
        let number = |frame: &Map<String, Value>, name: &str| frame.get(name)?.as_i64();
        let error = |frame: &Map<String, Value>| read::<Failure>(frame.get("error")?);
        let frame = &mut frame;
        Some(match kind.as_str() {
            "welcome" => Self::Welcome {
                epoch: number(frame, "epoch")?,
                user: id(frame, "user")?,
                session: id(frame, "session")?,
            },
            "done" => Self::Done {
                op: id(frame, "op")?,
                output: frame.remove("output")?,
            },
            "failed" => Self::Failed {
                op: id(frame, "op")?,
                error: error(frame)?,
            },
            "absent" => Self::Absent {
                op: id(frame, "op")?,
            },
            "snapshot" => Self::Snapshot {
                stream: text(frame, "stream")?,
                head: number(frame, "head")?,
                data: frame.remove("data")?,
            },
            "event" => Self::Event {
                stream: text(frame, "stream")?,
                seq: number(frame, "seq")?,
                kind: text(frame, "kind")?,
                data: frame.remove("data").filter(|data| !data.is_null()),
            },
            "ready" => Self::Ready {
                stream: text(frame, "stream")?,
                cursor: number(frame, "cursor")?,
            },
            "signal" => Self::Signal {
                stream: text(frame, "stream")?,
                kind: text(frame, "kind")?,
                data: frame.remove("data")?,
            },
            "closed" => Self::Closed {
                stream: text(frame, "stream")?,
                error: error(frame)?,
            },
            "pong" => Self::Pong,
            "invalid" => Self::Invalid,
            "signInRequired" => Self::SignInRequired {
                reason: text(frame, "reason").and_then(|name| SessionOver::named(&name)),
            },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Code;
    use serde_json::json;

    #[test]
    fn a_frame_is_read_as_its_derived_reader_does() {
        let (id, stream) = (|| Id::new("a1").unwrap(), || "chat:c".to_owned());
        let error = || Failure {
            code: Code::Denied,
            message: "No.".into(),
            retry_after_ms: Some(5),
        };
        let event = |data| Server::Event {
            stream: stream(),
            seq: 3,
            kind: "message".into(),
            data,
        };
        let data = json!({"a": [1, null, {"type": "b"}]});
        let all = [
            Server::Welcome {
                epoch: 1,
                user: id(),
                session: id(),
            },
            Server::Done {
                op: id(),
                output: Value::Null,
            },
            Server::Failed {
                op: id(),
                error: error(),
            },
            Server::Absent { op: id() },
            Server::Snapshot {
                stream: stream(),
                head: 2,
                data: data.clone(),
            },
            event(Some(data.clone())),
            event(None),
            Server::Ready {
                stream: stream(),
                cursor: -1,
            },
            Server::Signal {
                stream: stream(),
                kind: "typing".into(),
                data,
            },
            Server::Closed {
                stream: stream(),
                error: error(),
            },
            Server::Pong,
            Server::Invalid,
            Server::SignInRequired { reason: None },
            Server::SignInRequired {
                reason: Some(SessionOver::Ended),
            },
            Server::SignInRequired {
                reason: Some(SessionOver::PasswordChanged),
            },
            Server::SignInRequired {
                reason: Some(SessionOver::RanOut),
            },
        ];
        let agrees = |frame: &Value| {
            let frame = serde_json::to_vec(frame).unwrap();
            let own = Server::parse(&frame);
            assert_eq!(own, serde_json::from_slice(&frame).ok(), "{frame:?}");
            own
        };
        for one in all {
            let frame = serde_json::to_value(&one).unwrap();
            assert_eq!(agrees(&frame), Some(one));
            let fields = frame.as_object().unwrap();
            for name in fields.keys() {
                let mut less = fields.clone();
                less.remove(name);
                agrees(&less.into());
                for other in [Value::Null, json!(1), json!(1.5), json!("b c"), json!({})] {
                    let mut fields = fields.clone();
                    fields.insert(name.clone(), other);
                    agrees(&fields.into());
                }
            }
            let mut more = fields.clone();
            more.insert("newer".into(), json!(true));
            agrees(&more.into());
        }
        // An older app hears of the end also if it doesn't know why, and so does this one.
        let newer = json!({"type": "signInRequired", "reason": "moved_to_the_moon"});
        let over = Server::SignInRequired { reason: None };
        assert_eq!(agrees(&newer), Some(over));
        assert_eq!(SessionOver::of(&newer), None);
        let body = json!({"code": "sign_in_required", "message": "No.", "reason": "ran_out"});
        assert_eq!(SessionOver::of(&body), Some(SessionOver::RanOut));
        assert_eq!(
            serde_json::to_value(SessionOver::RanOut).unwrap(),
            "ran_out"
        );
        for bad in [&b"[]"[..], b"{", b"\"pong\"", b"{\"type\":\"pong\"} x"] {
            assert_eq!(Server::parse(bad), None);
        }
    }
}
