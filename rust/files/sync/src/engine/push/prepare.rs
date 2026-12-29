//! Step 1: drain, journal the intent, open a session on the same file ID, send
//! all but the last chunk and take the baseline snapshot.

use super::super::{
    Engine,
    access::lost,
    call::{context, point, request},
    drain::Log,
    observe::About,
    worker::{Claim, Outcome},
};
use crate::{
    Chunk, Drive, DriveError, Error, SessionUri, UploadReply,
    rules::{SNAPSHOT_ATTEMPTS, budget::Phase, send_timeout},
    store::{self, NewPush, NewSession, Push, Source},
};
use aulora_files::{Binding, Holder, ObjectStore};

/// Why the final chunk never left.
pub(crate) enum Stop {
    /// Drive's head is no longer P: pull and reclassify.
    Changed,
    Pause(&'static str),
    /// The link cannot go on.
    Halt(&'static str),
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Steps 1 to 3 of one push, from a head that is still P.
    pub(crate) async fn send_push(&self, claim: &Claim) -> Result<Outcome, Error> {
        let link = &claim.link;
        let budget = claim.budget(Phase::Before);
        if let Some(why) = self.refusal(link, budget, true).await? {
            self.stop(claim, why).await?;
            return Ok(Outcome::Done);
        }
        self.drain(&Log::of(link), budget).await?;
        let (head, _) = self.read_head(link, budget, Source::HeadRead, None).await?;
        let (base, _) = link.against();
        let moved = head.revision != base.drive_revision || head.md5 != base.content.md5;
        // What nothing accounts for may be an edit this push would go over.
        if moved || self.unsettled(claim).await? {
            return self.drive_changed(claim).await;
        }
        let holder = Holder::new(&link.holder);
        let queued = self.files.head_for(&holder, &link.file).await?;
        if queued.id == base.revision {
            return Ok(Outcome::Done);
        }
        let bytes = self.queued_bytes(claim, queued.id).await?;
        let push = self.journal(claim, queued.id, &bytes).await?;
        match self.upload_and_check(claim, &push, &bytes).await {
            Err(Error::Drive(error)) => {
                self.abandon_current(claim, &push.operation).await?;
                match lost(error) {
                    // The job's caller stops the link.
                    Some(_) => Err(error.into()),
                    None => Ok(Outcome::Paused(format!("Drive before the commit: {error}"))),
                }
            }
            done => done,
        }
    }

    /// Pull and reclassify. The job stays, under its own deadline, so that a
    /// file that never holds still cannot keep making new ones.
    pub(super) async fn drive_changed(&self, claim: &Claim) -> Result<Outcome, Error> {
        let (mut db, link) = self.fenced(claim).await?;
        self.queue_pull(&mut db, &link.id).await?;
        sqlx::query("UPDATE drive_jobs SET operation=NULL WHERE id=$1")
            .bind(claim.job.id)
            .execute(&mut *db)
            .await?;
        self.commit(db, "queue the pull").await?;
        Ok(Outcome::Again(self.now() + 2000))
    }

    /// Whether a revision was seen that nothing accounts for and no pull has
    /// looked at.
    pub(super) async fn unsettled(&self, claim: &Claim) -> Result<bool, Error> {
        let mut db = self.pool.acquire().await?;
        store::unsettled(&mut db, &claim.link.id).await
    }

    async fn abandon_current(&self, claim: &Claim, operation: &str) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let push = store::load_push(&mut db, operation).await?;
        drop(db);
        self.abandon(claim, &push).await
    }

    /// Journal intent before sending: what is queued, against which P.
    async fn journal(&self, claim: &Claim, queued: i64, bytes: &[u8]) -> Result<Push, Error> {
        let link = &claim.link;
        let (base, base_version) = link.against();
        let operation = self.id();
        let md5 = self.drive.of(bytes);
        let mut db = self.begin().await?;
        // Held for this operation until it commits, or its session's watch ends.
        let hold = aulora_files::Hold::PendingDelivery;
        aulora_files::hold_in(&mut db, &link.file, queued, hold, &operation).await?;
        store::lock_link(&mut db, &link.id, claim.generation).await?;
        let push = NewPush {
            operation: &operation,
            link: &link.id,
            queued_revision: queued,
            queued_md5: &md5,
            queued_size: bytes.len() as u64,
            base_revision: &base.drive_revision,
            base_md5: &base.content.md5,
            base_version,
            base: base.revision,
            deadline: claim.job.deadline,
            delivers: link.divergence.as_ref().map(|d| d.id),
        };
        store::insert_push(&mut db, push).await?;
        store::set_operation(&mut db, claim.job.id, &operation).await?;
        let push = store::load_push(&mut db, &operation).await?;
        self.commit(db, "journal the push").await?;
        Ok(push)
    }

    async fn upload_and_check(
        &self,
        claim: &Claim,
        push: &Push,
        bytes: &[u8],
    ) -> Result<Outcome, Error> {
        let session = self.open_session(claim, push).await?;
        let mut db = self.pool.acquire().await?;
        let uri = self.uri(&store::load_session(&mut db, &session).await?)?;
        drop(db);
        let start = self.final_start(push.queued_size);
        if let Err(why) = self
            .send_prefix(claim, (&push.operation, &session), &uri, bytes, 0, start)
            .await?
        {
            return self.not_sent(claim, &push.operation, why).await;
        }
        if let Err(why) = self.baseline(claim, push).await? {
            return self.not_sent(claim, &push.operation, why).await;
        }
        self.finish_push(claim, &push.operation, &uri, bytes, start)
            .await
    }

    pub(super) async fn not_sent(
        &self,
        claim: &Claim,
        operation: &str,
        why: Stop,
    ) -> Result<Outcome, Error> {
        self.abandon_current(claim, operation).await?;
        match why {
            Stop::Changed => self.drive_changed(claim).await,
            Stop::Pause(why) => Ok(Outcome::Paused(why.into())),
            Stop::Halt(why) => {
                self.stop(claim, why).await?;
                Ok(Outcome::Done)
            }
        }
    }

    /// A resumable `files.update` session, its URI journalled encrypted.
    async fn open_session(&self, claim: &Claim, push: &Push) -> Result<String, Error> {
        let link = &claim.link;
        let call = request(link);
        let uri = self
            .call(claim.budget(Phase::Before), point!("start upload"), || {
                self.drive
                    .start_upload(&call, &link.drive_file, link.shared(), push.queued_size)
            })
            .await?;
        let id = self.id();
        let binding = Binding {
            key: &id,
            file: &link.id,
            digest: push.queued_md5.as_bytes(),
        };
        let sealed = aulora_files::seal(&*self.keys, &binding, uri.0.as_bytes())?.0;
        let (mut db, _) = self.fenced(claim).await?;
        let new = NewSession {
            id: &id,
            link: &link.id,
            operation: &push.operation,
            uri: &sealed,
            md5: &push.queued_md5,
            size: push.queued_size,
            at: self.now(),
        };
        store::insert_session(&mut db, new).await?;
        self.commit(db, "journal the session").await?;
        Ok(id)
    }

    pub(in crate::engine) fn uri(&self, session: &store::Session) -> Result<SessionUri, Error> {
        let binding = Binding {
            key: &session.id,
            file: &session.link,
            digest: session.md5.as_bytes(),
        };
        let (plain, _) = aulora_files::open(&*self.keys, &binding, &session.uri)?;
        String::from_utf8(plain)
            .map(SessionUri)
            .map_err(|_| Error::Invalid("the session URI is unreadable"))
    }

    /// Where the final chunk begins.
    pub(super) fn final_start(&self, size: u64) -> u64 {
        size.saturating_sub(1) / self.chunk * self.chunk
    }

    /// Every chunk before the last. A failure here ends this session: nothing
    /// can have committed, and the push may be made again.
    pub(super) async fn send_prefix(
        &self,
        claim: &Claim,
        (operation, session): (&str, &str),
        uri: &SessionUri,
        bytes: &[u8],
        mut offset: u64,
        end: u64,
    ) -> Result<Result<(), Stop>, Error> {
        let link = &claim.link;
        while offset < end {
            let next = end.min(offset + self.chunk);
            let timeout = send_timeout(next - offset);
            let fenced = self.fence_payload(claim, operation, offset..next, None);
            if let Err(why) = fenced.await? {
                return Ok(Err(why));
            }
            let call = context(link, timeout);
            let chunk = Chunk {
                offset,
                total: bytes.len() as u64,
                bytes: &bytes[offset as usize..next as usize],
                leave_ms: None,
            };
            let request = self.drive.send_chunk(&call, session, uri, chunk);
            match self.once(point!("send chunk"), request).await {
                Ok(UploadReply::Incomplete { received }) if received > offset => offset = received,
                Ok(_) => return Ok(Err(Stop::Pause("a chunk was not acknowledged"))),
                Err(DriveError::Denied) => return Ok(Err(Stop::Halt("access was lost"))),
                Err(_) => return Ok(Err(Stop::Pause("a chunk failed before the final one"))),
            }
        }
        Ok(Ok(()))
    }

    /// S_b: a stable snapshot with head P and nothing unexplained in it, or no
    /// final chunk (R10, I13).
    async fn baseline(&self, claim: &Claim, push: &Push) -> Result<Result<(), Stop>, Error> {
        for _ in 0..SNAPSHOT_ATTEMPTS {
            let budget = claim.budget(Phase::Before);
            let about = About {
                operation: Some(&push.operation),
                committed: false,
            };
            let found = self.snapshot(&claim.link, budget, about).await?;
            // The listing may run ahead of both head reads.
            if self.unsettled(claim).await? {
                return Ok(Err(Stop::Changed));
            }
            if found.stable {
                let base = found.head.revision == push.base_revision;
                return Ok(if base { Ok(()) } else { Err(Stop::Changed) });
            }
            if self.now() >= claim.job.deadline {
                break;
            }
        }
        Ok(Err(Stop::Pause(
            "no stable baseline: the file kept changing",
        )))
    }
}
