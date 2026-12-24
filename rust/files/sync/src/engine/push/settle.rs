//! K0–K14: what each reply to the final chunk or a status query leads to.
//! Never a restart, never a blind resend.

use super::super::{
    Engine, Planted,
    call::{context, point},
    worker::{Claim, Outcome},
};
use super::{commit::Proven, precheck::Passed, prepare::Stop, send::Final};
use crate::{
    CompletedFile, Drive, DriveError, Error, Reply, UploadReply,
    rules::{
        FULL_BYTES_MS, REQUEST_MS, RESUMES,
        budget::Phase,
        session::{self, Event, State},
    },
    store::{self, Gap, LinkState, Mark, NewJob, Obs, Push, PushPhase, Session, Source},
};
use aulora_files::ObjectStore;

/// Where the reconciliation of one push stands.
enum Next {
    /// A reply to the final chunk, or to a status query.
    Reply(Reply<UploadReply>, Via),
    Query,
    /// A 308 lacking bytes (K5).
    Resume(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Via {
    Final,
    Status,
}

/// Either the next step, or how the job ends.
enum Flow {
    Go(Next),
    End(Outcome),
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    async fn current(&self, operation: &str) -> Result<(Push, Session), Error> {
        let mut db = self.pool.acquire().await?;
        let push = store::load_push(&mut db, operation).await?;
        let session = push
            .session
            .as_deref()
            .ok_or(Error::Invalid("no session"))?;
        let session = store::load_session(&mut db, session).await?;
        Ok((push, session))
    }

    /// After a restart: the final chunk may have left, or the reply is stored.
    pub(super) async fn recover(&self, claim: &Claim, push: &Push) -> Result<Outcome, Error> {
        if push.phase == PushPhase::Completed {
            return self.prove(claim, &push.operation).await;
        }
        let (_, session) = self.current(&push.operation).await?;
        if session.state == State::Active {
            self.move_session(claim, &session.id, Event::ReplyLost)
                .await?;
        }
        self.reconcile(claim, &push.operation, Next::Query).await
    }

    pub(super) async fn settle(
        &self,
        claim: &Claim,
        operation: &str,
        reply: Reply<UploadReply>,
    ) -> Result<Outcome, Error> {
        self.reconcile(claim, operation, Next::Reply(reply, Via::Final))
            .await
    }

    async fn reconcile(
        &self,
        claim: &Claim,
        operation: &str,
        mut next: Next,
    ) -> Result<Outcome, Error> {
        loop {
            let (push, session) = self.current(operation).await?;
            let flow = match next {
                Next::Reply(reply, via) => {
                    self.on_reply(claim, &push, &session, reply, via).await?
                }
                Next::Query => self.query(claim, &push, &session).await?,
                Next::Resume(received) => self.resume(claim, &push, &session, received).await?,
            };
            match flow {
                Flow::Go(step) => next = step,
                Flow::End(outcome) => return Ok(outcome),
            }
        }
    }

    async fn move_session(&self, claim: &Claim, id: &str, event: Event) -> Result<(), Error> {
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        store::advance(&mut db, id, event).await?;
        self.commit(db, "move the session").await
    }

    async fn on_reply(
        &self,
        claim: &Claim,
        push: &Push,
        session: &Session,
        reply: Reply<UploadReply>,
        via: Via,
    ) -> Result<Flow, Error> {
        match reply {
            Ok(UploadReply::Done(body)) => {
                let source = match via {
                    Via::Final => Source::UploadResponse,
                    Via::Status => Source::StatusQuery,
                };
                self.completed(claim, push, body.as_ref(), source).await?;
                Ok(Flow::End(self.prove(claim, &push.operation).await?))
            }
            Ok(UploadReply::Incomplete { received }) => {
                self.range(claim, &session.id, received).await?;
                if received >= session.size {
                    return Ok(Flow::End(self.full_bytes(claim, push, &session.id).await?));
                }
                Ok(Flow::Go(Next::Resume(received)))
            }
            // A failed or interrupted final chunk always goes to a status
            // query on the same session (R4, K0).
            Err(_) => {
                if self.planted(Planted::ResendAfterLost) {
                    return Ok(Flow::Go(Next::Resume(0)));
                }
                if self.planted(Planted::AcceptByContent) && self.by_content(claim, push).await? {
                    return Ok(Flow::End(Outcome::Done));
                }
                if session.state == State::Active {
                    self.move_session(claim, &session.id, Event::ReplyLost)
                        .await?;
                }
                Ok(Flow::Go(Next::Query))
            }
        }
    }

    /// The planted bug: whoever wrote these bytes, call them U.
    async fn by_content(&self, claim: &Claim, push: &Push) -> Result<bool, Error> {
        let budget = claim.budget(Phase::After);
        let read = self.read_head(&claim.link, budget, Source::HeadRead, None);
        let (head, _) = read.await?;
        if head.md5 != push.queued_md5 {
            return Ok(false);
        }
        let proven = Proven {
            head: head.revision,
            version: head.version,
            traversals: Vec::new(),
            stable: true,
        };
        self.commit_push(claim, push, proven).await?;
        Ok(true)
    }

    async fn range(&self, claim: &Claim, session: &str, received: u64) -> Result<(), Error> {
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        store::record_range(&mut db, session, received, self.now()).await?;
        self.commit(db, "record the range").await
    }

    /// One fenced status query, and R6 on what it answers.
    async fn query(&self, claim: &Claim, push: &Push, session: &Session) -> Result<Flow, Error> {
        if self.now() > push.deadline {
            let why = "completion unknown: the push deadline passed";
            return self.unknown(claim, push, why).await;
        }
        self.fence_status(claim, &session.id).await?;
        let uri = self.uri(session)?;
        let call = context(&claim.link, REQUEST_MS);
        let request = self
            .drive
            .upload_status(&call, &session.id, &uri, session.size);
        match self.once(point!("status query"), request).await {
            Ok(reply) => Ok(Flow::Go(Next::Reply(Ok(reply), Via::Status))),
            Err(DriveError::NotFound) => self.gone(claim, push, &session.id).await,
            Err(error) if error.retryable() => {
                let mut budget = claim.budget(Phase::After);
                budget.deadline = push.deadline;
                if self.back_off(budget).await? {
                    Ok(Flow::Go(Next::Query))
                } else {
                    let why = "completion unknown: status queries kept failing";
                    self.unknown(claim, push, why).await
                }
            }
            Err(_) => {
                let why = "completion unknown: the status query was refused";
                self.unknown(claim, push, why).await
            }
        }
    }

    async fn unknown(&self, claim: &Claim, push: &Push, why: &str) -> Result<Flow, Error> {
        self.g8(claim, push, why).await?;
        Ok(Flow::End(Outcome::Done))
    }

    /// K7: a 404 reconciles with no gap only after a qualifying 308.
    async fn gone(&self, claim: &Claim, push: &Push, session: &str) -> Result<Flow, Error> {
        let (_, row) = self.current(&push.operation).await?;
        if !session::gone_without_commit(&row.sends, row.size) {
            let why = "completion unknown: the session is gone";
            return self.unknown(claim, push, why).await;
        }
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        store::advance(&mut db, session, Event::Gone).await?;
        store::end_push(&mut db, &push.operation).await?;
        self.commit(db, "reconcile a session that is gone").await?;
        Ok(Flow::End(Outcome::Done))
    }

    /// R5: the same P and m_P, at most twice, from the server's offset.
    async fn resume(
        &self,
        claim: &Claim,
        push: &Push,
        session: &Session,
        received: u64,
    ) -> Result<Flow, Error> {
        if session.resumes >= RESUMES {
            self.drop_session(claim, push, false).await?;
            let why = "the upload did not finish after two resumes";
            return Ok(Flow::End(Outcome::Paused(why.into())));
        }
        let bytes = match self.queued_bytes(claim, push.queued_revision).await {
            Ok(bytes) => bytes,
            Err(Error::Files(aulora_files::Error::Denied)) => {
                let why = Stop::Halt("the grant holder can no longer read the file");
                return Ok(Flow::End(self.not_resumed(claim, push, why).await?));
            }
            Err(error) => return Err(error),
        };
        let uri = self.uri(session)?;
        let start = self.final_start(push.queued_size).max(received);
        let checked = self.resume_check(claim, push, session, &bytes, received);
        let passed = match checked.await {
            Ok(Ok(passed)) => passed,
            Ok(Err(why)) => return Ok(Flow::End(self.not_resumed(claim, push, why).await?)),
            // A fresh check that cannot be made fails like any other (K6).
            Err(Error::Drive(_)) => {
                let why = Stop::Pause("the fresh check before a resume failed");
                return Ok(Flow::End(self.not_resumed(claim, push, why).await?));
            }
            Err(error) => return Err(error),
        };
        let last = Final {
            session: &session.id,
            uri: &uri,
            bytes: &bytes,
            offset: start,
        };
        match self
            .send_final(claim, &push.operation, &last, passed)
            .await?
        {
            Some(reply) => Ok(Flow::Go(Next::Reply(reply, Via::Final))),
            None => Ok(Flow::Go(Next::Query)),
        }
    }

    /// Return the session to `active`, send what precedes the final chunk, and
    /// run a fresh pre-check.
    async fn resume_check(
        &self,
        claim: &Claim,
        push: &Push,
        session: &Session,
        bytes: &[u8],
        received: u64,
    ) -> Result<Result<Passed, Stop>, Error> {
        if let Err(why) = self.precheck(claim, push).await? {
            return Ok(Err(why));
        }
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        if session.state == State::Outstanding {
            store::advance(&mut db, &session.id, Event::Resume).await?;
        }
        store::mark_session(&mut db, &session.id, Mark::Resumed).await?;
        self.commit(db, "resume the session").await?;
        let uri = self.uri(session)?;
        let end = self.final_start(push.queued_size);
        if let Err(why) = self
            .send_prefix(claim, &session.id, &uri, bytes, received.min(end), end)
            .await?
        {
            return Ok(Err(why));
        }
        // The window starts again from a pre-check right before the send.
        self.precheck(claim, push).await
    }

    /// K6 and kin: the session is watched from here, and Drive is pulled.
    async fn not_resumed(&self, claim: &Claim, push: &Push, why: Stop) -> Result<Outcome, Error> {
        self.drop_session(claim, push, true).await?;
        Ok(match why {
            Stop::Changed => self.drive_changed(claim).await?,
            Stop::Pause(why) => Outcome::Paused(why.into()),
            Stop::Halt(why) => {
                self.stop(&claim.link, claim.generation, why).await?;
                Outcome::Done
            }
        })
    }

    async fn drop_session(
        &self,
        claim: &Claim,
        push: &Push,
        fresh_failed: bool,
    ) -> Result<(), Error> {
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        if let Some(session) = &push.session {
            let event = if fresh_failed {
                Event::FreshCheckFailed
            } else {
                Event::Abandoned
            };
            store::advance(&mut db, session, event).await?;
        }
        store::end_push(&mut db, &push.operation).await?;
        self.commit(db, "drop the session").await
    }

    /// K14: never resumed. The push ends and the session has 15 minutes of its
    /// own, during which the next push waits.
    async fn full_bytes(
        &self,
        claim: &Claim,
        push: &Push,
        session: &str,
    ) -> Result<Outcome, Error> {
        let now = self.now();
        let until = now + FULL_BYTES_MS;
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        store::advance(&mut db, session, Event::FullBytes).await?;
        store::mark_session(&mut db, session, Mark::FullUntil(until)).await?;
        let job = NewJob {
            kind: store::JobKind::FullBytes,
            link: &claim.link.id,
            session: Some(session),
            not_before: now,
            deadline: until,
            queued: None,
        };
        store::enqueue(&mut db, job).await?;
        store::end_push(&mut db, &push.operation).await?;
        let notice = "Drive holds every byte but has not committed them";
        store::set_notice(&mut db, &claim.link.id, Some(notice)).await?;
        self.commit(db, "start the full-bytes reconciliation")
            .await?;
        Ok(Outcome::Done)
    }

    /// Persist a 2xx before judging it: a restart judges the same body.
    async fn completed(
        &self,
        claim: &Claim,
        push: &Push,
        body: Option<&CompletedFile>,
        source: Source,
    ) -> Result<(), Error> {
        let mut seq = None;
        if let Some(file) = body.filter(|f| f.id == claim.link.drive_file) {
            let obs = Obs {
                revision: file.revision.clone(),
                md5: Some(file.md5.clone()),
                size: Some(file.size),
                version: Some(file.version),
                modified_time: None,
                keep_forever: None,
                last_user: None,
            };
            let recorded = self
                .record(&claim.link, source, Some(&push.operation), &[obs])
                .await?;
            seq = Some(recorded.seq);
        }
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        store::store_reply(&mut db, &push.operation, body, seq).await?;
        if let Some(session) = &push.session {
            store::mark_session(&mut db, session, Mark::CompletionKnown).await?;
        }
        self.commit(db, "store the completion reply").await
    }

    /// G8: the last committed pair stays, nothing is resent, and it shows.
    pub(super) async fn g8(&self, claim: &Claim, push: &Push, detail: &str) -> Result<(), Error> {
        let at = self.now();
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        let gap = Gap {
            link: &claim.link.id,
            operation: Some(&push.operation),
            reason: "G8",
            detail,
        };
        store::record_gap(&mut db, gap, at).await?;
        if let Some(session) = &push.session {
            let row = store::load_session(&mut db, session).await?;
            let event = if row.completion_known {
                Event::Unattributed
            } else {
                Event::DeadlinePassed
            };
            store::advance(&mut db, session, event).await?;
        }
        let why = format!("G8: {detail}");
        store::halt(&mut db, &claim.link.id, LinkState::Stopped, &why).await?;
        store::end_push(&mut db, &push.operation).await?;
        self.commit(db, "record G8").await
    }
}
