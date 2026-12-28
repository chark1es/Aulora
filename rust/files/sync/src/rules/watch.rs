//! R7: matching new revisions against permanent session digests.

use super::WATCH_MS;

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
    /// The upload whose G8 a person has reviewed has shown up. That it might is
    /// what they were asked about, so it is a record too.
    Reviewed,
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

#[cfg(test)]
mod tests;
