//! The proven U: receipt and common pair in one transaction, with what step 4
//! still owes. Then, separately, whether U is still current (step 6).

use super::super::{
    Engine, Planted,
    access::unusable,
    call::Budget,
    pull::move_pair,
    worker::{Claim, Outcome},
};
use crate::{
    Drive, Error, RevisionMeta,
    rules::{
        budget::Phase,
        proof::{self, Completion, Identity, Queued},
        pull::{Content, Pair},
        session::{self, Event, State},
    },
    store::{self, Gap, INTERVAL, Link, LinkState, Push, Source, Wrote},
};
use aulora_files::{Hold, ObjectStore};
use sqlx::PgConnection;

/// The bytes this push queued, as the rules compare them.
fn queued<'a>(claim: &'a Claim, push: &'a Push) -> Queued<'a> {
    Queued {
        target: &claim.link.drive_file,
        md5: &push.queued_md5,
        size: push.queued_size,
    }
}

/// R1 and R3 on the stored reply against the ledger as it is now: the head it
/// names and its version, or why U is unidentified.
pub(super) async fn reply_of(
    db: &mut PgConnection,
    claim: &Claim,
    push: &Push,
) -> Result<Result<(String, i64), String>, Error> {
    let ledger = store::sightings(db, &claim.link.id).await?;
    let queued = queued(claim, push);
    let judged = proof::completion(push.reply.as_ref(), &queued, push.last_sent_seq, &ledger);
    Ok(match judged {
        Completion::Proven { head, version } => Ok((head, version)),
        Completion::Unidentified(why) => Err(format!("session completed, U unidentified: {why}")),
    })
}

/// What the proof established.
struct Proven {
    head: String,
    version: i64,
    /// Seen, accounted for by nothing, and not proven later than U.
    candidates: Vec<String>,
    gaps: Vec<&'static str>,
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// R1–R3, R2 and R12 over the reply, the traversals and the ledger as they
    /// stand under the link's lock. Whatever another worker commits later is
    /// accounted for by itself; nothing that committed before is missed.
    async fn judge(
        &self,
        db: &mut PgConnection,
        claim: &Claim,
        push: &Push,
    ) -> Result<Result<Proven, String>, Error> {
        let named = match &push.reply {
            Some(reply) if self.planted(Planted::AcceptByContent) => {
                Ok((reply.revision.clone(), reply.version))
            }
            _ => reply_of(db, claim, push).await?,
        };
        let (head, version) = match named {
            Ok(named) => named,
            Err(why) => return Ok(Err(why)),
        };
        let (listings, stable) = store::traversals(db, &push.operation).await?;
        let ledger = store::sightings(db, &claim.link.id).await?;
        let queued = queued(claim, push);
        let first = push.first_sent_seq;
        match proof::identity(&head, &queued, first, &listings, &ledger) {
            Identity::Ambiguous(why) if !self.planted(Planted::AcceptByContent) => {
                return Ok(Err(format!("U identity ambiguous: {why}")));
            }
            _ => {}
        }
        let floor = if self.by_seq() { first } else { 0 };
        let unexplained = store::unexplained(db, &claim.link.id, floor).await?;
        let candidates = unexplained
            .into_iter()
            // Later than U by E2, or owed since before the send.
            .filter(|r| !r.versions.iter().any(|v| *v > version))
            .filter(|r| r.id != head && !r.item.is_some_and(|item| item.settled))
            .map(|r| r.id)
            .collect();
        let mut gaps = Vec::new();
        if !stable {
            gaps.push("unstable listing");
        }
        let has_base = |t: &Vec<RevisionMeta>| t.iter().any(|r| r.id == push.base_revision);
        if !listings.last().is_some_and(has_base) {
            gaps.push("missing boundary");
        }
        Ok(Ok(Proven {
            head,
            version,
            candidates,
            gaps,
        }))
    }

