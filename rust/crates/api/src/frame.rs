use crate::{Call, Failure, Id};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    SignInRequired,
}
