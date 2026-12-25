use super::faults::Fault;
use aulora_sync::{CompletedFile, Head};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub fn md5_hex(bytes: &[u8]) -> String {
    Md5::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rev {
    pub id: String,
    pub bytes: Vec<u8>,
    pub modified: String,
    pub user: Option<String>,
    /// Deleted or auto-purged (facts B and C).
    pub gone: bool,
    /// Listings leave it out until then (fact H).
    pub listed_from: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct File {
    pub id: String,
    pub name: String,
    pub drive: Option<String>,
    pub revisions: Vec<Rev>,
    /// Monotonic: it counts every change, content or not (fact K, A13).
    pub version: i64,
    pub trashed: bool,
    pub can_modify: bool,
    pub google: bool,
    /// The head after each change, for replica lag.
    pub past: Vec<(String, i64)>,
    /// How many more head reads a lagging replica answers, and from which of
    /// `past`.
    pub stale_left: u32,
    pub stale_at: usize,
}

impl File {
    pub fn head_rev(&self) -> &Rev {
        self.revisions
            .iter()
            .rev()
            .find(|r| !r.gone)
            .expect("a file keeps its head (fact C)")
    }

    pub fn rev(&self, id: &str) -> &Rev {
        self.revisions
            .iter()
            .find(|r| r.id == id)
            .expect("a known revision")
    }

    pub fn head_as(&self, revision: &str, version: i64) -> Head {
        let rev = self.rev(revision);
        Head {
            id: self.id.clone(),
            revision: rev.id.clone(),
            md5: md5_hex(&rev.bytes),
            size: rev.bytes.len() as u64,
            version,
        }
    }

    /// A write or change that the next `reads` head reads do not show yet.
    pub fn lag(&mut self, reads: u32) {
        if self.stale_left == 0 {
            self.stale_at = self.past.len().saturating_sub(2);
        }
        self.stale_left = self.stale_left.max(reads);
    }

    pub fn head(&self) -> Head {
        self.head_as(&self.head_rev().id, self.version)
    }
}

/// A resumable session, known only to whoever holds its URI (A15).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub uri: String,
    pub file: String,
    pub grant: String,
    pub total: u64,
    pub data: Vec<u8>,
    /// Aulora's own name for it, learnt from the first request. Not Drive's.
    pub tag: Option<String>,
    pub committed: Option<CompletedFile>,
    pub expired: bool,
    pub touched: i64,
    /// Every byte is here and no commit has happened (K14).
    pub held: bool,
    /// A payload reply was lost: sending again without asking first is blind.
    pub unanswered: bool,
    /// The offset the last delivered reply said to continue from.
    pub stated: u64,
    /// When payload last arrived.
    pub payload_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Writer {
    /// Aulora, through this session (by its tag).
    Aulora(String),
    Other(String),
}

/// One content write, as it really happened.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Write {
    pub file: String,
    pub revision: String,
    pub writer: Writer,
    /// The head it displaced.
    pub displaced: Option<String>,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    pub at: i64,
    pub file: String,
    pub removed: bool,
    pub then: Option<Head>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Grant {
    pub files: BTreeSet<String>,
    /// Those it could reach once. Its log shows them as removed, whatever
    /// happens to them since (fact R).
    pub lost: BTreeSet<String>,
    pub revoked: bool,
}

/// A payload that will arrive after its sender gave up.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pending {
    pub at: i64,
    pub uri: String,
    pub offset: u64,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct State {
    pub files: BTreeMap<String, File>,
    pub grants: BTreeMap<String, Grant>,
    pub sessions: BTreeMap<String, Session>,
    pub logs: BTreeMap<String, Vec<Entry>>,
    pub next_seq: u64,
    pub next_id: u64,
    pub pending: Vec<Pending>,
    pub faults: Vec<Fault>,
    pub calls: BTreeMap<String, u32>,
    pub history: Vec<Write>,
    /// Commits by bytes that arrived after their sender gave up, or from a
    /// stale worker: the residuals the gate discloses (A6, L5).
    pub irregular: BTreeSet<String>,
    /// Revisions some reply to Aulora has named.
    pub disclosed: BTreeSet<String>,
    pub violations: Vec<String>,
    /// Revisions that listings leave out (fact H).
    pub hidden: BTreeSet<String>,
    /// 0 oldest first, 1 newest first, 2 shuffled (fact H: no order is stated).
    pub order: u8,
    pub page_size: usize,
    /// A later change entry replaces an earlier one (fact R).
    pub coalesce: bool,
    /// `Change.file` shows the state at the change, not the current one (A9).
    pub changes_show_past: bool,
    /// A completion body names the current head, not the upload's (A4).
    pub body_names_latest: bool,
    pub chunk_multiple: u64,
    /// How long the final chunk takes to arrive.
    pub final_latency_ms: i64,
    /// How long after its commit the reply takes, while others can see it.
    pub reply_latency_ms: i64,
    /// Whether a final chunk is on its way right now.
    pub final_in_flight: bool,
    /// Log tokens issued before this are expired.
    pub oldest_token: u64,
    /// How long the Changes log takes to show an entry. No page and no token
    /// goes past one that it does not show yet.
    pub changes_lag_ms: i64,
    /// The most head reads in a row that miss a write.
    pub stale_reads: u32,
    /// How long listings may leave a new revision out, for one write in three.
    pub listing_lag_ms: i64,
    /// Whether two writes may share a `modifiedTime`.
    pub ties: bool,
}

impl State {
    /// The log as far as Drive shows it, and the token after that.
    pub fn shown(&self, log: &str, now: i64) -> (Vec<&Entry>, u64) {
        let entries = self.logs.get(log).map_or(&[][..], Vec::as_slice);
        let late = |e: &&Entry| e.at + self.changes_lag_ms > now;
        let shown = entries.iter().take_while(|e| !late(e)).collect();
        let next = entries.iter().find(late).map_or(self.next_seq, |e| e.seq);
        (shown, next)
    }

    /// The same for the same write, whatever else happens.
    pub fn chance(&self, of: u64) -> u64 {
        self.next_id
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .rotate_left(17)
            % of
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            files: BTreeMap::new(),
            grants: BTreeMap::new(),
            sessions: BTreeMap::new(),
            logs: BTreeMap::new(),
            next_seq: 1,
            next_id: 1,
            pending: Vec::new(),
            faults: Vec::new(),
            calls: BTreeMap::new(),
            history: Vec::new(),
            irregular: BTreeSet::new(),
            disclosed: BTreeSet::new(),
            violations: Vec::new(),
            hidden: BTreeSet::new(),
            order: 0,
            page_size: 2,
            coalesce: true,
            changes_show_past: false,
            body_names_latest: false,
            chunk_multiple: 16,
            final_latency_ms: 0,
            reply_latency_ms: 0,
            final_in_flight: false,
            oldest_token: 0,
            changes_lag_ms: 0,
            stale_reads: 0,
            listing_lag_ms: 0,
            ties: false,
        }
    }
}
