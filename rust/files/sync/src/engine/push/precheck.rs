//! Step 2: drain again, revalidate authority, generation and queued head, and
//! read a head that is still P with m_P (R23). Nothing later closes the window
//! (R24).

use super::super::{Engine, drain::Log, worker::Claim};
use super::prepare::Stop;
use crate::{
    Drive, Error,
    rules::{
        REREADS_MS,
        budget::Phase,
        pull::{self, Precheck, Seen},
    },
    store::{self, LinkState, Passed, Push, Source},
};
use aulora_files::{Holder, ObjectStore};

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    pub(super) async fn precheck(
        &self,
        claim: &Claim,
        push: &Push,
    ) -> Result<Result<Passed, Stop>, Error> {
        if let Err(why) = self.revalidate(claim, push).await? {
            return Ok(Err(why));
        }
        for wait in REREADS_MS.iter().map(Some).chain([None]) {
            match self.read_for_precheck(claim, push).await? {
                (Precheck::Changed, _) => return Ok(Err(Stop::Changed)),
                (Precheck::Pass, passed) => return self.passed(claim, push, passed).await,
                (Precheck::Reread, _) => {}
            }
            match wait {
                Some(ms) => self.time.sleep(*ms).await,
                None => break,
            }
        }
        Ok(Err(Stop::Pause("the Drive head did not settle")))
    }

    /// Drain, then authority and the queued head, as they are now.
    async fn revalidate(&self, claim: &Claim, push: &Push) -> Result<Result<(), Stop>, Error> {
        let link = &claim.link;
        let budget = claim.budget(Phase::Before);
        self.drain(&Log::of(link), budget).await?;
        // A G7 or a late completion may have halted the link since the push
        // began: nothing more goes to Drive then.
        let mut db = self.pool.acquire().await?;
        if store::load_link(&mut db, &link.id).await?.state != LinkState::Active {
            return Ok(Err(Stop::Pause("the link was halted during the push")));
        }
        drop(db);
        if let Some(why) = self.refusal(link, budget, true).await? {
            return Ok(Err(Stop::Halt(why)));
        }
        let holder = Holder::new(&link.holder);
        if self.files.head_for(&holder, &link.file).await?.id != push.queued_revision {
            return Ok(Err(Stop::Pause("a newer save replaced the queued one")));
        }
        Ok(Ok(()))
    }

    /// One direct head read, judged against every version already seen (R23).
    async fn read_for_precheck(
        &self,
        claim: &Claim,
        push: &Push,
    ) -> Result<(Precheck, Passed), Error> {
        let link = &claim.link;
        let budget = claim.budget(Phase::Before);
        // Everything committed by now was seen before this read was asked
        // for, so what it does not name as head is older than it (R12).
        let mut db = self.pool.acquire().await?;
        let cutoff = store::last_seq(&mut db, &link.id).await?;
        drop(db);
        let (head, recorded) = self
            .read_head(link, budget, Source::Precheck, Some(&push.operation))
            .await?;
        let mut db = self.pool.acquire().await?;
        let newest = store::newest_head(&mut db, &link.id, recorded.seq).await?;
        let seen = Seen {
            version: head.version,
            revision: head.revision,
            md5: head.md5,
        };
        let verdict = pull::precheck(&push.base_revision, &push.base_md5, newest.as_ref(), &seen);
        // Timed from the response (R24), not from when it was written down.
        let passed = Passed {
            seq: recorded.seq,
            cutoff: if self.ordered() { cutoff } else { recorded.seq },
            version: seen.version,
            at: recorded.at,
        };
        Ok((verdict, passed))
    }

    async fn passed(
        &self,
        claim: &Claim,
        push: &Push,
        passed: Passed,
    ) -> Result<Result<Passed, Stop>, Error> {
        let mut db = self.pool.acquire().await?;
        store::record_precheck(&mut db, &push.operation, passed.seq, passed.at).await?;
        drop(db);
        self.probe("recorded the pre-check").await;
        if self.match_digests(claim, Some(&push.operation)).await? {
            return Ok(Err(Stop::Pause("a late completion was found")));
        }
        Ok(Ok(passed))
    }
}
