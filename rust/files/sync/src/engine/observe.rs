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
    store::{self, Entry, Gap, Link, LinkState, Obs, Recorded, Session, Source},
};
use aulora_files::ObjectStore;
use std::collections::HashSet;

/// A traversal between two head reads (R9).
pub(crate) struct Snapshot {
    pub head: Head,
    pub listing: Vec<RevisionMeta>,
    pub stable: bool,
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Add observations in one transaction. A known ID with other bytes is G7
    /// "ID contradiction" (R20).
    pub(crate) async fn record(
        &self,
        link: &Link,
        source: Source,
        operation: Option<&str>,
        seen: &[Obs],
    ) -> Result<Recorded, Error> {
        let at = self.now();
        let entry = Entry {
            link: &link.id,
            source,
            operation,
            at,
            ordered: self.ordered(),
        };
        let mut db = self.begin().await?;
        let mut last = Recorded {
            seq: 0,
            at,
            contradicts: false,
        };
        let mut contradicted = None;
        for obs in seen {
            last = store::observe(&mut db, entry, obs).await?;
            if last.contradicts {
                contradicted = Some(obs.revision.as_str());
            }
        }
        // Once for each revision, however often it is read again.
        if let Some(revision) = contradicted {
            let detail = format!("ID contradiction: {revision}");
            let gap = Gap {
                link: &link.id,
                operation,
                reason: "G7",
                detail: &detail,
            };
            if !store::has_gap(&mut db, &link.id, &detail).await? {
                store::record_gap(&mut db, gap, at).await?;
            }
            let why = "G7: a revision ID returned other bytes";
            store::halt(&mut db, &link.id, LinkState::Blocked, why).await?;
        }
        self.commit(db, "record observations").await?;
        Ok(last)
    }

    /// `files.get`, recorded before anything acts on it.
    pub(crate) async fn read_head(
        &self,
        link: &Link,
        budget: Budget,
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

    /// Every page, in one pass. Each page is recorded as it comes.
    async fn pages(
        &self,
        link: &Link,
        budget: Budget,
        operation: Option<&str>,
    ) -> Result<Vec<RevisionMeta>, Error> {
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
            if !seen.is_empty() {
                self.record(link, Source::Snapshot, operation, &seen)
                    .await?;
            }
            for entry in found.revisions {
                if ids.insert(entry.id.clone()) {
                    listing.push(entry);
                }
            }
            page = found.next;
            if page.is_none() || self.now() >= budget.deadline {
                break;
            }
        }
        match page {
            None => Ok(listing),
            Some(_) => Err(DriveError::Timeout.into()),
        }
    }

    /// A complete traversal. A page error or expired token restarts it from the
    /// first page, against the budget (R9, I15).
    pub(crate) async fn traverse(
        &self,
        link: &Link,
        budget: Budget,
        operation: Option<&str>,
    ) -> Result<Vec<RevisionMeta>, Error> {
        loop {
            match self.pages(link, budget, operation).await {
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
        budget: Budget,
        operation: &str,
    ) -> Result<Snapshot, Error> {
        let op = Some(operation);
        let (before, _) = self.read_head(link, budget, Source::Snapshot, op).await?;
        let listing = self.traverse(link, budget, op).await?;
        let (head, _) = self.read_head(link, budget, Source::Snapshot, op).await?;
        Ok(Snapshot {
            stable: before.version == head.version,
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
        db: &mut sqlx::PgConnection,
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
            let new = New {
                first_seq: revision.first_seq,
                md5: revision.md5.as_deref(),
                size: revision.size,
                attributed_to: revision.attributed_to.as_deref(),
            };
            let found: Vec<(&Session, Match)> = sessions
                .iter()
                .filter_map(|s| watch::matches(&new, &s.watched()).map(|m| (s, m)))
                .collect();
            let own = found
                .iter()
                .any(|(s, _)| Some(s.operation.as_str()) == current);
            if own {
                continue;
            }
            blocked |= found.iter().any(|(_, m)| *m == Match::Late);
            self.record_matches(db, link, &revision.id, &found).await?;
        }
        Ok((true, blocked))
    }

    async fn record_matches(
        &self,
        db: &mut sqlx::PgConnection,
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
                note = note.or(Some("possible late completion (retired session)"));
                let kind = "retired_inspection";
                store::owe(db, &link.id, kind, &subject, &detail, at).await?;
            }
        }
        store::mark_checked(db, &link.id, revision, note).await
    }

    /// G8 "suspected late completion": the last committed pair stays, and the
    /// inspection from the stored boundary is owed (L1, L3, L4).
    pub(crate) async fn late(
        &self,
        db: &mut sqlx::PgConnection,
        link: &Link,
        session: &Session,
        detail: &str,
    ) -> Result<(), Error> {
        let at = self.now();
        let gap = Gap {
            link: &link.id,
            operation: Some(&session.operation),
            reason: "G8",
            detail: "suspected late completion",
        };
        store::record_gap(db, gap, at).await?;
        let why = "G8: suspected late completion";
        store::halt(db, &link.id, LinkState::Stopped, why).await?;
        store::owe(db, &link.id, "inspection", &session.id, detail, at).await
    }
}
