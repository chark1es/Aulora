//! R7: sessions that are still outstanding before another push, the full-bytes
//! reconciliation (K14) and watch retirement.

use super::{
    Engine,
    call::{context, point},
    drain::Log,
    worker::{Claim, Outcome},
};
use crate::{
    CompletedFile, Drive, DriveError, Error, Reply, UploadReply,
    rules::{
        FULL_BYTES_PROBE_MS, MARGIN_MS, REQUEST_MS,
        budget::{self, Phase},
        proof::Bound,
        session::{self, Event, Probe, State},
        watch::{self, Unresolved},
    },
    store::{self, Counter, Gap, LinkState, Mark, NewJob, Obs, Session, Source},
};
use aulora_files::ObjectStore;
use sqlx::PgConnection;

/// What stands between a link and its next push.
pub(crate) enum Settled {
    Clear,
    Wait(i64),
    Stopped,
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// A status query to each outstanding session. `inert` ones get none (L2).
    pub(crate) async fn settle_sessions(&self, claim: &Claim) -> Result<Settled, Error> {
        let mut db = self.pool.acquire().await?;
        let sessions = store::link_sessions(&mut db, &claim.link.id).await?;
        drop(db);
        for session in sessions {
            if session.state != State::Outstanding || session.completion_known {
                continue;
            }
            if let Some(until) = session.full_until {
                return self.wait_for_full_bytes(claim, &session.id, until).await;
            }
            match self.settle_one(claim, &session).await? {
                Settled::Clear => {}
                other => return Ok(other),
            }
        }
        Ok(Settled::Clear)
    }

    /// The next push waits for the full-bytes job, whose deadline bounds it.
    async fn wait_for_full_bytes(
        &self,
        claim: &Claim,
        session: &str,
        until: i64,
    ) -> Result<Settled, Error> {
        let mut db = self.pool.acquire().await?;
        let job = NewJob {
            kind: store::JobKind::FullBytes,
            link: &claim.link.id,
            session: Some(session),
            not_before: self.now(),
            deadline: until,
            queued: None,
        };
        store::enqueue(&mut db, job).await?;
        let deadline = until + crate::rules::PUSH_DEADLINE_MS;
        store::set_deadline(&mut db, claim.job.id, deadline).await?;
        let next = (self.now() + FULL_BYTES_PROBE_MS).min(until + 1);
        Ok(Settled::Wait(next))
    }

    /// One status query on a session, with its fence.
    async fn ask(&self, claim: &Claim, session: &Session) -> Result<Reply<UploadReply>, Error> {
        self.fence_status(claim, &session.id).await?;
        let uri = self.uri(session)?;
        let call = context(&claim.link, REQUEST_MS);
        let request = self
            .drive
            .upload_status(&call, &session.id, &uri, session.size);
        Ok(self.once(point!("status query"), request).await)
    }

    async fn settle_one(&self, claim: &Claim, session: &Session) -> Result<Settled, Error> {
        loop {
            match self.ask(claim, session).await? {
                Ok(UploadReply::Done(body)) => {
                    self.late_completion(claim, session, body.as_ref()).await?;
                    return Ok(Settled::Stopped);
                }
                Ok(UploadReply::Incomplete { received }) => {
                    return self.probed(claim, session, received).await;
                }
                Err(DriveError::NotFound) => return self.expired(claim, session).await,
                Err(error) if error.retryable() => {
                    let budget = super::call::Budget {
                        job: claim.job.id,
                        counter: Counter::Probe,
                        deadline: claim.job.deadline,
                    };
                    if !self.back_off(budget).await? {
                        let why = "pre-push status queries kept failing";
                        return self.lost(claim, session, why).await;
                    }
                }
                Err(_) => {
                    let why = "a pre-push status query was refused";
                    return self.lost(claim, session, why).await;
                }
            }
        }
    }

    async fn lost(&self, claim: &Claim, session: &Session, why: &str) -> Result<Settled, Error> {
        self.session_g8(claim, session, &format!("completion unknown: {why}"))
            .await?;
        Ok(Settled::Stopped)
    }

    /// K7 for a session no push owns any more.
    async fn expired(&self, claim: &Claim, session: &Session) -> Result<Settled, Error> {
        if !session::gone_without_commit(&session.sends, session.size) {
            return self.lost(claim, session, "the session is gone").await;
        }
        self.step_session(claim, &session.id, Event::Gone).await?;
        Ok(Settled::Clear)
    }

