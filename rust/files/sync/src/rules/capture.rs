//! What stands between a revision Drive showed and its bytes in the log: the
//! pin's attribution and headroom (D17), and what a failure ends as (G2 to G6).

use super::{LOOK_AGAIN_MS, NEAR_WRITE_MS, PIN_HEADROOM, PIN_LIMIT, PIN_ORDINARY, account::millis};
use crate::drive::{DriveError, RevisionMeta};
use std::collections::BTreeSet;

/// Why a revision's bytes will not be fetched any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loss {
    /// Drive says again and again that it does not have it.
    Gone,
    Pin,
    Download,
    Headroom,
    Bytes,
}

impl Loss {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Gone => "G2",
            Self::Pin => "G3",
            Self::Download => "G4",
            Self::Headroom => "G5",
            Self::Bytes => "G6",
        }
    }
}

/// When to try once more after `tries` failed attempts, or never.
pub fn again_after(tries: i32) -> Option<i64> {
    let nth = usize::try_from(tries - 1).unwrap_or(0);
    LOOK_AGAIN_MS.get(nth).copied()
}

/// Whether Drive has said often enough, and over long enough, that it does not have a revision:
/// at every attempt, `since` the first of them. One such answer may come from a copy that has not
/// heard of the revision yet, whatever the other attempts failed of.
pub fn is_gone(missed: i32, since: Option<i64>, now: i64) -> bool {
    let over: i64 = LOOK_AGAIN_MS.iter().sum();
    let often = usize::try_from(missed).is_ok_and(|n| n > LOOK_AGAIN_MS.len());
    often && since.is_some_and(|since| now - since >= over)
}

/// The pinned revisions known of a file: those of a complete listing, and those
/// Aulora saw pinned that the listing leaves out or does not show as pinned yet.
/// Both may miss some, so this is a lower bound.
pub fn pinned(listing: &[RevisionMeta], known: &[String]) -> usize {
    let listed = listing.iter().filter(|r| r.keep_forever).map(|r| &r.id);
    listed.chain(known).collect::<BTreeSet<_>>().len()
}

/// On the gap of a revision that didn't get one of the last places.
pub const RESERVE: &str = "pin-reserve";

/// Whether one more pin may be asked for. The last places are for those that are `reserved`.
pub fn has_headroom(pinned: usize, reserved: bool) -> bool {
    pinned < if reserved { PIN_HEADROOM } else { PIN_ORDINARY }
}

/// When one of our own writes was on its way.
#[derive(Clone, Copy, Debug)]
pub struct Written {
    pub from: i64,
    /// Nothing if nobody knows when it landed, or whether.
    pub to: Option<i64>,
}

/// Whether a time that Drive gives is near one of our writes. Nobody can rely on such a time, so
/// it only ever speaks for a revision: an unreadable one does too.
pub fn near_a_write(modified: Option<&str>, writes: &[Written]) -> bool {
    let Some(at) = modified.and_then(millis) else {
        return true;
    };
    let near = |own: &Written| {
        let end = own.to.map(|to| to + NEAR_WRITE_MS);
        own.from - NEAR_WRITE_MS <= at && end.is_none_or(|end| at <= end)
    };
    writes.iter().any(near)
}

/// What a refused pin was, by a count made after it.
pub fn refused(pinned: usize) -> (Loss, &'static str) {
    if pinned >= PIN_LIMIT {
        (Loss::Headroom, "pin-limit")
    } else {
        (Loss::Pin, "pin denied or failed")
    }
}

/// What came of a pin request that got no acknowledgement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// It may have been carried out.
    Lost,
    /// Drive answered with an error, which does not say that nothing happened.
    Error,
}

impl Answer {
    pub fn of(error: DriveError) -> Self {
        match error {
            DriveError::Transport | DriveError::Timeout | DriveError::Unreadable => Self::Lost,
            _ => Self::Error,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lost => "lost",
            Self::Error => "error",
        }
    }
}

/// Why a pin that followed an intent is not known to be Aulora's. A worker that
/// died before its answer lost it.
pub fn unattributed(answer: Option<&str>) -> &'static str {
    match answer {
        Some("error") => "error-then-true",
        _ => "lost-ack",
    }
}

/// What a cleanup knows about one pin (D17).
#[derive(Clone, Copy, Debug)]
pub struct Pinned {
    /// Proven to be Aulora's own doing.
    pub owned: bool,
    /// The journal has the intent, the flag before it and its outcome.
    pub journalled: bool,
    /// Its verified bytes are in the log and still kept.
    pub stored: bool,
    /// Its branch was explicitly resolved.
    pub resolved: bool,
    /// It is not the head.
    pub displaced: bool,
    /// The grant may still be used for this file.
    pub authorized: bool,
}

/// Whether a pinned revision could ever be deleted, or the first reason why not.
/// On a live grant the answer is always the first: nothing proves ownership.
pub fn deletable(pin: &Pinned) -> Result<(), &'static str> {
    let conditions = [
        (pin.owned, "ineligible: ownership unprovable"),
        (pin.journalled, "ineligible: no job record proves the pin"),
        (pin.stored, "ineligible: its bytes are not in the log"),
        (pin.resolved, "ineligible: its branch is not resolved"),
        (pin.displaced, "ineligible: it is the head"),
        (pin.authorized, "ineligible: no authority over the file"),
    ];
    let failed = conditions.iter().find(|(holds, _)| !holds);
    failed.map_or(Ok(()), |(_, why)| Err(*why))
}

#[cfg(test)]
mod tests;
