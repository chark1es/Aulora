//! Classification of a stable Drive head against the common pair, and the
//! order of head observations (R21, R23, C1–C5).

/// Content, by both digests: Drive states MD5, the log SHA-256. Equality needs
/// both, since MD5 alone can be forged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    pub sha: Vec<u8>,
    pub md5: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct Pair {
    pub revision: i64,
    pub drive_revision: String,
    pub content: Content,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// The pair still names the head. Our own push comes back this way.
    Unchanged,
    /// A new Drive revision with the pair's bytes: only the Drive side moves.
    SameAsPair,
    /// Both sides reached the same bytes: the pair moves, nothing is imported.
    Converged,
    /// Only Drive changed: import off the common base.
    Import,
    /// Both changed independently: keep the Drive edit as a sibling.
    Diverged,
    /// The same Drive revision with other bytes (R20).
    Contradiction,
}

pub fn classify(
    pair: &Pair,
    local_head: i64,
    local: &Content,
    drive_revision: &str,
    remote: &Content,
) -> Action {
    if drive_revision == pair.drive_revision {
        if *remote == pair.content {
            Action::Unchanged
        } else {
            Action::Contradiction
        }
    } else if *remote == pair.content {
        Action::SameAsPair
    } else if local_head == pair.revision {
        Action::Import
    } else if local == remote {
        Action::Converged
    } else {
        Action::Diverged
    }
}

/// The newest head seen on a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub version: i64,
    pub revision: String,
    pub md5: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Current,
    /// A lower version: recorded, and the head does not move back (C2).
    Stale,
    /// One version with two heads or digests (C3).
    Contradiction,
}

/// Order a head observation by `version`, never by time or page position.
pub fn order(newest: Option<&Seen>, seen: &Seen) -> Order {
    match newest {
        None => Order::Current,
        Some(n) if seen.version > n.version => Order::Current,
        Some(n) if seen.version < n.version => Order::Stale,
        Some(n) if n.revision == seen.revision && n.md5 == seen.md5 => Order::Current,
        Some(_) => Order::Contradiction,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precheck {
    Pass,
    /// An older view than one already seen: read again, else pause (C5).
    Reread,
    /// The head is no longer P: abandon, pull and reclassify.
    Changed,
}

/// The direct head read must show P and m_P at a version no lower than any
/// already seen (R23).
pub fn precheck(base: &str, md5: &str, newest: Option<&Seen>, read: &Seen) -> Precheck {
    match order(newest, read) {
        Order::Stale | Order::Contradiction => Precheck::Reread,
        Order::Current if read.revision == base && read.md5 == md5 => Precheck::Pass,
        Order::Current => Precheck::Changed,
    }
}

#[cfg(test)]
mod tests;
