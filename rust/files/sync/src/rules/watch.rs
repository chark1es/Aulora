//! R7: matching new revisions against permanent session digests, and what
//! retirement must still capture.

use super::{WATCH_MS, proof::Bound};

/// A session's digest and how long ago its watch started.
#[derive(Clone, Debug)]
pub struct Watched {
    pub session: String,
    pub operation: String,
    pub md5: String,
    pub size: u64,
    /// Revisions first seen at or before this row predate the session.
    pub floor_seq: i64,
    pub retired: bool,
}

/// A revision as first seen.
#[derive(Clone, Debug)]
pub struct New<'a> {
    pub first_seq: i64,
    pub md5: Option<&'a str>,
    pub size: Option<u64>,
    /// The push R1–R2 attribute it to. That one is never a late completion.
    pub attributed_to: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    /// G8 "suspected late completion" (L1, L3, L4 during the watch).
    Late,
    /// A record only, with no block (L4 after retirement).
    Retired,
}

pub fn matches(new: &New<'_>, watched: &Watched) -> Option<Match> {
    let same = new.md5 == Some(watched.md5.as_str()) && new.size.is_none_or(|s| s == watched.size);
    if !same || new.attributed_to.is_some() || new.first_seq <= watched.floor_seq {
        return None;
    }
    Some(if watched.retired {
        Match::Retired
    } else {
        Match::Late
    })
}

/// Seven days after the later of the last payload request and status query.
pub fn retirement_due(payload_at: Option<i64>, status_at: Option<i64>, created_at: i64) -> i64 {
    payload_at
        .into_iter()
        .chain(status_at)
        .max()
        .unwrap_or(created_at)
        + WATCH_MS
}

/// One revision of a retirement traversal, as the ledger knows it.
#[derive(Clone, Debug)]
pub struct Unresolved {
    pub revision: String,
    pub first_seq: i64,
    /// The highest file version at which it was seen as head.
    pub top_version: Option<i64>,
    pub imported: bool,
    pub attributed: bool,
}

/// What retirement must capture or gap before the watch ends: everything not
/// proven older than the stored boundary and never imported.
pub fn retirement_captures(
    boundary_revision: &str,
    boundary: Bound,
    listed: &[Unresolved],
) -> Vec<String> {
    listed
        .iter()
        .filter(|r| {
            // Seen as head above the boundary's version: newer by E2.
            let after = r.top_version.is_some_and(|v| v > boundary.version);
            r.revision != boundary_revision
                && (r.first_seq > boundary.seq || after)
                && !r.imported
                && !r.attributed
        })
        .map(|r| r.revision.clone())
        .collect()
}

#[cfg(test)]
mod tests;
