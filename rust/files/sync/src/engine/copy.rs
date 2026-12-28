//! The one conflicted copy: Aulora's branch as a file of its own in Drive, so that
//! whoever works there sees both. It is made private to the holder and becomes a
//! link of its own, with its own pair, ledger and pushes.

use super::{
    Engine, Planted,
    access::unusable,
    call::{context, point, request},
    link::{NewLink, Original},
    worker::{Claim, Outcome},
};
use crate::{
    Call, Chunk, Drive, DriveError, Error, NewFile, SessionUri, UploadReply,
    rules::{MAX_CHUNK, budget::Phase, pull::Content, send_timeout},
    store::{self, COPY_ACCESS, COPY_DONE, Copy, Link, LinkState},
};
use aulora_files::{Holder, ObjectStore};

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Whatever the original's drive, the copy is in the holder's own.
    fn copy_call(&self, link: &Link, timeout_ms: i64) -> Call {
        let call = Call {
            shared_drive: None,
            ..context(link, timeout_ms)
        };
        match self.planted(Planted::BorrowedGrant) {
            true => Call {
                grant: format!("{}-borrowed", call.grant),
                ..call
            },
            false => call,
        }
    }

    /// Also after a job that paused and was asked to try again, or a resume.
    pub(crate) async fn schedule_copies(&self) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        for link in store::to_copy(&mut db).await? {
            super::pull::queue_copy(&mut db, &link, self.now()).await?;
        }
        Ok(())
    }

    pub(crate) async fn run_copy(&self, claim: &Claim) -> Result<Outcome, Error> {
        let mut db = self.pool.acquire().await?;
        let link = store::load_link(&mut db, &claim.link.id).await?;
        let refused = unusable(self.files.host(), &mut db, &link).await?;
        let copy = store::find_copy(self.files.host(), &mut db, &link.id).await?;
        drop(db);
        // Once somebody has decided, a copy is no more use.
        let open = link.divergence.as_ref();
        let open = open.is_some_and(|d| d.delivered.is_none() && d.resolved_by.is_none());
        if !open || link.copy_of.is_some() {
            return Ok(Outcome::Done);
        }
        if let Some(why) = refused {
            self.stop(claim, why).await?;
            return Ok(Outcome::Done);
        }
        if self.now() > claim.job.deadline {
            return Ok(Outcome::Paused(
                "the conflicted copy could not be made".into(),
            ));
        }
        let copy = match copy {
            Some(copy) => copy,
            None => self.journal_new_copy(claim, &link).await?,
        };
        match &copy.link {
            Some(made) => self.take_copy_up(claim, &copy, made).await?,
            None => {
                let bytes = self.make_copy(claim, &link, &copy).await?;
                self.link_copy(claim, &link, &copy, bytes).await?;
            }
        }
        Ok(Outcome::Done)
    }

    /// An ID from Drive, on record before anything is made with it: however often
    /// this is tried, there is one copy.
    async fn journal_new_copy(&self, claim: &Claim, link: &Link) -> Result<Copy, Error> {
        let budget = claim.budget(Phase::Job);
        let call = request(link);
        let found = self
            .call(budget, point!("metadata"), || {
                self.drive.metadata(&call, &link.drive_file, true)
            })
            .await?;
        let call = self.copy_call(link, crate::rules::REQUEST_MS);
        let id = self
            .call(budget, point!("generate an ID"), || {
                self.drive.generate_id(&call)
            })
            .await?;
        let holder = Holder::new(&link.holder);
        let head = self.files.head_for(&holder, &link.file).await?;
        let copy = Copy {
            drive_file: id,
            name: copy_name(&found.name),
            revision: head.id,
            created: false,
            link: None,
        };
        let mut db = self.begin().await?;
        let hold = aulora_files::Hold::PendingDelivery;
        let held = format!("copy:{}", link.id);
        aulora_files::hold_in(&mut db, &link.file, copy.revision, hold, &held).await?;
        store::lock_link(&mut db, &link.id, claim.generation).await?;
        store::journal_copy(self.files.host(), &mut db, &link.id, &copy).await?;
        self.commit(db, "journal the copy").await?;
        Ok(copy)
    }

    /// Make the file unless it is there already. Only Aulora knows the ID, so
    /// whatever has it came from an earlier attempt, with these same bytes.
    async fn make_copy(&self, claim: &Claim, link: &Link, copy: &Copy) -> Result<Vec<u8>, Error> {
        let holder = Holder::new(&link.holder);
        let bytes = self.bytes_of(&holder, &link.file, copy.revision).await?;
        let budget = claim.budget(Phase::Job);
        if self.planted(Planted::ReadUnmadeCopy) && !copy.created {
            let call = self.copy_call(link, crate::rules::REQUEST_MS);
            let _ = self.drive.head(&call, &copy.drive_file, false).await;
        }
        // Known to be there: nothing to ask.
        let mut there = copy.created;
        while !there {
            let call = self.copy_call(link, crate::rules::REQUEST_MS);
            let found = self
                .call(budget, point!("metadata"), || {
                    self.drive.metadata(&call, &copy.drive_file, false)
                })
                .await;
            match found {
                Ok(_) => {
                    there = true;
                    continue;
                }
                Err(Error::Drive(DriveError::NotFound)) => {}
                Err(error) => return Err(error),
            }
            match self.create_whole(claim, link, copy, &bytes).await? {
                Ok(()) | Err(DriveError::Exists) => there = true,
                Err(error) if error.retryable() && self.back_off(budget).await? => {}
                Err(error) => return Err(error.into()),
            }
        }
        let (mut db, _) = self.fenced(claim).await?;
        store::mark_created(&mut db, &link.id, self.now()).await?;
        self.commit(db, "record the copy").await?;
        Ok(bytes)
    }

    /// One attempt at `files.create`. Its session is not kept: the next attempt
    /// asks for the file by its ID instead.
    async fn create_whole(
        &self,
        claim: &Claim,
        link: &Link,
        copy: &Copy,
        bytes: &[u8],
    ) -> Result<Result<(), DriveError>, Error> {
        let file = NewFile {
            id: &copy.drive_file,
            name: &copy.name,
        };
        let call = self.copy_call(link, crate::rules::REQUEST_MS);
        let total = bytes.len() as u64;
        let request = self.drive.start_create(&call, &file, total);
        let uri = match self.once(point!("start create"), request).await {
            Ok(uri) => uri,
            Err(error) => return Ok(Err(error)),
        };
        let mut offset = 0;
        loop {
            // Another worker may have the link by now, or somebody has ended it.
            let (mut db, now) = self.fenced(claim).await?;
            if now.ended {
                db.rollback().await?;
                return Err(Error::Stale);
            }
            self.renew(&mut db, &link.id).await?;
            self.commit(db, "go on with the copy").await?;
            match self.create_chunk(link, copy, &uri, bytes, offset).await {
                Ok(UploadReply::Done(_)) => return Ok(Ok(())),
                Ok(UploadReply::Incomplete { received }) if received > offset => {
                    offset = received;
                }
                Ok(UploadReply::Incomplete { .. }) => return Ok(Err(DriveError::Unreadable)),
                Err(error) => return Ok(Err(error)),
            }
        }
    }

    async fn create_chunk(
        &self,
        link: &Link,
        copy: &Copy,
        uri: &SessionUri,
        bytes: &[u8],
        offset: u64,
    ) -> Result<UploadReply, DriveError> {
        let total = bytes.len() as u64;
        let end = total.min(offset + self.chunk.min(MAX_CHUNK));
        let call = self.copy_call(link, send_timeout(end - offset));
        let chunk = Chunk {
            offset,
            total,
            bytes: &bytes[offset as usize..end as usize],
        };
        // Sessions of a creation have the file's own ID for a name.
        let request = self.drive.send_chunk(&call, &copy.drive_file, uri, chunk);
        self.once(point!("send the copy"), request).await
    }

    /// The copy as a link: its first pair is what it was made with, and nobody but
    /// the holder can see it until access is settled.
    async fn link_copy(
        &self,
        claim: &Claim,
        link: &Link,
        copy: &Copy,
        bytes: Vec<u8>,
    ) -> Result<(), Error> {
        let pick = super::Pick {
            grant: link.grant.clone(),
            drive_file: copy.drive_file.clone(),
            file: link.file.clone(),
            access: Vec::new(),
        };
        let (original, _): (Original, _) = self.original(&pick, &link.reference).await?;
        if original.bytes != bytes {
            // Only the holder could have done that: nobody else can see it yet.
            let why = "the conflicted copy was changed before it was shared";
            let (mut db, _) = self.fenced(claim).await?;
            store::withhold(&mut db, &link.id, why).await?;
            return self.commit(db, "withhold the copy").await;
        }
        let id = self.id();
        let content = Content {
            sha: self.files.digests().content(&bytes),
            md5: self.drive.of(&bytes),
            size: bytes.len() as u64,
        };
        let new = NewLink {
            host: self.files.host(),
            id: &id,
            pick: &pick,
            drive_id: None,
            copy_of: Some(&link.id),
            owner: &link.holder,
            original: &original,
            content,
            at: self.now(),
        };
        let mut db = self.begin().await?;
        let hold = aulora_files::Hold::PendingDelivery;
        let held = format!("copy:{}", link.id);
        aulora_files::release_in(&mut db, &link.file, hold, &held).await?;
        if store::lock_link(&mut db, &link.id, claim.generation)
            .await?
            .ended
        {
            // It stays its holder's alone.
            return db.rollback().await.map_err(Error::from);
        }
        new.insert(&mut db, copy.revision).await?;
        store::set_copy_link(&mut db, &link.id, &id).await?;
        let blocked = LinkState::Blocked;
        store::halt(&mut db, &id, blocked, COPY_ACCESS, self.now()).await?;
        self.commit(db, "link the copy").await
    }

    /// Another conflict on the same file uses the copy there is: it gets its old
    /// name back, and an ordinary push brings it up to date.
    async fn take_copy_up(&self, claim: &Claim, copy: &Copy, made: &str) -> Result<(), Error> {
        self.call_copy(claim, &copy.drive_file, &copy.name).await?;
        let mut db = self.begin().await?;
        store::lock_links(&mut db, &claim.link.id, Some(made)).await?;
        let link = store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        if link.ended {
            return db.rollback().await.map_err(Error::from);
        }
        let now = self.now();
        if store::lift(&mut db, made, COPY_DONE, now).await? {
            store::halt(&mut db, made, LinkState::Blocked, COPY_ACCESS, now).await?;
            store::look_at_copies(&mut db, &[made.to_owned()], now).await?;
            // It may have been edited since.
            self.queue_pull(&mut db, made).await?;
        }
        self.commit(db, "take the copy up again").await
    }
}

/// `Plan.docx` becomes `Plan (Aulora conflict).docx`.
fn copy_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, extension)) => format!("{stem} (Aulora conflict).{extension}"),
        None => format!("{name} (Aulora conflict)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_says_what_it_is_and_keeps_its_type() {
        assert_eq!(copy_name("Q1.plan.docx"), "Q1.plan (Aulora conflict).docx");
        assert_eq!(copy_name("Plan"), "Plan (Aulora conflict)");
    }
}
