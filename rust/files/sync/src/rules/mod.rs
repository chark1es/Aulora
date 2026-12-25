//! Every decision, as pure functions over recorded evidence. Nothing here
//! reads a clock, a database or Drive. Each names the rule or case of
//! [the gate](../../../../../docs/rust-redesign/drive-sync-gate.md) it is.

pub mod account;
pub mod budget;
pub mod proof;
pub mod pull;
pub mod session;
pub mod watch;

/// The margin on every deadline that another request could still be inside (R7, R8).
pub const MARGIN_MS: i64 = 30_000;
/// Metadata, listing and status requests (R0).
pub const REQUEST_MS: i64 = 30_000;
/// The largest final chunk (R0).
pub const MAX_CHUNK: u64 = 64 * 1024 * 1024;
/// From the final pre-check through step 4.
pub const PUSH_DEADLINE_MS: i64 = 10 * 60_000;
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
/// Watch retirement (R7).
pub const WATCH_MS: i64 = 7 * 24 * 60 * 60_000;

/// A request's deadline: 30 s, plus the chunk's size at 1 MiB/s.
pub fn send_timeout(bytes: u64) -> i64 {
    let at_one_mib_a_second = bytes.min(MAX_CHUNK).saturating_mul(1000).div_ceil(1 << 20);
    REQUEST_MS + i64::try_from(at_one_mib_a_second).unwrap_or(i64::MAX)
}

/// A claim lease outlives the longest request deadline plus the margin (R8).
pub const LEASE_MS: i64 = 30_000 + 64_000 + MARGIN_MS + 6_000;
