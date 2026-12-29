//! What is known of each request afterwards: enough for M0f's traces, and nothing
//! that opens or names anything.

use std::time::Duration;

/// One request and what came of it. It has no token, session URI, address, name or
/// content, whatever failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// The API method, such as `revisions.list`.
    pub method: &'static str,
    /// The file it is about. An ID opens nothing without a grant.
    pub file: Option<String>,
    /// The engine's own reference of the grant.
    pub grant: String,
    /// The shared drive the target lives in, and whether `supportsAllDrives=true`
    /// went on the wire. Revision methods have no such parameter (A10).
    pub shared_drive: Option<String>,
    pub all_drives: bool,
    /// The HTTP status, if there was an answer.
    pub status: Option<u16>,
    /// How the engine is told, or `ok`.
    pub outcome: String,
    pub took: Duration,
    /// How long content waited here before the first byte of it left, if any did.
    pub left: Option<Duration>,
}

pub trait Trace: Send + Sync + 'static {
    fn record(&self, event: Event);
}

/// Keeps nothing.
pub struct NoTrace;

impl Trace for NoTrace {
    fn record(&self, _: Event) {}
}
