//! Every decision, as pure functions over recorded evidence. Nothing here
//! reads a clock, a database or Drive. Each names the rule or case of
//! [the gate](../../../../../docs/rust-redesign/drive-sync-gate.md) it is.

pub mod account;
pub mod budget;
pub mod capture;
pub mod place;
pub mod proof;
pub mod pull;
pub mod session;
pub mod sharing;
pub mod watch;

/// The margin on every deadline that another request could still be inside (R7, R8).
pub const MARGIN_MS: i64 = 30_000;
/// Metadata, listing and status requests (R0).
pub const REQUEST_MS: i64 = 30_000;
/// The largest final chunk (R0).
pub const MAX_CHUNK: u64 = 64 * 1024 * 1024;
/// From the final pre-check through step 4. A job has as long once a worker has it.
pub const PUSH_DEADLINE_MS: i64 = 10 * 60_000;
/// A job that was due for so long with no worker to take it doesn't lose that time. Shorter waits
/// count, as between a push and the pull that it asked for: so a file that never holds still ends
/// its push as before.
pub const WAITED_MS: i64 = 60_000;
/// From pre-check response to final-chunk send (R24).
pub const WINDOW_MS: i64 = 2_000;
/// Resumes after 308 for one session (R5).
pub const RESUMES: i32 = 2;
/// Traversals to find a stable one (R9–R11).
pub const SNAPSHOT_ATTEMPTS: i32 = 5;
/// Pre-check freshness rereads (R23).
pub const REREADS_MS: [i64; 3] = [250, 500, 1000];
/// The full-bytes reconciliation (K14).
pub const FULL_BYTES_MS: i64 = 15 * 60_000;
pub const FULL_BYTES_PROBE_MS: i64 = 60_000;
/// New pins are asked for only below this many (D17 rule 5).
pub const PIN_HEADROOM: usize = 180;
/// From this many on, only for a revision that a write of Aulora's may have displaced, or that
/// holds up pushes. Whatever a save in Drive displaced is in Drive's history as without Aulora.
pub const PIN_ORDINARY: usize = 120;
/// How far from one of our writes a revision's time may lie, since each side has its own clock.
pub const NEAR_WRITE_MS: i64 = 2 * 60_000;
/// Drive's own limit on pinned revisions of a file (fact B).
pub const PIN_LIMIT: usize = 200;
/// With this many unpinned, the next upload may purge old ones early (fact C).
pub const EARLY_PURGE: usize = 100;
/// How long a revision that was only listed waits before a pin is spent on it:
/// Drive may only be slow to show it as head.
pub const GRACE_MS: i64 = 60_000;
/// Before the second and the third attempt at a capture.
pub const LOOK_AGAIN_MS: [i64; 2] = [60_000, 10 * 60_000];
/// Before looking again at what cannot be captured for now.
pub const NOT_NOW_MS: i64 = 60 * 60_000;
/// The same while the link may not be worked on at all.
pub const BARRED_MS: i64 = 24 * 60 * 60_000;
/// Watch retirement (R7).
pub const WATCH_MS: i64 = 7 * 24 * 60 * 60_000;

/// A request's deadline: 30 s, plus the chunk's size at 1 MiB/s.
pub fn send_timeout(bytes: u64) -> i64 {
    let at_one_mib_a_second = bytes.min(MAX_CHUNK).saturating_mul(1000).div_ceil(1 << 20);
    REQUEST_MS + i64::try_from(at_one_mib_a_second).unwrap_or(i64::MAX)
}

/// A claim lease outlives the longest request deadline plus the margin (R8).
pub const LEASE_MS: i64 = 30_000 + 64_000 + MARGIN_MS + 6_000;
