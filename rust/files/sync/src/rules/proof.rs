//! R1–R3: whether a reply proves completion, and which revision is U.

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

/// Judge a 2xx reply bound to the push's own session. `sent_seq` is the newest
/// row when the final chunk was last recorded: what had been seen by then was
/// there before that chunk left.
pub fn completion(
    body: Option<&CompletedFile>,
    queued: &Queued<'_>,
    sent_seq: i64,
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
        if seen.seq <= sent_seq {
            return Unidentified("head known before the send");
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
/// no other revision unseen before the final chunk was first recorded has them,
/// in any observation.
pub fn identity(
    head: &str,
    queued: &Queued<'_>,
    first_sent_seq: i64,
    traversals: &[Vec<RevisionMeta>],
    ledger: &[Sighting],
) -> Identity {
    use Identity::Ambiguous;
    let there: BTreeSet<&str> = ledger
        .iter()
        .filter(|s| s.seq <= first_sent_seq)
        .map(|s| s.revision.as_str())
        .collect();
    if ledger
        .iter()
        .any(|s| s.revision != head && !there.contains(s.revision.as_str()) && s.has(queued))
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

#[cfg(test)]
mod tests;