    /// The pair moves to U, unless U's identity is in doubt: then nothing has
    /// changed, and the answer says why.
    pub(super) async fn commit_push(
        &self,
        claim: &Claim,
        operation: &str,
    ) -> Result<Result<(), String>, Error> {
        let mut db = self.begin().await?;
        // The file's head, then the link.
        let pending = Hold::PendingDelivery;
        aulora_files::release_in(&mut db, &claim.link.file, pending, operation).await?;
        let link = store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        let push = store::load_push(&mut db, operation).await?;
        let proven = match self.judge(&mut db, claim, &push).await? {
            Ok(proven) => proven,
            Err(why) => {
                db.rollback().await?;
                return Ok(Err(why));
            }
        };
        let digest = sqlx::query_scalar("SELECT digest FROM file_revisions WHERE id=$1")
            .bind(push.queued_revision)
            .fetch_one(&mut *db)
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
        match push.delivers {
            None => move_pair(&mut db, &link, &pair, proven.version).await?,
            // The pair stays until the copy is dealt with too.
            Some(divergence) => {
                let holder = format!("delivery:{divergence}");
                aulora_files::hold_in(&mut db, &link.file, pair.revision, pending, &holder).await?;
                store::set_delivered(&mut db, divergence, &pair, proven.version).await?;
            }
        }
        let (file, aulora) = (&link.drive_file, push.queued_revision);
        let by = Some(operation);
        store::set_imported(&mut db, &link.id, file, &proven.head, aulora, by).await?;
        store::mark_wrote(&mut db, operation, Wrote::By(proven.version)).await?;
        self.reconciled(&mut db, &push).await?;
        self.owe_interval(&mut db, &link, &push, &proven).await?;
        store::end_push(&mut db, operation).await?;
        // Recording what Drive already did needs nobody's access, but the link
        // goes no further without it.
        if let Some(why) = unusable(self.files.host(), &mut db, &link).await? {
            store::halt(&mut db, &link.id, LinkState::Stopped, why, self.now()).await?;
        }
        if !self.by_seq() {
            store::account(&mut db, &link.id, self.now()).await?;
        }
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

    /// Candidates, an unstable S_a or a missing P need step 4: owe it, keep what
    /// it needs, and push no more until it is over.
    async fn owe_interval(
        &self,
        db: &mut PgConnection,
        link: &Link,
        push: &Push,
        proven: &Proven,
    ) -> Result<(), Error> {
        let (file, link) = (&link.file, link.id.as_str());
        if proven.candidates.is_empty() && proven.gaps.is_empty() {
            return Ok(());
        }
        let at = self.now();
        for detail in &proven.gaps {
            let gap = Gap::of(link, Some(&push.operation), "G7", detail);
            store::record_gap(db, gap, at).await?;
        }
        for needed in [push.base, push.queued_revision] {
            self.hold_for(db, file, needed, &push.operation).await?;
        }
        let candidates = &proven.candidates;
        store::mark_candidates(db, link, &push.operation, candidates, at).await?;
        let detail = serde_json::json!({
            "base": push.base_revision, "head": proven.head,
            "candidates": proven.candidates, "gaps": proven.gaps,
        })
        .to_string();
        store::owe(db, link, "interval", &push.operation, &detail, at).await?;
        store::halt(db, link, LinkState::Blocked, INTERVAL, at).await
    }

    /// Step 6: only a fresh head shows U is still current. Anything else is an
    /// ordinary pull against U, never an echo.
    pub(super) async fn converge_after(&self, claim: &Claim) -> Result<Outcome, Error> {
        let mut db = self.pool.acquire().await?;
        let link = store::load_link(&mut db, &claim.link.id).await?;
        drop(db);
        if link.grant_revoked {
            return Ok(Outcome::Done);
        }
        let budget = Budget {
            deadline: claim.job.deadline.max(self.now() + 60_000),
            ..claim.budget(Phase::After)
        };
        let current = match self.read_head(&link, budget, Source::HeadRead, None).await {
            Ok((head, _)) => head.revision == link.against().0.drive_revision,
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
