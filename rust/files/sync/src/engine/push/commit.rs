//! The proven U: receipt and common pair in one transaction, with what step 4
//! still owes. Then, separately, whether U is still current (step 6).

use super::super::{
    Engine, Planted,
    call::Budget,
    pull::move_pair,
    worker::{Claim, Outcome},
};
use crate::{
    Drive, Error, RevisionMeta,
    rules::{
        budget::Phase,
        proof::{self, Bound, Identity, Queued},
        pull::{Content, Pair},
        session::{self, Event, State},
    },
    store::{self, Gap, LinkState, Push, Source},
};
use aulora_files::{Hold, ObjectStore};
use sqlx::PgConnection;

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// `bound`, with E2 taken away by the planted bug.
    fn older_than(&self, push: &Push) -> Bound {
        let mut bound = bound(push);
        if !self.ordered() {
            bound.version = i64::MAX;
        }
        bound
    }
}

/// Where "older than P" ends for this push.
fn bound(push: &Push) -> Bound {
    Bound {
        seq: push.cutoff_seq,
        version: push.precheck_version,
    }
}

/// The bytes this push queued, as the rules compare them.
pub(super) fn queued<'a>(claim: &'a Claim, push: &'a Push) -> Queued<'a> {
    Queued {
        target: &claim.link.drive_file,
        md5: &push.queued_md5,
        size: push.queued_size,
    }
}

/// What the proof established.
pub(super) struct Proven {
    pub head: String,
    pub version: i64,
    pub traversals: Vec<Vec<RevisionMeta>>,
    pub stable: bool,
}

/// What of the interval P–U cannot be taken as settled.
struct Interval {
    candidates: Vec<String>,
    gaps: Vec<&'static str>,
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// R2, then R12, over the ledger as it stands under the link's lock. A
    /// sighting that another worker commits later is not this push's to judge;
    /// one that committed before is never missed.
    async fn judge(
        &self,
        db: &mut PgConnection,
        claim: &Claim,
        push: &Push,
        proven: &Proven,
    ) -> Result<Result<Interval, &'static str>, Error> {
        let ledger = store::sightings(db, &claim.link.id).await?;
        let bound = self.older_than(push);
        let queued = queued(claim, push);
        let listings = &proven.traversals;
        let identity = proof::identity(&proven.head, &queued, bound, listings, &ledger);
        match identity {
            Identity::Ambiguous(why) if !self.planted(Planted::AcceptByContent) => {
                return Ok(Err(why));
            }
            _ => {}
        }
        let base = &push.base_revision;
        let candidates = proof::candidates(base, &proven.head, proven.version, bound, &ledger);
        let mut gaps = Vec::new();
        if !proven.stable {
            gaps.push("unstable listing");
        }
        let has_base = |t: &Vec<RevisionMeta>| t.iter().any(|r| r.id == *base);
        if !listings.last().is_some_and(has_base) {
            gaps.push("missing boundary");
        }
        Ok(Ok(Interval { candidates, gaps }))
    }

    /// The pair moves to U, unless U's identity is in doubt: then nothing has
    /// changed, and the answer says why.
    pub(super) async fn commit_push(
        &self,
        claim: &Claim,
        push: &Push,
        proven: Proven,
    ) -> Result<Result<(), &'static str>, Error> {
        let link = &claim.link;
        // Recording what Drive already did needs nobody's access.
        let digest = sqlx::query_scalar("SELECT digest FROM revisions WHERE id=$1")
            .bind(push.queued_revision)
            .fetch_one(&self.pool)
            .await?;
        let pair = Pair {
            revision: push.queued_revision,
            drive_revision: proven.head.clone(),
            content: Content {
                sha: digest,
                md5: push.queued_md5.clone(),
                size: push.queued_size,
            },
        };
        let mut db = self.begin().await?;
        // The file's head, then the link.
        let pending = Hold::PendingDelivery;
        aulora_files::release_in(&mut db, &link.file, pending, &link.id).await?;
        store::lock_link(&mut db, &link.id, claim.generation).await?;
        let interval = match self.judge(&mut db, claim, push, &proven).await? {
            Ok(interval) => interval,
            Err(why) => {
                db.rollback().await?;
                return Ok(Err(why));
            }
        };
        move_pair(&mut db, link, &pair, bound(push)).await?;
        let file = &link.drive_file;
        let aulora = push.queued_revision;
        let op = Some(push.operation.as_str());
        store::set_imported(&mut db, &link.id, file, &proven.head, aulora, op).await?;
        self.reconciled(&mut db, push).await?;
        self.owe_interval(&mut db, claim, push, &proven, &interval)
            .await?;
        store::end_push(&mut db, &push.operation).await?;
        store::set_notice(&mut db, &link.id, None).await?;
        self.commit(db, "commit the push").await?;
        Ok(Ok(()))
    }

    async fn reconciled(&self, db: &mut PgConnection, push: &Push) -> Result<(), Error> {
        let Some(session) = &push.session else {
            return Ok(());
        };
        let state = store::load_session(db, session).await?.state;
        let event = if state == State::Active {
            Event::ProvenByFinalReply
        } else {
            Event::ProvenByStatus
        };
        debug_assert!(session::next(state, event).is_some());
        store::advance(db, session, event).await?;
        Ok(())
    }

    /// Candidates, an unstable S_a or a missing P need step 4, which is not
    /// built: say so, and push no more.
    async fn owe_interval(
        &self,
        db: &mut PgConnection,
        claim: &Claim,
        push: &Push,
        proven: &Proven,
        interval: &Interval,
    ) -> Result<(), Error> {
        if interval.candidates.is_empty() && interval.gaps.is_empty() {
            return Ok(());
        }
        let link = &claim.link.id;
        let at = self.now();
        for detail in &interval.gaps {
            let gap = Gap {
                link,
                operation: Some(&push.operation),
                reason: "G7",
                detail,
            };
            store::record_gap(db, gap, at).await?;
        }
        let detail = serde_json::json!({
            "base": push.base_revision, "head": proven.head,
            "candidates": interval.candidates, "gaps": interval.gaps,
        })
        .to_string();
        store::owe(db, link, "interval", &push.operation, &detail, at).await?;
        let why = "interval P–U not inspected";
        store::halt(db, link, LinkState::Blocked, why).await
    }

    /// Step 6: only a fresh head shows U is still current. Anything else is an
    /// ordinary pull against U, never an echo.
    pub(super) async fn converge_after(&self, claim: &Claim) -> Result<Outcome, Error> {
        let mut db = self.pool.acquire().await?;
        let link = store::load_link(&mut db, &claim.link.id).await?;
        drop(db);
        let budget = Budget {
            deadline: claim.job.deadline.max(self.now() + 60_000),
            ..claim.budget(Phase::After)
        };
        let current = match self.read_head(&link, budget, Source::HeadRead, None).await {
            Ok((head, _)) => head.revision == link.pair.drive_revision,
            Err(Error::Drive(_)) => false,
            Err(error) => return Err(error),
        };
        if !current {
            let mut db = self.pool.acquire().await?;
            self.queue_pull(&mut db, &link.id).await?;
        }
        self.match_digests(claim, None).await?;
        Ok(Outcome::Done)
    }
}
