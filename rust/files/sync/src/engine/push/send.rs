//! The fence before every request on a session (R0), and the final chunk with
//! its in-window head reads (R13, R24).

use super::super::{
    Engine,
    call::{context, point, request},
    worker::{Claim, Outcome},
};
use super::{precheck::Passed, prepare::Stop};
use crate::{
    Chunk, Drive, Error, Head, Reply, SessionUri, UploadReply,
    rules::{
        LEASE_MS, PUSH_DEADLINE_MS, WINDOW_MS, send_timeout,
        session::{self, Fence, Request, Verdict},
    },
    store::{self, Link, Mark, Obs, Source},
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
    ) -> Result<(), Error> {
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
            Verdict::Send => Ok(()),
            Verdict::Stale | Verdict::Renew => Err(Error::Stale),
            Verdict::Forbidden => Err(Error::Invalid("the session allows no such request")),
        }
    }

    /// Fence a payload send and record its start before it is made. `window`
    /// also records the pre-check the final chunk goes out against.
    pub(super) async fn fence_payload(
        &self,
        claim: &Claim,
        session: &str,
        bytes: Range<u64>,
        window: Option<(&str, Passed)>,
    ) -> Result<(), Error> {
        let timeout_ms = send_timeout(bytes.end - bytes.start);
        let mut db = self.begin().await?;
        self.fence(&mut db, claim, session, timeout_ms, Request::Payload)
            .await?;
        let now = self.now();
        store::record_payload(&mut db, session, now, now + timeout_ms, bytes).await?;
        if let Some((operation, passed)) = window {
            let deadline = passed.at + PUSH_DEADLINE_MS;
            store::mark_sending(&mut db, operation, passed.seq, deadline).await?;
            store::mark_session(&mut db, session, Mark::Floor(passed.seq)).await?;
            store::record_sent(&mut db, operation, passed.seq, now).await?;
        }
        self.commit(db, "record a payload send").await
    }

    /// Fence a status query and note when it was made.
    pub(crate) async fn fence_status(&self, claim: &Claim, session: &str) -> Result<(), Error> {
        let mut db = self.begin().await?;
        let timeout = crate::rules::REQUEST_MS;
        self.fence(&mut db, claim, session, timeout, Request::Status)
            .await?;
        store::mark_session(&mut db, session, Mark::Status(self.now())).await?;
        self.commit(db, "record a status query").await
    }

    /// Send the last chunk right after its pre-check, reading the head about
    /// once a second while it is in flight. Nothing, if the window passed.
    pub(super) async fn send_final(
        &self,
        claim: &Claim,
        operation: &str,
        last: &Final<'_>,
        passed: Passed,
    ) -> Result<Option<Reply<UploadReply>>, Error> {
        let link = &claim.link;
        let total = last.bytes.len() as u64;
        let timeout = send_timeout(total - last.offset);
        let window = Some((operation, passed));
        self.fence_payload(claim, last.session, last.offset..total, window)
            .await?;
        if self.now() - passed.at > WINDOW_MS {
            return Ok(None);
        }
        let call = context(link, timeout);
        let chunk = Chunk {
            offset: last.offset,
            total,
            bytes: &last.bytes[last.offset as usize..],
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
        let mut db = self.pool.acquire().await?;
        store::record_answered(&mut db, operation, self.now()).await?;
        Ok(Some(reply))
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
            if let Some(reply) = self.send_final(claim, operation, &last, passed).await? {
                return self.settle(claim, operation, reply).await;
            }
        }
        let why = Stop::Pause("the pre-check window kept passing");
        self.not_sent(claim, operation, why).await
    }
}
