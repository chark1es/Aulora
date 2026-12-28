//! Writing what Drive said into the ledger, and matching each new revision
//! against every session digest (R7).

use super::{
    Engine,
    call::{Budget, point, request},
    worker::Claim,
};
use crate::{
    Drive, DriveError, Error, Head, RevisionMeta,
    rules::watch::{self, Match, New},
    store::{
        self, CONTRADICTION, Entry, Gap, Link, LinkState, Obs, Recorded, Session, Source, Wrote,
    },
};
use aulora_files::ObjectStore;
use sqlx::PgConnection;
use std::collections::HashSet;

/// A traversal between two head reads (R9).
pub(crate) struct Snapshot {
    pub head: Head,
    pub stable: bool,
    /// Every entry of the traversal, each ID once.
    pub listing: Vec<RevisionMeta>,
}

/// A complete traversal, and its row if it is evidence about a push.
pub(crate) struct Traversal {
    pub listing: Vec<RevisionMeta>,
    stored: Option<i64>,
}

/// What a traversal is for.
#[derive(Clone, Copy, Default)]
pub(crate) struct About<'a> {
    pub operation: Option<&'a str>,
    /// After that push's completion: evidence for R2 and R14.
    pub committed: bool,
}

/// Add observations inside the caller's transaction, which holds the ledger's
/// lock or has none to hold. A known ID with other bytes is G7 "ID contradiction"
/// (R20), and what nothing accounts for is owed from here on (R12).
pub(crate) async fn take(
    db: &mut PgConnection,
    entry: Entry<'_>,
    seen: &[Obs],
) -> Result<Recorded, Error> {
    let mut last = Recorded {
        seq: 0,
        at: entry.at,
        contradicts: false,
    };
    for obs in seen {
        last = store::observe(db, entry, obs).await?;
        if last.contradicts {
            store::uncheck_new_content(db, entry.link, &obs.revision, last.seq).await?;
            contradiction(db, entry, &obs.revision).await?;
        }
    }
    if !seen.is_empty() && entry.ordered {
        store::note_observing(db, entry.link).await?;
    }
    if !seen.is_empty() && !entry.by_seq {
        store::account(db, entry.link, entry.at).await?;
    }
    Ok(last)
}

