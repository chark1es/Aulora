//! The fence before every request on a session (R0), and the final chunk with
//! its in-window head reads (R13, R24).

use super::super::{
    Engine, Planted,
    call::{context, point, request},
    worker::{Claim, Outcome},
};
use super::prepare::Stop;
use crate::{
    Chunk, Drive, DriveError, Error, Head, Reply, SessionUri, UploadReply,
    rules::{
        LEASE_MS, PUSH_DEADLINE_MS, WINDOW_MS, send_timeout,
        session::{self, Fence, Request, Verdict},
    },
    store::{self, Link, Mark, Obs, Passed, PushPhase, Source},
};
use aulora_files::ObjectStore;
use sqlx::PgConnection;
use std::{ops::Range, sync::atomic::Ordering::SeqCst};

/// The final chunk that is about to leave.
pub(super) struct Final<'a> {
    pub session: &'a str,
    pub uri: &'a SessionUri,
    pub bytes: &'a [u8],
    pub offset: u64,
}

/// What came of a final chunk.
pub(super) enum Sent {
    Answered(Reply<UploadReply>),
    /// Something was recorded that forbids it. Nothing left.
    Refused(Stop),
    /// More than R24's window went by since the pre-check, here or in the adapter. Nothing left.
    TooLate,
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Reread the claim and the session: send only with a current generation, a
    /// lease covering the request and its margin, and a state that allows it.
    async fn fence(
        &self,
        db: &mut PgConnection,
        claim: &Claim,
        session: &str,
        timeout_ms: i64,
        request: Request,
    ) -> Result<Link, Error> {
        let link = store::lock_link(db, &claim.link.id, claim.generation).await?;
        let row = store::load_session(db, session).await?;
        let mut fence = Fence {
            my_generation: claim.generation,
            current_generation: link.generation,
            lease_until: link.lease_until,
            now: self.now(),
            timeout_ms,
            state: row.state,
            completion_known: row.completion_known,
        };
        if session::fence(&fence, request) == Verdict::Renew {
            fence.lease_until = fence.now + LEASE_MS;
            sqlx::query("UPDATE drive_links SET lease_until=$2 WHERE id=$1")
                .bind(&link.id)
                .bind(fence.lease_until)
                .execute(db)
                .await?;
        }
        match session::fence(&fence, request) {
            Verdict::Send => Ok(link),
            Verdict::Stale | Verdict::Renew => Err(Error::Stale),
            Verdict::Forbidden => Err(Error::Invalid("the session allows no such request")),
        }
    }

    /// Fence a payload send and record its start before it is made, or say why
    /// nothing may go to Drive and record nothing. `window` is the pre-check a
    /// final chunk goes out against: the ledger must know of no other head at
    /// its version or later (R23).
    pub(super) async fn fence_payload(
        &self,
        claim: &Claim,
        operation: &str,
        bytes: Range<u64>,
        window: Option<Passed>,
    ) -> Result<Result<(), Stop>, Error> {
        let timeout_ms = send_timeout(bytes.end - bytes.start);
        let mut db = self.begin().await?;
        // Under the link's lock from here, so whatever another worker has
        // recorded by now is seen: a halt, a new revision, another head.
        let link = store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        let push = store::load_push(&mut db, operation).await?;
        let session = push.session.as_deref();
        let session = session.ok_or(Error::Invalid("no session"))?;
        self.fence(&mut db, claim, session, timeout_ms, Request::Payload)
            .await?;
        let unchecked = self.planted(Planted::ResumeUnchecked) && push.phase == PushPhase::Sending;
        if self.ordered() && !unchecked {
            let mut clear = self.clear(&mut db, &link.id, &push).await?;
            if let Some(passed) = window.filter(|_| clear.is_ok()) {
                let (base, md5) = (&push.base_revision, &push.base_md5);
                if store::head_moved(&mut db, &link.id, passed.version, base, md5).await? {
                    clear = Err(Stop::Changed);
                }
            }
            if clear.is_err() {
                db.rollback().await?;
                self.probe("refused the send").await;
                return Ok(clear);
            }
        }
        let now = self.now();
        store::record_payload(&mut db, session, now, now + timeout_ms, bytes).await?;
        if let Some(passed) = window {
            let seq = store::last_seq(&mut db, &link.id).await?;
            if push.phase == PushPhase::Preparing {
                // Only the first send's floor: a resume must not raise it.
                store::mark_session(&mut db, session, Mark::Floor(seq)).await?;
            }
            let deadline = passed.at + PUSH_DEADLINE_MS;
            store::mark_sending(&mut db, operation, seq, deadline).await?;
            store::record_sent(&mut db, operation, passed.seq, now, seq).await?;
        }
        self.commit(db, "record a payload send").await?;
        Ok(Ok(()))
    }

