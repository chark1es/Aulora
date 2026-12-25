//! R0: the states of an upload session, the fence before every request on one,
//! and what a 308 or a 404 proves (R5–R7).

use super::MARGIN_MS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Owned by the current push job.
    Active,
    /// Abandoned, unconfirmed or held by a G8, still being reconciled.
    Outstanding,
    /// A 308 lacking bytes, once no request can be in flight.
    Inert,
    Reconciled,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Outstanding => "outstanding",
            Self::Inert => "inert",
            Self::Reconciled => "reconciled",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Active,
            Self::Outstanding,
            Self::Inert,
            Self::Reconciled,
        ]
        .into_iter()
        .find(|s| s.as_str() == text)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Payload,
    Status,
}

/// The requests R0's table allows. A completion already known gets no more
/// status queries.
pub fn allows(state: State, completion_known: bool, request: Request) -> bool {
    match (state, request) {
        (State::Active, _) => true,
        (State::Outstanding, Request::Status) => !completion_known,
        _ => false,
    }
}

/// What moves a session, as R0 lists the transitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// R1–R2 prove U from the final-chunk reply (K1).
    ProvenByFinalReply,
    /// A lost or failed final-chunk reply (K0).
    ReplyLost,
    /// A 308 whose fresh check fails (K6).
    FreshCheckFailed,
    /// A 308 covering every byte (K14).
    FullBytes,
    /// The push deadline passed after the final chunk.
    DeadlinePassed,
    /// Another worker took the link over (R8).
    Takeover,
    /// The push was dropped before the final chunk.
    Abandoned,
    /// A 2xx that R2 or R3 cannot attribute.
    Unattributed,
    /// An R5 resume.
    Resume,
    /// R1–R2 prove U from a status reply (K3).
    ProvenByStatus,
    /// A qualifying 404 (R6).
    Gone,
    /// Review of its G8.
    Reviewed,
    /// R7 found it lacking bytes with nothing in flight.
    FoundInert,
}

/// The state after `event`, or nothing if R0 has no such transition.
pub fn next(state: State, event: Event) -> Option<State> {
    use Event as E;
    use State::{Active, Inert, Outstanding, Reconciled};
    match (state, event) {
        (Active, E::ProvenByFinalReply) => Some(Reconciled),
        (
            Active,
            E::ReplyLost
            | E::FreshCheckFailed
            | E::FullBytes
            | E::DeadlinePassed
            | E::Takeover
            | E::Abandoned,
        ) => Some(Outstanding),
        (Active | Outstanding, E::Unattributed) => Some(Outstanding),
        (Outstanding, E::Resume) => Some(Active),
        (Outstanding, E::ProvenByStatus | E::Gone | E::Reviewed) => Some(Reconciled),
        (Outstanding, E::FoundInert) => Some(Inert),
        // Already abandoned: a second reason changes nothing.
        (
            Outstanding,
            E::ReplyLost
            | E::FreshCheckFailed
            | E::FullBytes
            | E::DeadlinePassed
            | E::Takeover
            | E::Abandoned,
        ) => Some(Outstanding),
        _ => None,
    }
}

/// What the fence rereads before a request (R0).
#[derive(Clone, Copy, Debug)]
pub struct Fence {
    pub my_generation: i64,
    pub current_generation: i64,
    pub lease_until: i64,
    pub now: i64,
    pub timeout_ms: i64,
    pub state: State,
    pub completion_known: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Send,
    /// The lease does not cover the request: renew, then look again.
    Renew,
    Stale,
    Forbidden,
}

pub fn fence(fence: &Fence, request: Request) -> Verdict {
    if fence.my_generation != fence.current_generation {
        Verdict::Stale
    } else if !allows(fence.state, fence.completion_known, request) {
        Verdict::Forbidden
    } else if fence.lease_until < fence.now + fence.timeout_ms + MARGIN_MS {
        Verdict::Renew
    } else {
        Verdict::Send
    }
}

/// When requests were last made on a session, and what came of them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sends {
    /// The deadline of the last payload-bearing request.
    pub payload_until: Option<i64>,
    /// The lease of a previous worker that sent payload.
    pub prior_lease_until: i64,
    /// The last durable 308: bytes held, and when it was obtained.
    pub range: Option<(u64, i64)>,
    /// A payload request recorded after that 308.
    pub sent_since_range: bool,
}

/// Whether a payload request could still be in flight. Status queries never
/// extend this (R7).
pub fn in_flight(sends: &Sends, now: i64) -> bool {
    sends
        .payload_until
        .is_some_and(|until| now < until + MARGIN_MS)
        || now < sends.prior_lease_until
}

/// A 404 reconciles with no gap only after a 308 that showed bytes missing,
/// obtained when nothing could be in flight, with no payload sent since (R6, K7).
pub fn gone_without_commit(sends: &Sends, size: u64) -> bool {
    sends.range.is_some_and(|(received, at)| {
        received < size && !in_flight(sends, at) && !sends.sent_since_range
    })
}

/// What a status query's 308 means before another push (R7, L2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    /// The server holds every byte and may still commit (K14).
    FullBytes,
    /// Bytes are missing, but a request may still be on its way.
    Wait,
    Inert,
}

pub fn probe(sends: &Sends, received: u64, size: u64, now: i64) -> Probe {
    if received >= size {
        Probe::FullBytes
    } else if in_flight(sends, now) {
        Probe::Wait
    } else {
        Probe::Inert
    }
}

#[cfg(test)]
mod tests;
