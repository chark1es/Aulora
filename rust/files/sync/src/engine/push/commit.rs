//! The proven U: receipt and common pair in one transaction, with what step 4
//! still owes. Then, separately, whether U is still current (step 6).

use super::super::{
    Engine,
    call::Budget,
    pull::move_pair,
    worker::{Claim, Outcome},
};
use crate::{
    Drive, Error, RevisionMeta,
    rules::{
        budget::Phase,
        proof::{self, Bound},
        pull::{Content, Pair},
        session::{self, Event, State},
    },
    store::{self, Gap, LinkState, Push, Source},
};
use aulora_files::{Hold, ObjectStore};
use sqlx::PgConnection;

/// Where "older than P" ends for this push.
pub(super) fn bound(push: &Push) -> Bound {
    Bound {
        seq: push.cutoff_seq,
        version: push.precheck_version,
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
    async fn interval(
        &self,
        claim: &Claim,
        push: &Push,
        proven: &Proven,
    ) -> Result<Interval, Error> {
        let mut db = self.pool.acquire().await?;
        let ledger = store::sightings(&mut db, &claim.link.id).await?;
        let candidates = proof::candidates(
            &push.base_revision,
            &proven.head,
            proven.version,
            bound(push),
            &ledger,
        );
        let mut gaps = Vec::new();
        if !proven.stable {
            gaps.push("unstable listing");
        }
        let base = |t: &Vec<RevisionMeta>| t.iter().any(|r| r.id == push.base_revision);
        if !proven.traversals.last().is_some_and(base) {
            gaps.push("missing boundary");
        }
        Ok(Interval { candidates, gaps })
    }

    pub(super) async fn commit_push(
        &self,
        claim: &Claim,
        push: &Push,
        proven: Proven,
    ) -> Result<(), Error> {
        let link = &claim.link;
        let interval = self.interval(claim, push, &proven).await?;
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
        move_pair_locked(&mut db, claim, &pair, push).await?;
        let file = &link.drive_file;
        let aulora = push.queued_revision;
        let op = Some(push.operation.as_str());
        store::set_imported(&mut db, &link.id, file, &proven.head, aulora, op).await?;
        self.reconciled(&mut db, push).await?;
        self.owe_interval(&mut db, claim, push, &proven, &interval)
            .await?;
        store::end_push(&mut db, &push.operation).await?;
        store::set_notice(&mut db, &link.id, None).await?;
        self.commit(db, "commit the push").await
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
        self.match_digests(&link, None).await?;
        Ok(Outcome::Done)
    }
}

/// The pair moves to U, with the holds: the new base is kept, the delivery is
/// no longer pending.
async fn move_pair_locked(
    db: &mut PgConnection,
    claim: &Claim,
    pair: &Pair,
    push: &Push,
) -> Result<(), Error> {
    let link = &claim.link;
    aulora_files::release_in(db, &link.file, Hold::PendingDelivery, &link.id).await?;
    store::lock_link(db, &link.id, claim.generation).await?;
    move_pair(db, link, pair, bound(push)).await
}