    /// Fence a status query and note when it was made. False if the grant was
    /// disconnected: its credential is not used again.
    pub(crate) async fn fence_status(&self, claim: &Claim, session: &str) -> Result<bool, Error> {
        let mut db = self.begin().await?;
        let timeout = crate::rules::REQUEST_MS;
        let link = self
            .fence(&mut db, claim, session, timeout, Request::Status)
            .await?;
        if link.cut_off {
            db.rollback().await?;
            return Ok(false);
        }
        store::mark_session(&mut db, session, Mark::Status(self.now())).await?;
        self.commit(db, "record a status query").await?;
        Ok(true)
    }

    /// Send the last chunk right after its pre-check, reading the head about
    /// once a second while it is in flight.
    pub(super) async fn send_final(
        &self,
        claim: &Claim,
        operation: &str,
        last: &Final<'_>,
        passed: Passed,
    ) -> Result<Sent, Error> {
        let link = &claim.link;
        let total = last.bytes.len() as u64;
        let timeout = send_timeout(total - last.offset);
        let fenced = self.fence_payload(claim, operation, last.offset..total, Some(passed));
        if let Err(why) = fenced.await? {
            return Ok(Sent::Refused(why));
        }
        let gone = self.now() - passed.at;
        if gone > WINDOW_MS {
            return self.too_late(claim, operation).await;
        }
        let call = context(link, timeout);
        let chunk = Chunk {
            offset: last.offset,
            total,
            bytes: &last.bytes[last.offset as usize..],
            // The adapter has waits of its own.
            leave_ms: Some(WINDOW_MS - gone),
        };
        let send = self.once(
            point!("final chunk"),
            self.drive.send_chunk(&call, last.session, last.uri, chunk),
        );
        let mut send = std::pin::pin!(send);
        // Only the wait and the provider read can be cancelled by the reply:
        // dropping a transaction part way would leave its connection unusable.
        let reply = loop {
            tokio::select! {
                biased;
                reply = &mut send => break reply,
                read = self.read_in_window(link) => if let Some(head) = read {
                    let seen = [Obs::head(&head)];
                    self.record(link, Source::InWindow, Some(operation), &seen).await?;
                },
            }
        };
        if matches!(reply, Err(DriveError::Unsent)) {
            return self.too_late(claim, operation).await;
        }
        // A lost answer has no time, and neither has a chunk of which Drive holds a part.
        if matches!(reply, Ok(UploadReply::Done(_))) {
            let mut db = self.pool.acquire().await?;
            store::record_answered(&mut db, operation, self.now()).await?;
        }
        Ok(Sent::Answered(reply))
    }

    /// Only this worker could have sent it, and it did not.
    async fn too_late(&self, claim: &Claim, operation: &str) -> Result<Sent, Error> {
        let (mut db, _) = self.fenced(claim).await?;
        store::mark_unsent(&mut db, operation).await?;
        self.commit(db, "take back an unsent chunk").await?;
        Ok(Sent::TooLate)
    }

    /// One best-effort read, a second after the last. It draws no retry and is
    /// skipped while Drive asks to slow down.
    async fn read_in_window(&self, link: &Link) -> Option<Head> {
        self.time.sleep(1000).await;
        if self.now() < self.limited_until.load(SeqCst) {
            return None;
        }
        let call = request(link);
        let read = self.drive.head(&call, &link.drive_file, link.shared());
        let head = self.once(point!("in-window head"), read).await.ok()?;
        (head.id == link.drive_file).then_some(head)
    }

    /// Pre-check and send, again if the window passed (R24).
    pub(super) async fn finish_push(
        &self,
        claim: &Claim,
        operation: &str,
        uri: &SessionUri,
        bytes: &[u8],
        offset: u64,
    ) -> Result<Outcome, Error> {
        for _ in 0..3 {
            let mut db = self.pool.acquire().await?;
            let push = store::load_push(&mut db, operation).await?;
            drop(db);
            let session = push.session.clone().ok_or(Error::Invalid("no session"))?;
            let passed = match self.precheck(claim, &push).await? {
                Ok(passed) => passed,
                Err(why) => return self.not_sent(claim, operation, why).await,
            };
            let last = Final {
                session: &session,
                uri,
                bytes,
                offset,
            };
            match self.send_final(claim, operation, &last, passed).await? {
                Sent::Answered(reply) => return self.settle(claim, operation, reply).await,
                Sent::Refused(why) => return self.not_sent(claim, operation, why).await,
                Sent::TooLate => {}
            }
        }
        let why = Stop::Pause("the pre-check window kept passing");
        self.not_sent(claim, operation, why).await
    }
}
