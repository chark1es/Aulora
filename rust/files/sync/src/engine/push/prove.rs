//! R1–R3 on the stored reply, then R2 over complete post-commit traversals
//! (R11).

use super::super::{
    Engine,
    worker::{Claim, Outcome},
};
use super::commit::{Proven, bound};
use crate::{
    Drive, Error,
    rules::{
        SNAPSHOT_ATTEMPTS,
        budget::Phase,
        proof::{self, Completion, Identity, Queued},
    },
    store::{self, Push},
};
use aulora_files::ObjectStore;

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    pub(super) async fn prove(&self, claim: &Claim, operation: &str) -> Result<Outcome, Error> {
        let mut db = self.pool.acquire().await?;
        let push = store::load_push(&mut db, operation).await?;
        let ledger = store::sightings(&mut db, &claim.link.id).await?;
        drop(db);
        let queued = Queued {
            target: &claim.link.drive_file,
            md5: &push.queued_md5,
            size: push.queued_size,
        };
        let judged = proof::completion(push.reply.as_ref(), &queued, push.precheck_seq, &ledger);
        let (head, version) = match judged {
            Completion::Proven { head, version } => (head, version),
            Completion::Unidentified(why) => {
                let detail = format!("session completed, U unidentified: {why}");
                self.g8(claim, &push, &detail).await?;
                return Ok(Outcome::Done);
            }
        };
        self.post_commit(claim, &push).await?;
        let mut db = self.pool.acquire().await?;
        let (traversals, stable) = store::traversals(&mut db, operation).await?;
        let ledger = store::sightings(&mut db, &claim.link.id).await?;
        drop(db);
        let identity = proof::identity(&head, &queued, bound(&push), &traversals, &ledger);
        if let Identity::Ambiguous(why) = identity {
            let detail = format!("U identity ambiguous: {why}");
            self.g8(claim, &push, &detail).await?;
            return Ok(Outcome::Done);
        }
        let proven = Proven {
            head,
            version,
            traversals,
            stable,
        };
        self.commit_push(claim, &push, proven).await?;
        self.converge_after(claim).await
    }

    /// S_a: traversals until one is stable, within the attempts, the reserved
    /// retries and the push deadline. Every complete one is kept for R2.
    async fn post_commit(&self, claim: &Claim, push: &Push) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        if store::traversals(&mut db, &push.operation).await?.1 {
            return Ok(());
        }
        drop(db);
        let mut budget = claim.budget(Phase::After);
        budget.deadline = push.deadline;
        while self.now() <= push.deadline {
            let mut db = self.pool.acquire().await?;
            let n = store::count_snapshot(&mut db, &push.operation).await?;
            drop(db);
            if n > SNAPSHOT_ATTEMPTS {
                break;
            }
            let found = match self.snapshot(&claim.link, budget, &push.operation).await {
                Ok(found) => found,
                Err(Error::Drive(_)) => break,
                Err(error) => return Err(error),
            };
            let mut db = self.pool.acquire().await?;
            let listing = &found.listing;
            store::store_traversal(&mut db, &push.operation, n, found.stable, listing).await?;
            drop(db);
            self.probe("stored a traversal").await;
            if found.stable {
                break;
            }
        }
        Ok(())
    }
}