    async fn step_session(&self, claim: &Claim, id: &str, event: Event) -> Result<(), Error> {
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        store::advance(&mut db, id, event).await?;
        self.commit(db, "move the session").await
    }

    /// A 308 before another push: full, in flight, or inert.
    async fn probed(
        &self,
        claim: &Claim,
        session: &Session,
        received: u64,
    ) -> Result<Settled, Error> {
        let now = self.now();
        let probe = session::probe(&session.sends, received, session.size, now);
        let until = now + crate::rules::FULL_BYTES_MS;
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        store::record_range(&mut db, &session.id, received, now).await?;
        if probe == Probe::FullBytes {
            store::mark_session(&mut db, &session.id, Mark::FullUntil(until)).await?;
        }
        self.commit(db, "record the range").await?;
        match probe {
            Probe::FullBytes => self.wait_for_full_bytes(claim, &session.id, until).await,
            Probe::Wait => {
                let flight = session.sends.payload_until.map_or(0, |u| u + MARGIN_MS);
                Ok(Settled::Wait(flight.max(session.sends.prior_lease_until)))
            }
            Probe::Inert => {
                self.step_session(claim, &session.id, Event::FoundInert)
                    .await?;
                Ok(Settled::Clear)
            }
        }
    }

    /// A 2xx on an abandoned session: it completed late (L1).
    async fn late_completion(
        &self,
        claim: &Claim,
        session: &Session,
        body: Option<&CompletedFile>,
    ) -> Result<(), Error> {
        let link = &claim.link;
        if let Some(file) = body.filter(|f| f.id == link.drive_file) {
            let obs = Obs {
                revision: file.revision.clone(),
                md5: Some(file.md5.clone()),
                size: Some(file.size),
                version: Some(file.version),
                modified_time: None,
                keep_forever: None,
                last_user: None,
            };
            self.record(link, Source::StatusQuery, Some(&session.operation), &[obs])
                .await?;
        }
        let detail = serde_json::json!({
            "from": session.boundary_revision, "session": session.id,
            "to": body.map(|f| &f.revision),
        })
        .to_string();
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &link.id, claim.generation).await?;
        store::mark_session(&mut db, &session.id, Mark::CompletionKnown).await?;
        self.late(&mut db, link, session, &detail).await?;
        self.commit(db, "record a late completion").await
    }

    async fn session_g8(
        &self,
        claim: &Claim,
        session: &Session,
        detail: &str,
    ) -> Result<(), Error> {
        let at = self.now();
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        let gap = Gap {
            link: &claim.link.id,
            operation: Some(&session.operation),
            reason: "G8",
            detail,
        };
        store::record_gap(&mut db, gap, at).await?;
        let why = format!("G8: {detail}");
        store::halt(&mut db, &claim.link.id, LinkState::Stopped, &why).await?;
        store::mark_session(&mut db, &session.id, Mark::CompletionKnown).await?;
        self.commit(db, "record G8").await
    }

    /// K14: a status query each minute until the session's 15 minutes pass.
    pub(crate) async fn run_full_bytes(&self, claim: &Claim) -> Result<Outcome, Error> {
        let id = claim
            .job
            .session
            .clone()
            .ok_or(Error::Invalid("no session"))?;
        let mut db = self.pool.acquire().await?;
        let session = store::load_session(&mut db, &id).await?;
        drop(db);
        if session.state != State::Outstanding || session.completion_known {
            return Ok(Outcome::Done);
        }
        let until = session.full_until.unwrap_or(0);
        if self.now() >= until {
            self.session_g8(claim, &session, "complete bytes, uncommitted")
                .await?;
            return Ok(Outcome::Done);
        }
        let jitter = (self.ids.next() % 5000) as i64;
        let mut next = self.now() + FULL_BYTES_PROBE_MS + jitter;
        match self.ask(claim, &session).await? {
            Ok(UploadReply::Done(body)) => {
                self.late_completion(claim, &session, body.as_ref()).await?;
                return Ok(Outcome::Done);
            }
            Ok(UploadReply::Incomplete { received }) => {
                let mut db = self.begin().await?;
                store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
                store::record_range(&mut db, &id, received, self.now()).await?;
                self.commit(db, "record the range").await?;
            }
            Err(error) => {
                let mut db = self.pool.acquire().await?;
                let drawn = match error.retryable() {
                    true => store::draw(&mut db, claim.job.id, Counter::Probe).await?,
                    false => None,
                };
                drop(db);
                let Some(used) = drawn else {
                    let why = "completion unknown: the full-bytes session cannot be queried";
                    self.session_g8(claim, &session, why).await?;
                    return Ok(Outcome::Done);
                };
                next = self.now() + budget::backoff_ms(used - 1, self.ids.next());
            }
        }
        Ok(Outcome::Again(next.min(until)))
    }

    /// Seven days on: catch up, traverse once, match, and capture what was never
    /// imported before the watch ends.
    pub(crate) async fn run_retire(&self, claim: &Claim) -> Result<Outcome, Error> {
        let id = claim
            .job
            .session
            .clone()
            .ok_or(Error::Invalid("no session"))?;
        let mut db = self.pool.acquire().await?;
        let session = store::load_session(&mut db, &id).await?;
        drop(db);
        if session.retired || session.state == State::Active {
            return Ok(Outcome::Done);
        }
        if self.unjudged_push(&claim.link.id).await? {
            return Ok(Outcome::Again(self.now() + 1000));
        }
        let due = watch::retirement_due(session.payload_at, session.status_at, session.created_at);
        if self.now() < due {
            return Ok(Outcome::Done);
        }
        if self.now() > claim.job.deadline {
            return Ok(Outcome::Paused("the retirement's deadline passed".into()));
        }
        let budget = claim.budget(Phase::Job);
        self.drain(&Log::of(&claim.link), budget).await?;
        let listing = self.traverse(&claim.link, budget, None).await?;
        let listed: Vec<&str> = listing.iter().map(|r| r.id.as_str()).collect();
        self.retire(claim, &session, &listed).await?;
        Ok(Outcome::Done)
    }

    async fn retire(&self, claim: &Claim, session: &Session, listed: &[&str]) -> Result<(), Error> {
        let link = &claim.link;
        let mut db = self.begin().await?;
        // A match is G8 while the watch is open, so whatever is in the ledger
        // when it closes is matched first, in the same transaction (R7).
        self.match_in(&mut db, claim, None).await?;
        // The traversal, and everything seen before that never was imported.
        let known = unresolved(&mut db, &link.id).await?;
        let boundary = session.boundary_revision.as_deref().unwrap_or_default();
        let version = session.boundary_version.unwrap_or(0);
        let bound = Bound {
            seq: session.boundary_seq.unwrap_or(0),
            version: if self.ordered() { version } else { i64::MAX },
        };
        let captures = watch::retirement_captures(boundary, bound, &known);
        if captures.is_empty() {
            store::mark_session(&mut db, &session.id, Mark::Retired).await?;
        } else {
            let detail = serde_json::json!({
                "from": boundary, "captures": captures, "listed": listed,
            })
            .to_string();
            let at = self.now();
            store::owe(&mut db, &link.id, "retirement", &session.id, &detail, at).await?;
            let why = "revisions to capture before a session's watch can end";
            store::halt(&mut db, &link.id, LinkState::Blocked, why).await?;
            store::mark_session(&mut db, &session.id, Mark::RetireOwed).await?;
        }
        self.commit(db, "retire the watch").await
    }
}

/// Every revision ever seen, with what became of it.
async fn unresolved(db: &mut PgConnection, link: &str) -> Result<Vec<Unresolved>, Error> {
    let seen = sqlx::query_as::<_, (String, i64, Option<i64>, bool, bool)>(
        "SELECT r.revision_id, r.first_seq,
           (SELECT max(o.version) FROM drive_observations o
            WHERE o.link_id=r.link_id AND o.revision_id=r.revision_id),
           r.imported IS NOT NULL, r.attributed_to IS NOT NULL
         FROM drive_revisions r WHERE r.link_id=$1 ORDER BY r.first_seq",
    )
    .bind(link)
    .fetch_all(db)
    .await?;
    Ok(seen
        .into_iter()
        .map(
            |(revision, first_seq, top_version, imported, attributed)| Unresolved {
                revision,
                first_seq,
                top_version,
                imported,
                attributed,
            },
        )
        .collect())
}
