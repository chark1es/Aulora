//! R1–R3 and R12: whether a reply proves completion, which revision is U, and
//! what remains unexplained between P and U.

use crate::drive::{CompletedFile, RevisionMeta};
use std::collections::BTreeSet;

/// The bytes a push queued.
#[derive(Clone, Copy, Debug)]
pub struct Queued<'a> {
    pub target: &'a str,
    pub md5: &'a str,
    pub size: u64,
}

/// One ledger row, as the rules read it.
#[derive(Clone, Debug)]
pub struct Sighting {
    pub seq: i64,
    pub revision: String,
    pub md5: Option<String>,
    pub size: Option<u64>,
    /// The file version, where this row saw the revision as head.
    pub version: Option<i64>,
}

/// Where "older" ends: what the ledger had committed before the confirming
/// read was asked for, and the version that read gave.
#[derive(Clone, Copy, Debug)]
pub struct Bound {
    pub seq: i64,
    pub version: i64,
}

/// The revisions proven older than a bound: seen at or before it, and never as
/// head at a version above it, which by E2 puts them after it (R12, R14).
fn older(bound: Bound, ledger: &[Sighting]) -> BTreeSet<&str> {
    let after = seen_above(bound.version, ledger);
    ledger
        .iter()
        .filter(|s| s.seq <= bound.seq && !after.contains(s.revision.as_str()))
        .map(|s| s.revision.as_str())
        .collect()
}

fn seen_above(version: i64, ledger: &[Sighting]) -> BTreeSet<&str> {
    ledger
        .iter()
        .filter(|s| s.version.is_some_and(|v| v > version))
        .map(|s| s.revision.as_str())
        .collect()
}

impl Sighting {
    fn has(&self, queued: &Queued<'_>) -> bool {
        self.md5.as_deref() == Some(queued.md5) && self.size.is_none_or(|s| s == queued.size)
    }

    fn differs(&self, queued: &Queued<'_>) -> bool {
        self.md5.as_deref().is_some_and(|m| m != queued.md5)
            || self.size.is_some_and(|s| s != queued.size)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Completion {
    /// Completion is proven, and `head` is the candidate for U (R1).
    Proven { head: String, version: i64 },
    /// Completed, U unidentified (R3, K2, K4). Never picked by content.
    Unidentified(&'static str),
}

/// Judge a 2xx reply bound to the push's own session.
pub fn completion(
    body: Option<&CompletedFile>,
    queued: &Queued<'_>,
    precheck_seq: i64,
    ledger: &[Sighting],
) -> Completion {
    use Completion::Unidentified;
    let Some(body) = body else {
        return Unidentified("no body");
    };
    if body.id != queued.target {
        return Unidentified("another file");
    }
    if body.md5 != queued.md5 || body.size != queued.size {
        return Unidentified("other bytes");
    }
    for seen in ledger.iter().filter(|s| s.revision == body.revision) {
        if seen.seq <= precheck_seq {
            return Unidentified("head known at the pre-check");
        }
        if seen.differs(queued) {
            return Unidentified("head sighted with other bytes");
        }
    }
    Completion::Proven {
        head: body.revision.clone(),
        version: body.version,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Identity {
    Accepted,
    /// K9–K12: G8 "U identity ambiguous".
    Ambiguous(&'static str),
}

/// R2: every complete post-commit traversal lists H with the queued bytes, and
/// no other revision unseen before the pre-check has them, in any observation.
pub fn identity(
    head: &str,
    queued: &Queued<'_>,
    precheck: Bound,
    traversals: &[Vec<RevisionMeta>],
    ledger: &[Sighting],
) -> Identity {
    use Identity::Ambiguous;
    let old = older(precheck, ledger);
    if ledger
        .iter()
        .any(|s| s.revision != head && !old.contains(s.revision.as_str()) && s.has(queued))
    {
        return Ambiguous("another unseen revision has the same bytes");
    }
    if traversals.is_empty() {
        return Ambiguous("no traversal completed");
    }
    let listed = |t: &Vec<RevisionMeta>| {
        t.iter()
            .any(|r| r.id == head && r.md5 == queued.md5 && r.size == queued.size)
    };
    match traversals.iter().filter(|t| listed(t)).count() {
        0 => Ambiguous("the named head is in no traversal"),
        n if n < traversals.len() => Ambiguous("the named head is missing from a traversal"),
        _ => Identity::Accepted,
    }
}

/// R12 and R14: revisions seen that are neither P nor U, that are not proven
/// older than the pre-check, and that E2 does not place after U. Step 4 must
/// capture each; none is excluded for being missing from a listing or for its
/// time.
pub fn candidates(
    base: &str,
    head: &str,
    completed_version: i64,
    precheck: Bound,
    ledger: &[Sighting],
) -> Vec<String> {
    let old = older(precheck, ledger);
    let later = seen_above(completed_version, ledger);
    let found: BTreeSet<&str> = ledger
        .iter()
        .map(|s| s.revision.as_str())
        .filter(|id| *id != base && *id != head && !old.contains(id) && !later.contains(id))
        .collect();
    found.into_iter().map(str::to_owned).collect()
}

#[cfg(test)]
mod tests;
