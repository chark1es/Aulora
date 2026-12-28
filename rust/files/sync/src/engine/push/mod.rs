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
    access::barred,
    watch::Settled,
    worker::{Claim, Outcome},
};
use crate::{
    Drive, Error,
    rules::session::Event,
    store::{self, LinkState, Push, PushPhase},
};
use aulora_files::{Hold, Holder, ObjectStore};

const PAST_DEADLINE: &str = "the push deadline passed before sending";

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// What an earlier run of this job left of its push: how that ended, or
    /// nothing if there is none to be ended.
    pub(crate) async fn take_up(&self, claim: &Claim) -> Result<Option<Outcome>, Error> {
        let Some(operation) = &claim.job.operation else {
            return Ok(None);
        };
        let mut db = self.pool.acquire().await?;
        let push = store::load_push(&mut db, operation).await?;
        drop(db);
        match push.phase {
            // Judged from its own session, under its own deadline (K0).
            PushPhase::Sending | PushPhase::Completed => self.recover(claim, &push).await.map(Some),
            // Nothing committed: the push begins again at step 1.
            PushPhase::Preparing => {
                self.abandon(claim, &push).await?;
                Ok(None)
            }
            PushPhase::Ended => Ok(Some(Outcome::Done)),
        }
    }

    pub(crate) async fn run_push(&self, claim: &Claim) -> Result<Outcome, Error> {
        if let Some(ended) = self.take_up(claim).await? {
            return Ok(ended);
        }
        let mut db = self.pool.acquire().await?;
        let link = store::load_link(&mut db, &claim.link.id).await?;
        let refused = barred(self.files.host(), &mut db, &link).await?;
        drop(db);
        if link.state != LinkState::Active {
            return Ok(Outcome::Done);
        }
        if let Some(why) = refused {
            self.stop(claim, why).await?;
            return Ok(Outcome::Done);
        }
        if self.now() >= claim.job.deadline {
            return Ok(Outcome::Paused(PAST_DEADLINE.into()));
        }
        // No byte goes to a copy that somebody may see who may not see the original.
        if link.copy_of.is_some() && !self.settle_access(claim).await? {
            return Ok(Outcome::Done);
        }
        self.send_when_settled(claim).await
    }

    /// Settle what earlier sessions may still do, then send.
    pub(crate) async fn send_when_settled(&self, claim: &Claim) -> Result<Outcome, Error> {
        match self.settle_sessions(claim).await? {
            Settled::Clear => {}
            Settled::Wait(until) => return Ok(Outcome::Again(until)),
            Settled::Stopped => return Ok(Outcome::Done),
        }
        self.send_push(claim).await
    }

    /// Drop a push before its final chunk. The session, if any, stays watched,
    /// and the bytes stay held until that watch ends.
    pub(crate) async fn abandon(&self, claim: &Claim, push: &Push) -> Result<(), Error> {
        let mut db = self.begin().await?;
        if push.session.is_none() {
            let hold = Hold::PendingDelivery;
            aulora_files::release_in(&mut db, &claim.link.file, hold, &push.operation).await?;
        }
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        if let Some(session) = &push.session {
            store::advance(&mut db, session, Event::Abandoned).await?;
        }
        store::end_push(&mut db, &push.operation).await?;
        self.commit(db, "abandon the push").await
    }

    /// The bytes a push queued, read with the holder's access.
    async fn queued_bytes(&self, claim: &Claim, revision: i64) -> Result<Vec<u8>, Error> {
        let holder = Holder::new(&claim.link.holder);
        self.bytes_of(&holder, &claim.link.file, revision).await
    }
}
