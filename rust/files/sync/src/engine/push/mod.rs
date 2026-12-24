//! D16: prepare, check again, send the last chunk, prove the commit (steps 1–3),
//! then check convergence on its own (step 6).

mod commit;
mod precheck;
mod prepare;
mod prove;
mod send;
mod settle;

use super::{
    Engine,
    watch::Settled,
    worker::{Claim, Outcome},
};
use crate::{
    Drive, Error,
    rules::session::Event,
    store::{self, LinkState, Push, PushPhase},
};
use aulora_files::{Actor, ObjectStore};

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    pub(crate) async fn run_push(&self, claim: &Claim) -> Result<Outcome, Error> {
        let link = &claim.link;
        if let Some(operation) = &claim.job.operation {
            let mut db = self.pool.acquire().await?;
            let push = store::load_push(&mut db, operation).await?;
            drop(db);
            match push.phase {
                // Judged from its own session, under its own deadline (K0).
                PushPhase::Sending | PushPhase::Completed => {
                    return self.recover(claim, &push).await;
                }
                // Nothing committed: the push begins again at step 1.
                PushPhase::Preparing => self.abandon(claim, &push).await?,
                PushPhase::Ended => return Ok(Outcome::Done),
            }
        }
        if link.state != LinkState::Active {
            return Ok(Outcome::Done);
        }
        if self.now() >= claim.job.deadline {
            return Ok(Outcome::Paused(
                "the push deadline passed before sending".into(),
            ));
        }
        match self.settle_sessions(claim).await? {
            Settled::Clear => {}
            Settled::Wait(until) => return Ok(Outcome::Again(until)),
            Settled::Stopped => return Ok(Outcome::Done),
        }
        self.send_push(claim).await
    }

    /// Drop a push before its final chunk. The session, if any, stays watched.
    pub(crate) async fn abandon(&self, claim: &Claim, push: &Push) -> Result<(), Error> {
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        if let Some(session) = &push.session {
            store::advance(&mut db, session, Event::Abandoned).await?;
        }
        store::end_push(&mut db, &push.operation).await?;
        self.commit(db, "abandon the push").await
    }

    /// The bytes a push queued, read with the holder's access.
    async fn queued_bytes(&self, claim: &Claim, revision: i64) -> Result<Vec<u8>, Error> {
        let holder = Actor::service(&claim.link.holder);
        self.bytes_of(&holder, &claim.link.file, revision).await
    }
}