/// One gap for each revision, however often it is read again. Pushes wait until
/// an inspection has read the file once more; the gap is for good.
pub(crate) async fn contradiction(
    db: &mut PgConnection,
    entry: Entry<'_>,
    revision: &str,
) -> Result<(), Error> {
    let detail = format!("ID contradiction: {revision}");
    if store::has_gap(db, entry.link, &detail).await? {
        return Ok(());
    }
    let gap = Gap {
        revision: Some(revision),
        ..Gap::of(entry.link, entry.operation, "G7", &detail)
    };
    store::record_gap(db, gap, entry.at).await?;
    let about = serde_json::json!({ "revision": revision }).to_string();
    store::owe(db, entry.link, "contradiction", revision, &about, entry.at).await?;
    let blocked = LinkState::Blocked;
    store::halt(db, entry.link, blocked, CONTRADICTION, entry.at).await
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    pub(crate) fn entry<'a>(
        &self,
        link: &'a str,
        source: Source,
        operation: Option<&'a str>,
    ) -> Entry<'a> {
        Entry {
            link,
            source,
            operation,
            at: self.now(),
            ordered: self.ordered(),
            by_seq: self.by_seq(),
        }
    }

    /// Add observations in one transaction.
    pub(crate) async fn record(
        &self,
        link: &Link,
        source: Source,
        operation: Option<&str>,
        seen: &[Obs],
    ) -> Result<Recorded, Error> {
        let entry = self.entry(&link.id, source, operation);
        let mut db = self.begin().await?;
        if self.ordered() {
            store::lock_ledger(&mut db, &link.id).await?;
        }
        let last = take(&mut db, entry, seen).await?;
        self.commit(db, "record observations").await?;
        Ok(last)
    }

    /// `files.get`, recorded before anything acts on it.
    pub(crate) async fn read_head(
        &self,
        link: &Link,
        budget: Budget<'_>,
        source: Source,
        operation: Option<&str>,
    ) -> Result<(Head, Recorded), Error> {
        let call = request(link);
        let head = self
            .call(budget, point!("head"), || {
                self.drive.head(&call, &link.drive_file, link.shared())
            })
            .await?;
        if head.id != link.drive_file {
            return Err(DriveError::Unreadable.into());
        }
        let obs = [Obs::head(&head)];
        let recorded = self.record(link, source, operation, &obs).await?;
        Ok((head, recorded))
    }

    /// Every page, in one pass. Each page is recorded as it comes, and the whole
    /// with the last one if it is evidence for R2: then this gives its row.
    async fn pages(
        &self,
        link: &Link,
        budget: Budget<'_>,
        about: About<'_>,
    ) -> Result<Traversal, Error> {
        let call = request(link);
        let mut listing = Vec::new();
        let mut ids = HashSet::new();
        let mut page: Option<String> = None;
        loop {
            let request = self
                .drive
                .list_revisions(&call, &link.drive_file, page.as_deref());
            let found = self.once(point!("list revisions"), request).await?;
            let seen: Vec<Obs> = found.revisions.iter().map(Obs::listed).collect();
            for entry in found.revisions {
                if ids.insert(entry.id.clone()) {
                    listing.push(entry);
                }
            }
            page = found.next;
            let whole = page.is_none().then_some(listing.as_slice());
            let stored = self.record_page(link, about, &seen, whole).await?;
            if page.is_none() {
                return Ok(Traversal { listing, stored });
            }
            if self.now() >= budget.deadline {
                return Err(DriveError::Timeout.into());
            }
        }
    }

    /// One page and, with a push's last one, the traversal it completes. Nothing
    /// can lose the traversal once its last page is known (R2, K12).
    async fn record_page(
        &self,
        link: &Link,
        about: About<'_>,
        seen: &[Obs],
        whole: Option<&[RevisionMeta]>,
    ) -> Result<Option<i64>, Error> {
        let entry = self.entry(&link.id, Source::Snapshot, about.operation);
        let mut db = self.begin().await?;
        if self.ordered() {
            store::lock_ledger(&mut db, &link.id).await?;
        }
        take(&mut db, entry, seen).await?;
        if let Some(listing) = whole {
            store::note_history(&mut db, &link.id, listing, self.now()).await?;
        }
        let evidence = about.operation.filter(|_| about.committed).zip(whole);
        let stored = match evidence {
            Some((operation, listing)) => {
                Some(store::store_traversal(&mut db, operation, listing).await?)
            }
            None => None,
        };
        let step = match stored {
            Some(_) => "store a traversal",
            None => "record observations",
        };
        self.commit(db, step).await?;
        Ok(stored)
    }

    /// A complete traversal. A page error or expired token restarts it from the
    /// first page, against the budget (R9, I15).
    pub(crate) async fn traverse(
        &self,
        link: &Link,
        budget: Budget<'_>,
        about: About<'_>,
    ) -> Result<Traversal, Error> {
        loop {
            match self.pages(link, budget, about).await {
                Err(Error::Drive(e)) if e.retryable() || e == DriveError::PageExpired => {
                    if !self.back_off(budget).await? {
                        return Err(e.into());
                    }
                }
                done => return done,
            }
        }
    }

    /// R9: a head read, a traversal and a second head read. Stable when both
    /// reads show one `version`, which never says the listing is complete.
    pub(crate) async fn snapshot(
        &self,
        link: &Link,
        budget: Budget<'_>,
        about: About<'_>,
    ) -> Result<Snapshot, Error> {
        let op = about.operation;
        let (before, _) = self.read_head(link, budget, Source::Snapshot, op).await?;
        let Traversal { listing, stored } = self.traverse(link, budget, about).await?;
        let (head, _) = self.read_head(link, budget, Source::Snapshot, op).await?;
        let stable = before.version == head.version;
        if let Some(id) = stored.filter(|_| stable) {
            let mut db = self.begin().await?;
            store::mark_stable(&mut db, id, &head.revision).await?;
            self.commit(db, "mark the traversal stable").await?;
        }
        Ok(Snapshot {
            stable,
            head,
            listing,
        })
    }

    /// Match revisions not yet matched against the link's digests. The push in
    /// hand is left out until R1–R2 have judged it. Says whether one blocked
    /// the link.
    pub(crate) async fn match_digests(
        &self,
        claim: &Claim,
        current: Option<&str>,
    ) -> Result<bool, Error> {
        let mut db = self.begin().await?;
        let (seen, blocked) = self.match_in(&mut db, claim, current).await?;
        if seen {
            self.commit(db, "record digest matches").await?;
        } else {
            db.rollback().await?;
        }
        Ok(blocked)
    }

    /// The same inside the caller's transaction: under the link's lock and a
    /// current claim, so that no revision is ticked off against a list of
    /// sessions that another worker has since added to. Says whether anything
    /// was new, and whether it blocked the link.
    pub(crate) async fn match_in(
        &self,
        db: &mut PgConnection,
        claim: &Claim,
        current: Option<&str>,
    ) -> Result<(bool, bool), Error> {
        let link = &claim.link;
        store::lock_link(db, &link.id, claim.generation).await?;
        let new = store::unchecked(db, &link.id).await?;
        if new.is_empty() {
            return Ok((false, false));
        }
        let sessions = store::link_sessions(db, &link.id).await?;
        let mut blocked = false;
        for revision in new {
            let contents = store::contents(db, &link.id, &revision.id).await?;
            let matched = |s: &Session| {
                contents.iter().find_map(|(md5, size)| {
                    let new = New {
                        first_seq: revision.first_seq,
                        md5: md5.as_deref(),
                        size: *size,
                        attributed_to: revision.attributed_to.as_deref(),
                    };
                    watch::matches(&new, &s.watched())
                })
            };
            let mut found: Vec<(&Session, Match)> = sessions
                .iter()
                .filter_map(|s| matched(s).map(|m| (s, m)))
                .collect();
            for (session, matched) in &mut found {
                if *matched == Match::Late && store::awaited(db, &link.id, session).await? {
                    *matched = Match::Reviewed;
                }
            }
            let own = found
                .iter()
                .any(|(s, _)| Some(s.operation.as_str()) == current);
            if own {
                continue;
            }
            blocked |= found.iter().any(|(_, m)| *m == Match::Late);
            self.record_matches(db, link, &revision.id, &found).await?;
        }
        // A match widens what those pushes may have displaced.
        if !self.by_seq() {
            store::account(db, &link.id, self.now()).await?;
        }
        Ok((true, blocked))
    }

    async fn record_matches(
        &self,
        db: &mut PgConnection,
        link: &Link,
        revision: &str,
        found: &[(&Session, Match)],
    ) -> Result<(), Error> {
        let at = self.now();
        let mut note = None;
        for (session, matched) in found {
            let detail = serde_json::json!({
                "from": session.boundary_revision, "to": revision, "session": session.id,
            })
            .to_string();
            let subject = format!("{} {revision}", session.id);
            if *matched == Match::Late {
                note = Some("suspected late completion");
                self.late(db, link, session, &detail).await?;
            } else {
                note = note.or(Some(match matched {
                    Match::Reviewed => "a reviewed upload",
                    _ => "possible late completion (retired session)",
                }));
                let kind = "retired_inspection";
                // The log holds these very bytes, as the save that session carried,
                // so no pin is spent on them.
                let queued = store::load_push(db, &session.operation).await?;
                store::set_held(db, &link.id, revision, queued.queued_revision).await?;
                store::mark_wrote(db, &session.operation, Wrote::Sometime).await?;
                store::owe(db, &link.id, kind, &subject, &detail, at).await?;
            }
        }
        store::mark_checked(db, &link.id, revision, note).await
    }

    /// G8 "suspected late completion": the last committed pair stays, and the
    /// inspection from the stored boundary is owed (L1, L3, L4). A push whose G8
    /// still waits for its review gets no second one: the match is noted on the
    /// revision, which the reviewer sees, and the inspection is owed all the same.
    pub(crate) async fn late(
        &self,
        db: &mut PgConnection,
        link: &Link,
        session: &Session,
        detail: &str,
    ) -> Result<(), Error> {
        let at = self.now();
        store::mark_wrote(db, &session.operation, Wrote::Sometime).await?;
        if !store::under_review(db, &session.operation).await? {
            let (operation, late) = (
                Some(session.operation.as_str()),
                "suspected late completion",
            );
            store::record_gap(db, Gap::of(&link.id, operation, "G8", late), at).await?;
            let why = "G8: suspected late completion";
            store::halt(db, &link.id, LinkState::Stopped, why, at).await?;
        }
        store::owe(db, &link.id, "inspection", &session.id, detail, at).await
    }
}
