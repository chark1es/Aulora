//! Resolution delivery: take what a person decided to Drive, over exactly the
//! heads they reviewed, then deal with the copy, and only then move the pair.

use super::{
    Engine,
    access::barred,
    call::{point, request},
    pull::move_pair,
    worker::{Claim, Outcome},
};
use crate::{
    Drive, DriveError, Error,
    rules::{
        NOT_NOW_MS, PUSH_DEADLINE_MS,
        budget::Phase,
        pull::{Order, Pair},
    },
    store::{self, COPY_DONE, Divergence, JobKind, Link, LinkState, NewJob, Source},
};
use aulora_files::{Hold, Holder, ObjectStore};

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    pub(crate) async fn schedule_deliveries(&self) -> Result<(), Error> {
        let now = self.now();
        let mut db = self.pool.acquire().await?;
        let mut links = store::to_deliver(&mut db).await?;
        links.extend(store::to_name(&mut db, now).await?);
        links.sort();
        links.dedup();
        for link in links {
            let job = NewJob {
                kind: JobKind::Deliver,
                link: &link,
                session: None,
                not_before: now,
                deadline: now + PUSH_DEADLINE_MS,
                queued: None,
            };
            store::enqueue(&mut db, job).await?;
        }
        Ok(())
    }

    /// One durable job for a resolution. Each step leaves a receipt, and a restart
    /// goes on from the last one.
    pub(crate) async fn run_deliver(&self, claim: &Claim) -> Result<Outcome, Error> {
        let done = self.deliver(claim).await?;
        if done == Outcome::Done {
            self.name_copy(claim).await?;
        }
        Ok(done)
    }

    async fn deliver(&self, claim: &Claim) -> Result<Outcome, Error> {
        match self.take_up(claim).await? {
            None | Some(Outcome::Done) => {}
            Some(other) => return Ok(other),
        }
        let (link, divergence) = match self.decided(&claim.link.id).await? {
            Some(found) => found,
            None => return Ok(Outcome::Done),
        };
        if divergence.delivered.is_none() {
            let sent = self.send_resolution(claim, &link, &divergence).await?;
            if sent != Outcome::Done {
                return Ok(sent);
            }
        }
        self.finish_delivery(claim).await
    }

    /// The link and what a person decided about it, if nothing else is in the way. An edit of the
    /// copy can have come since the job was queued: then it is queued again after that decision.
    async fn decided(&self, link: &str) -> Result<Option<(Link, Divergence)>, Error> {
        let mut db = self.pool.acquire().await?;
        let link = store::load_link(&mut db, link).await?;
        let Some(divergence) = link.divergence.clone() else {
            return Ok(None);
        };
        let delivered = divergence.delivered.is_some();
        let clear = store::only_diverged(&mut db, &link.id, delivered).await?
            && !store::copy_undecided(&mut db, &link.id).await?;
        let decided = divergence.resolved_by.is_some() || delivered;
        Ok((clear && decided).then_some((link, divergence)))
    }

    async fn send_resolution(
        &self,
        claim: &Claim,
        link: &Link,
        divergence: &Divergence,
    ) -> Result<Outcome, Error> {
        let mut db = self.pool.acquire().await?;
        let refused = barred(self.files.host(), &mut db, link).await?;
        drop(db);
        if let Some(why) = refused {
            self.stop(claim, why).await?;
            return Ok(Outcome::Done);
        }
        if self.now() >= claim.job.deadline {
            let why = "the delivery's deadline passed before sending";
            return Ok(Outcome::Paused(why.into()));
        }
        if link.copy_of.is_some() && !self.settle_access(claim).await? {
            return Ok(Outcome::Done);
        }
        let holder = Holder::new(&link.holder);
        let (head, content) = self.local(&holder, link).await?;
        if content == divergence.side.content {
            return self.already_there(claim, divergence, head).await;
        }
        self.send_when_settled(claim).await
    }

    /// The person chose what Drive has. A fresh read has to show it as the head,
    /// and then there is nothing to send.
    async fn already_there(
        &self,
        claim: &Claim,
        divergence: &Divergence,
        aulora: i64,
    ) -> Result<Outcome, Error> {
        let budget = claim.budget(Phase::Job);
        let side = &divergence.side;
        let read = self.read_head(&claim.link, budget, Source::HeadRead, None);
        let (head, recorded) = read.await?;
        let current = self.order_of(&claim.link, &head, recorded.seq).await? == Order::Current;
        if !current || head.revision != side.drive_revision || head.md5 != side.content.md5 {
            return self.look_again(claim).await;
        }
        let pair = Pair {
            revision: aulora,
            ..side.clone()
        };
        let mut db = self.begin().await?;
        let (file, holder) = (&claim.link.file, held_for(divergence.id));
        aulora_files::hold_in(&mut db, file, aulora, Hold::PendingDelivery, &holder).await?;
        let link = store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        let same = link.divergence.as_ref().is_some_and(|d| {
            d.id == divergence.id
                && d.resolved_by.is_some()
                && d.side.drive_revision == side.drive_revision
        });
        let (drive, md5) = (&side.drive_revision, &side.content.md5);
        if !same || store::head_moved(&mut db, &link.id, head.version, drive, md5).await? {
            db.rollback().await?;
            return self.look_again(claim).await;
        }
        store::set_delivered(&mut db, divergence.id, &pair, head.version).await?;
        self.commit(db, "record the delivery").await?;
        Ok(Outcome::Done)
    }

    /// Drive moved since the review: a pull says how, and it is a new decision.
    async fn look_again(&self, claim: &Claim) -> Result<Outcome, Error> {
        let (mut db, link) = self.fenced(claim).await?;
        self.queue_pull(&mut db, &link.id).await?;
        self.commit(db, "queue the pull").await?;
        Ok(Outcome::Again(self.now() + 2000))
    }

    /// With the resolution proven on Drive: the pair, the divergence and the copy's end together.
    async fn finish_delivery(&self, claim: &Claim) -> Result<Outcome, Error> {
        let Some((link, divergence)) = self.decided(&claim.link.id).await? else {
            return Ok(Outcome::Done);
        };
        let Some((pair, version)) = &divergence.delivered else {
            return Ok(Outcome::Done);
        };
        let mut db = self.pool.acquire().await?;
        let copy = store::find_copy(self.files.host(), &mut db, &link.id).await?;
        drop(db);
        let copy = copy.filter(|c| c.created && link.copy_of.is_none());
        let made = copy.is_some();
        let copy = copy.and_then(|c| c.link);
        self.probe("end the delivery").await;
        let mut db = self.begin().await?;
        // The file's head, then the links by ID.
        let holder = held_for(divergence.id);
        let held = Hold::PendingDelivery;
        aulora_files::release_in(&mut db, &link.file, held, &holder).await?;
        store::lock_links(&mut db, &link.id, copy.as_deref()).await?;
        let now = store::lock_link(&mut db, &link.id, claim.generation).await?;
        let same = |d: &Divergence| d.id == divergence.id && d.delivered.is_some();
        if !now.divergence.as_ref().is_some_and(same) {
            db.rollback().await?;
            return Err(Error::Stale);
        }
        // A pull of the copy commits under its link's lock, so from here on none is missed.
        if store::copy_undecided(&mut db, &link.id).await? {
            db.rollback().await?;
            return Ok(Outcome::Done);
        }
        let at = self.now();
        move_pair(&mut db, &now, pair, *version).await?;
        store::close_divergence(&mut db, &now, divergence.id, at).await?;
        if let Some(copy) = &copy {
            store::halt(&mut db, copy, LinkState::Stopped, COPY_DONE, at).await?;
        }
        if made {
            store::name_later(&mut db, &link.id, Some(at)).await?;
        }
        store::account(&mut db, &now.id, at).await?;
        // Drive may have moved on from it since.
        self.queue_pull(&mut db, &now.id).await?;
        self.commit(db, "finish the delivery").await?;
        Ok(Outcome::Done)
    }

    /// Whoever sees the copy in Drive reads in its name that nothing is left to decide. So it gets
    /// that name only once that is so, and a name that Drive refuses for now holds nothing up.
    async fn name_copy(&self, claim: &Claim) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let link = store::load_link(&mut db, &claim.link.id).await?;
        let due = store::is_unnamed(&mut db, &link.id).await?;
        let copy = store::find_copy(self.files.host(), &mut db, &link.id).await?;
        drop(db);
        let Some(copy) = copy.filter(|_| due) else {
            return Ok(());
        };
        let next = match link.divergence {
            // Another conflict has begun, and takes the copy up under its first name.
            Some(_) => None,
            None => {
                let name = resolved_name(&copy.name);
                match self.call_copy(claim, &copy.drive_file, &name).await {
                    Ok(()) => None,
                    Err(Error::Drive(_)) => Some(self.now() + NOT_NOW_MS),
                    Err(error) => return Err(error),
                }
            }
        };
        let (mut db, link) = self.fenced(claim).await?;
        store::name_later(&mut db, &link.id, next).await?;
        self.commit(db, "name the copy").await
    }

    /// Give the copy a name that says how things stand. It is kept either way: one
    /// that is gone, or that Drive will not rename, keeps nothing up.
    pub(crate) async fn call_copy(
        &self,
        claim: &Claim,
        file: &str,
        name: &str,
    ) -> Result<(), Error> {
        let call = crate::Call {
            shared_drive: None,
            ..request(&claim.link)
        };
        let named = self
            .call(claim.budget(Phase::Job), point!("rename"), || {
                self.drive.rename(&call, file, false, name)
            })
            .await;
        match named {
            Ok(()) => Ok(()),
            Err(Error::Drive(DriveError::NotFound | DriveError::Denied)) => Ok(()),
            Err(Error::Drive(DriveError::Refused(_))) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

pub(super) fn held_for(divergence: i64) -> String {
    format!("delivery:{divergence}")
}

/// `Plan (Aulora conflict).docx` becomes `Plan (Aulora conflict, resolved).docx`.
fn resolved_name(name: &str) -> String {
    match name.rsplit_once(").") {
        Some((stem, extension)) => format!("{stem}, resolved).{extension}"),
        None => format!("{name} (resolved)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resolved_copy_keeps_its_type() {
        let name = "Plan (Aulora conflict).docx";
        assert_eq!(resolved_name(name), "Plan (Aulora conflict, resolved).docx");
        assert_eq!(resolved_name("Plan"), "Plan (resolved)");
    }
}
