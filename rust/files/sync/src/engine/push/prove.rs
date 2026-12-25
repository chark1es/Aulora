//! R1–R3 on the stored reply, then complete post-commit traversals for R2 (R11).
//! What they prove is judged where the pair moves.

use super::super::{
    Engine,
    observe::About,
    worker::{Claim, Outcome},
};
use super::commit::reply_of;
use crate::{
    Drive, Error,
    rules::{SNAPSHOT_ATTEMPTS, budget::Phase},
    store::{self, Push},
};
use aulora_files::ObjectStore;

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    pub(super) async fn prove(&self, claim: &Claim, operation: &str) -> Result<Outcome, Error> {
        let mut db = self.pool.acquire().await?;
        let push = store::load_push(&mut db, operation).await?;
        // A reply that names no U needs no traversal to refuse it.
        let named = reply_of(&mut db, claim, &push).await?;
        drop(db);
        let refused = match named {
            Err(why) => Some(why),
            Ok(_) => {
                self.post_commit(claim, &push).await?;
                self.commit_push(claim, operation).await?.err()
            }
        };
        if let Some(why) = refused {
            self.g8(claim, &push, &why).await?;
            return Ok(Outcome::Done);
        }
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
        let about = About {
            operation: Some(&push.operation),
            committed: true,
        };
        while self.now() <= push.deadline {
            let (mut db, link) = self.fenced(claim).await?;
            // Its credential is not used again: R2 is judged on what there is.
            let n = match link.grant_revoked {
                true => i32::MAX,
                false => store::count_snapshot(&mut db, &push.operation).await?,
            };
            db.commit().await?;
            if n > SNAPSHOT_ATTEMPTS {
                break;
            }
            let found = match self.snapshot(&claim.link, budget, about).await {
                Ok(found) => found,
                Err(Error::Drive(_)) => break,
                Err(error) => return Err(error),
            };
            self.probe("stored a traversal").await;
            if found.stable {
                break;
            }
        }
        Ok(())
    }
}
