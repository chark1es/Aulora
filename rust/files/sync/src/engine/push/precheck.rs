//! Step 2: drain again, revalidate authority, generation and queued head, and
//! read a head that is still P with m_P (R23). Nothing later closes the window
//! (R24).

use super::super::{Engine, Planted, access::barred, drain::Log, worker::Claim};
use super::{PAST_DEADLINE, prepare::Stop};
use crate::{
    Drive, Error,
    rules::{
        REREADS_MS,
        budget::Phase,
        pull::{self, Precheck, Seen},
    },
    store::{self, Link, LinkState, Passed, Push, Source},
};
use aulora_files::{Holder, ObjectStore};
use sqlx::PgConnection;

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

    async fn still_clear(&self, link: &Link, push: &Push) -> Result<Result<(), Stop>, Error> {
        let mut db = self.pool.acquire().await?;
        self.clear(&mut db, &link.id, push).await
    }

    /// Whoever lost the original loses the copy before anything more is sent to it:
    /// also if that shows in the middle of a push.
    async fn access_first(&self, claim: &Claim) -> Result<Result<(), Stop>, Error> {
        let link = &claim.link;
        if link.copy_of.is_none() || self.planted(Planted::SendBeforeAccess) {
            return Ok(Ok(()));
        }
        let mut db = self.pool.acquire().await?;
        let due = store::access_due(&mut db, &link.id, self.now()).await?;
        drop(db);
        Ok(match due && !self.settle_access(claim).await? {
            true => Err(Stop::Changed),
            false => Ok(()),
        })
    }

    /// The same before an upload goes on. Only a planted bug doesn't listen to it.
    pub(super) async fn precheck_again(
        &self,
        claim: &Claim,
        push: &Push,
    ) -> Result<Result<Passed, Stop>, Error> {
        let checked = self.precheck(claim, push).await?;
        if checked.is_ok() || !self.planted(Planted::ResumeUnchecked) {
            return Ok(checked);
        }
        let (_, passed) = self.read_for_precheck(claim, push).await?;
        self.passed(claim, push, passed).await
    }

    /// Drain, then authority and the queued head, as they are now. The drain uses
    /// the grant too, so whether it still may be used is asked before.
    async fn revalidate(&self, claim: &Claim, push: &Push) -> Result<Result<(), Stop>, Error> {
        let link = &claim.link;
        let budget = claim.budget(Phase::Before);
        let settled = self.access_first(claim).await?;
        if settled.is_err() {
            return Ok(settled);
        }
        let clear = self.still_clear(link, push).await?;
        if clear.is_err() {
            return Ok(clear);
        }
        self.drain(&Log::of(link), budget).await?;
        let settled = self.access_first(claim).await?;
        if settled.is_err() {
            return Ok(settled);
        }
        let clear = self.still_clear(link, push).await?;
        if clear.is_err() {
            return Ok(clear);
        }
        if let Some(why) = self.refusal(link, budget, true).await? {
            return Ok(Err(Stop::Halt(why)));
        }
        let holder = Holder::new(&link.holder);
        match self.files.head_for(&holder, &link.file).await {
            Ok(head) if head.id == push.queued_revision => Ok(Ok(())),
            Ok(_) => Ok(Err(Stop::Pause("a newer save replaced the queued one"))),
            Err(aulora_files::Error::Denied) => Ok(Err(Stop::Halt(
                "the grant holder can no longer read the file",
            ))),
            Err(error) => Err(error.into()),
        }
    }

    /// Whether anything may go to Drive for this push, by what is recorded now.
    /// The fence asks under the link's lock, where nothing can be missed.
    pub(super) async fn clear(
        &self,
        db: &mut PgConnection,
        link: &str,
        push: &Push,
    ) -> Result<Result<(), Stop>, Error> {
        let now = store::load_link(db, link).await?;
        if let Some(why) = barred(self.files.host(), db, &now).await? {
            return Ok(Err(Stop::Halt(why)));
        }
        match push.delivers {
            None if now.state == LinkState::Active => {}
            Some(_) if store::only_diverged(db, link, false).await? => {
                if store::copy_undecided(db, link).await? {
                    return Ok(Err(Stop::Changed));
                }
                // What was reviewed, or nothing: a newer edit is a new decision.
                let same = now.divergence.as_ref().is_some_and(|d| {
                    Some(d.id) == push.delivers
                        && d.delivered.is_none()
                        && d.resolved_by.is_some()
                        && d.side.drive_revision == push.base_revision
                });
                if !same {
                    return Ok(Err(Stop::Changed));
                }
            }
            _ => return Ok(Err(Stop::Pause("the link was halted during the push"))),
        }
        if self.now() >= push.deadline {
            return Ok(Err(Stop::Pause(PAST_DEADLINE)));
        }
        if store::unsettled(db, link).await? {
            return Ok(Err(Stop::Changed));
        }
        // A worker beside this one may have learned that somebody lost access.
        let access = now.copy_of.is_some() && !self.planted(Planted::SendBeforeAccess);
        if access && store::access_due(db, link, self.now()).await? {
            return Ok(Err(Stop::Changed));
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
        let (mut db, _) = self.fenced(claim).await?;
        store::record_precheck(&mut db, &push.operation, passed.seq, passed.at).await?;
        db.commit().await?;
        self.probe("recorded the pre-check").await;
        if self.match_digests(claim, Some(&push.operation)).await? {
            return Ok(Err(Stop::Pause("a late completion was found")));
        }
        Ok(Ok(passed))
    }
}
