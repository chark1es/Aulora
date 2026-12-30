use super::faults::{Fault, Kind};
use aulora_drive_sync::{Account, CompletedFile, Head, Permission};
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
    /// The same as it was at first: a pin may count as a change (A7).
    pub made: String,
    pub user: Option<String>,
    /// Deleted or auto-purged (facts B and C).
    pub gone: bool,
    /// Listings leave it out until then (fact H).
    pub listed_from: i64,
    /// `keepForever`, and from when on replies show it and downloads honour it.
    pub pinned: bool,
    pub pin_shown_from: i64,
    /// How many more requests by its ID come to a copy that has not heard of it.
    pub unknown_left: u32,
    /// How many more downloads of it come from a copy that serves other bytes.
    pub old_left: u32,
}

impl Rev {
    /// Whether a reply shows it pinned.
    pub fn kept(&self, now: i64) -> bool {
        self.pinned && self.pin_shown_from <= now
    }
}

/// One request of Aulora's to pin a revision.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PinRequest {
    pub file: String,
    pub revision: String,
    pub at: i64,
    /// Whether it was the head at that moment, and whether any head read that
    /// Aulora was answered had shown it as such.
    pub was_head: bool,
    pub shown_as_head: bool,
    /// Whether it was pinned already.
    pub was_pinned: bool,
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
    pub can_share: bool,
    pub google: bool,
    /// Who may see it, inherited or not. The writer of a create is its owner.
    pub permissions: Vec<Permission>,
    /// The file the app made it as, not a person in Drive.
    pub made_by: Option<String>,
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
    /// For a create: the name. The file is there once every byte is.
    pub creates: Option<String>,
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
    /// The send whose bytes came last, by the ledger's newest row when Aulora recorded it.
    pub sent_seq: Option<i64>,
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
    /// The send that made it, by the same row, if it is known which one did.
    pub sent_seq: Option<i64>,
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
    /// Whose it is. Every grant of one person has the same.
    pub account: Account,
}

/// When somebody lost access to an original, and when a reply first showed it.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Ended {
    pub at: i64,
    pub told: Option<i64>,
}

/// Somebody who can see or do more on a copy than on its original.
#[derive(Clone, Debug)]
pub struct Exposure {
    pub copy: String,
    pub who: String,
    pub permission: String,
    /// When Aulora was shown that. `i64::MIN` if they never had it there.
    pub told: Option<i64>,
}

/// A payload that will arrive after its sender gave up.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pending {
    pub at: i64,
    pub uri: String,
    pub offset: u64,
    pub bytes: Vec<u8>,
    pub sent_seq: Option<i64>,
}

/// What becomes of a replaced revision just when Aulora first asks for it by its ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fate {
    /// Somebody deletes it, or Drive purges it, for good.
    Purged,
    /// It is there, but three requests in a row meet a copy that has not heard of it, and
    /// listings leave it out until they show everything.
    Unheard,
    /// Drive refuses to pin it.
    Unpinned,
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
    /// Every request to pin, in order.
    pub pin_requests: Vec<PinRequest>,
    /// Those whose flag was not read since the last request to set it.
    pub unread_pins: BTreeSet<String>,
    /// Whether one worker at a time makes them, so that the order says something.
    pub one_worker: bool,
    /// Revisions some head read delivered to Aulora has named.
    pub shown_heads: BTreeSet<String>,
    /// How long replies and downloads may take to show a pin, for one in two.
    pub pin_lag_ms: i64,
    /// The most requests by ID in a row that do not know a new revision.
    pub unknown_reads: u32,
    /// For the first revision that is asked for and is not the head.
    pub fate: Option<Fate>,
    /// The most downloads in a row of one revision that serve another's bytes.
    pub old_copies: u32,
    /// Whether a download of the head may lag as head reads do.
    pub stale_downloads: bool,
    /// Whether a pin counts as a change of the file, and of the revision (A7).
    pub pins_touch: bool,
    /// With this many unpinned, an upload purges the oldest (fact C).
    pub purge_at: usize,
    /// Drive's limit of pins on a file (fact B).
    pub pin_limit: usize,
    /// What replies got wrong or refused, for whoever judges a gap: `(what,
    /// revision)`.
    pub wrong: BTreeSet<(String, String)>,
    /// What the synthetic cleanup took away.
    pub deleted: Vec<String>,
    /// Which Drive this is, of those that tests have beside each other. Google gives
    /// no file ID twice, so its IDs have to differ from every other's.
    pub drive: u64,
    /// Generated and not used yet, and for which grant.
    pub free_ids: BTreeMap<String, String>,
    /// Addresses that Drive will share nothing with.
    pub unshareable: BTreeSet<String>,
    /// Addresses that Drive will not take a permission from.
    pub kept: BTreeSet<String>,
    /// Who has lost an original, or some of what they could do there, by file and
    /// name. What they still have on its copy is excused until Aulora is shown it.
    pub ended: BTreeMap<String, BTreeMap<String, Ended>>,
    /// Permissions on a copy that somebody in Drive made. Theirs to end.
    pub foreign: BTreeSet<String>,
    /// How long each removal from a copy took after Aulora was shown the change.
    pub removals: Vec<(String, i64)>,
    /// The original of each file the app made.
    pub originals: BTreeMap<String, String>,
    /// Every page of this list names another one.
    #[serde(default)]
    pub endless: Option<Kind>,
}

impl State {
    pub fn was_wrong(&self, what: &str, revision: &str) -> bool {
        self.wrong.contains(&(what.into(), revision.into()))
    }

    pub fn note(&mut self, what: &str, revision: &str) {
        self.wrong.insert((what.into(), revision.into()));
    }

    pub fn pins_of(&self, file: &str) -> usize {
        let revisions = &self.files[file].revisions;
        revisions.iter().filter(|r| r.pinned && !r.gone).count()
    }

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
            pin_requests: Vec::new(),
            unread_pins: BTreeSet::new(),
            one_worker: true,
            shown_heads: BTreeSet::new(),
            pin_lag_ms: 0,
            unknown_reads: 0,
            fate: None,
            old_copies: 0,
            stale_downloads: false,
            pins_touch: false,
            purge_at: 100,
            pin_limit: 200,
            wrong: BTreeSet::new(),
            deleted: Vec::new(),
            drive: 0,
            free_ids: BTreeMap::new(),
            unshareable: BTreeSet::new(),
            kept: BTreeSet::new(),
            ended: BTreeMap::new(),
            foreign: BTreeSet::new(),
            removals: Vec::new(),
            originals: BTreeMap::new(),
            endless: None,
        }
    }
}
