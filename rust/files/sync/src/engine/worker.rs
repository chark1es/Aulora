//! Durable jobs under a fenced claim on their link. A dead worker's claim
//! expires, and whoever takes over starts from what was journalled.

use super::{
    Engine,
    call::{Budget, Held},
    drain::Log,
};
use crate::{
    Drive, Error,
    rules::{LEASE_MS, PUSH_DEADLINE_MS, budget::Phase, session::Event, watch},
    store::{self, Counter, Due, Job, JobKind, Link, LinkState, NewJob},
};
use aulora_files::ObjectStore;
use sqlx::PgConnection;
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

/// How long after a pull the next periodic reread is due (changes coalesce).
pub(crate) const REREAD_MS: i64 = 60 * 60_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// The job stays queued until this time.
    Again(i64),
    /// The job ended without finishing, and the link says why.
    Paused(String),
}

/// A job in hand, with the link it claimed.
pub(crate) struct Claim {
    pub job: Job,
    pub link: Link,
    pub generation: i64,
}

impl Claim {
    pub fn budget(&self, phase: Phase) -> Budget<'_> {
        Budget {
            job: self.job.id,
            counter: Counter::Provider(phase),
            deadline: self.job.deadline,
            claim: Held::Link(&self.link.id, self.generation),
        }
    }
}

/// When somebody's jobs had their last turn. So nobody's files fill the queue for the others:
/// whoever has waited longest is next, however many jobs somebody else has. It isn't kept over a
/// restart, and each server has its own.
#[derive(Default)]
pub(crate) struct Turns(Mutex<HashMap<String, u64>>);

impl Turns {
    /// One of these, with the oldest first of those who had no turn yet.
    fn next(&self, due: &[Due]) -> Option<i64> {
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let had = |one: &Due| last.get(&one.holder).copied().unwrap_or_default();
        let next = due
            .iter()
            .min_by_key(|one| (one.later, had(one), one.not_before, one.id))?;
        let turn = last.values().max().copied().unwrap_or_default() + 1;
        last.insert(next.holder.clone(), turn);
        Some(next.id)
    }
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Run the next due job. Returns nothing when none is due.
    pub async fn run_next(&self, worker: &str) -> Result<Option<(JobKind, Outcome)>, Error> {
        let mut db = self.pool.acquire().await?;
        let due = store::due(&mut db, self.now()).await?;
        let Some(id) = self.turns.next(&due) else {
            return Ok(None);
        };
        let Some(job) = store::load_job(&mut db, id).await? else {
            return Ok(None);
        };
        drop(db);
        self.probe("found a job").await;
        let kind = job.kind;
        let outcome = match job.link.clone() {
            None => self.run_drain(job).await?,
            Some(link) if kind == JobKind::Capture => match self.run_capture(job, &link).await? {
                Some(outcome) => outcome,
                None => return Ok(None),
            },
            Some(link) => match self.claim(job, &link, worker).await? {
                Some(claim) => self.run_claimed(claim).await?,
                None => return Ok(None),
            },
        };
        Ok(Some((kind, outcome)))
    }

    /// Claim the link. A claim nobody released was a worker that died: its
    /// active session moves to outstanding (R8).
    async fn claim(&self, job: Job, link: &str, worker: &str) -> Result<Option<Claim>, Error> {
        let now = self.now();
        let mut db = self.begin().await?;
        let taken = sqlx::query_as::<_, (Option<String>, i64)>(
            "SELECT worker,lease_until FROM drive_links WHERE id=$1 FOR NO KEY UPDATE",
        )
        .bind(link)
        .fetch_one(&mut *db)
        .await?;
        // As it is now, not as it was found: another worker may have run it.
        let job = store::load_job(&mut db, job.id).await?;
        let Some(mut job) = job.filter(|j| j.not_before <= now && taken.1 <= now) else {
            db.rollback().await?;
            return Ok(None);
        };
        store::give_back_wait(&mut db, &mut job, taken.1, now).await?;
        if taken.0.is_some() {
            takeover(&mut db, link, taken.1).await?;
        }
        let generation = sqlx::query_scalar::<_, i64>(
            "UPDATE drive_links SET generation=generation+1, worker=$2, lease_until=$3
             WHERE id=$1 RETURNING generation",
        )
        .bind(link)
        .bind(worker)
        .bind(now + LEASE_MS)
        .fetch_one(&mut *db)
        .await?;
        let link = store::load_link(&mut db, link).await?;
        self.commit(db, "claim the link").await?;
        Ok(Some(Claim {
            job,
            link,
            generation,
        }))
    }

    async fn run_claimed(&self, claim: Claim) -> Result<Outcome, Error> {
        let ran = match claim.job.kind {
            JobKind::Push => self.run_push(&claim).await,
            JobKind::Pull => self.run_pull(&claim).await,
            JobKind::FullBytes => self.run_full_bytes(&claim).await,
            JobKind::Retire => self.run_retire(&claim).await,
            JobKind::Inspect => self.run_inspect(&claim).await,
            JobKind::Copy => self.run_copy(&claim).await,
            JobKind::Share => self.run_share(&claim).await,
            JobKind::Deliver => self.run_deliver(&claim).await,
            JobKind::Notify => self.run_notify(&claim).await,
            JobKind::Drain | JobKind::Capture => Err(Error::Invalid("no job of a claimed link")),
        };
        match self.close(&claim, ran).await {
            // A newer claim owns the job now.
            Err(Error::Stale) => Ok(Outcome::Done),
            done => done,
        }
    }

    async fn close(&self, claim: &Claim, ran: Result<Outcome, Error>) -> Result<Outcome, Error> {
        let outcome = match ran {
            Ok(outcome) => outcome,
            Err(Error::Drive(error)) => match super::access::lost(error) {
                Some(why) => self.give_up(claim, why).await?,
                None => Outcome::Paused(format!("Drive: {error}")),
            },
            // Retrying cannot give the holder back their access.
            Err(Error::Files(aulora_files::Error::Denied)) => {
                let why = "the grant holder lost access to the file";
                self.give_up(claim, why).await?
            }
            // Somebody can make room, and then it goes on.
            Err(Error::Files(error @ aulora_files::Error::Full(_))) => {
                Outcome::Paused(error.to_string())
            }
            Err(Error::Files(aulora_files::Error::Lost)) => {
                self.give_up(claim, super::access::LOST_VERSION).await?
            }
            Err(error) => return Err(error),
        };
        self.finish(claim, &outcome).await?;
        Ok(outcome)
    }

    /// Stop the link. A watch that could not be retired stays open, with its
    /// job paused: a finished one would be scheduled again at once.
    pub(crate) async fn give_up(&self, claim: &Claim, why: &str) -> Result<Outcome, Error> {
        self.stop(claim, why).await?;
        Ok(match claim.job.kind {
            JobKind::Retire => Outcome::Paused(format!("the watch cannot be retired: {why}")),
            _ => Outcome::Done,
        })
    }

    /// Record the outcome and release the claim, if it is still ours.
    async fn finish(&self, claim: &Claim, outcome: &Outcome) -> Result<(), Error> {
        let (mut db, link) = self.fenced(claim).await?;
        // Whatever this job saw and nothing accounts for, a pull looks at next.
        let again = matches!(outcome, Outcome::Again(_)) || claim.job.kind == JobKind::Pull;
        if !again && link.state != LinkState::Stopped && store::unsettled(&mut db, &link.id).await?
        {
            self.queue_pull(&mut db, &link.id).await?;
        }
        record_outcome(&mut db, &claim.job, outcome, self.now()).await?;
        if claim.job.kind == JobKind::Pull && !matches!(outcome, Outcome::Again(_)) {
            sqlx::query("UPDATE drive_links SET pulled_at=$2 WHERE id=$1")
                .bind(&claim.link.id)
                .bind(self.now())
                .execute(&mut *db)
                .await?;
        }
        sqlx::query("UPDATE drive_links SET worker=NULL, lease_until=0 WHERE id=$1")
            .bind(&claim.link.id)
            .execute(&mut *db)
            .await?;
        self.commit(db, "finish the job").await
    }

    async fn run_drain(&self, mut job: Job) -> Result<Outcome, Error> {
        let mut db = self.pool.acquire().await?;
        store::give_back_wait(&mut db, &mut job, 0, self.now()).await?;
        drop(db);
        let (grant, name) = job
            .grant
            .clone()
            .zip(job.log.clone())
            .ok_or(Error::Invalid("a drain names a grant and a log"))?;
        let reference = sqlx::query_scalar::<_, String>(
            "SELECT reference FROM drive_grants WHERE id=$1 AND NOT revoked",
        )
        .bind(&grant)
        .fetch_optional(&self.pool)
        .await?;
        let outcome = match reference {
            None => Outcome::Done,
            _ if self.now() > job.deadline => Outcome::Paused("deadline".into()),
            Some(reference) => {
                let log = Log {
                    grant,
                    reference,
                    name,
                };
                let budget = Budget {
                    job: job.id,
                    counter: Counter::Provider(Phase::Job),
                    deadline: job.deadline,
                    claim: Held::Nothing,
                };
                match self.drain(&log, budget).await {
                    Ok(()) => Outcome::Done,
                    Err(Error::Drive(error)) => Outcome::Paused(format!("Drive: {error}")),
                    Err(error) => return Err(error),
                }
            }
        };
        let mut db = self.begin().await?;
        record_outcome(&mut db, &job, &outcome, self.now()).await?;
        self.commit(db, "finish the drain").await?;
        Ok(outcome)
    }

    /// Queue a drain of every log that a live link depends on.
    pub async fn poll(&self) -> Result<(), Error> {
        let logs = sqlx::query_as::<_, (String, String)>(
            "SELECT DISTINCT l.grant_id, coalesce(l.drive_id,'user') FROM drive_links l
             JOIN drive_grants g ON g.id=l.grant_id
             WHERE drive_state(l.id)<>'stopped' AND NOT g.revoked ORDER BY 1,2",
        )
        .fetch_all(&self.pool)
        .await?;
        let now = self.now();
        let mut db = self.pool.acquire().await?;
        for (grant, log) in logs {
            store::enqueue_drain(&mut db, &grant, &log, now, now + PUSH_DEADLINE_MS).await?;
        }
        Ok(())
    }

    /// Queue what has become due: pushes of unpushed saves, inspections, resolutions,
    /// a copy's access, notices, periodic rereads and watch retirements. Lets go of bytes that no inspection or
    /// branch needs any more.
    pub async fn schedule(&self) -> Result<(), Error> {
        self.schedule_pushes().await?;
        self.schedule_inspections().await?;
        self.schedule_deliveries().await?;
        self.schedule_copies().await?;
        self.schedule_shares().await?;
        self.schedule_notices().await?;
        self.release_held().await?;
        let now = self.now();
        let stale = sqlx::query_scalar::<_, String>(
            "SELECT id FROM drive_links WHERE pulled_at<=$1 AND drive_state(id)<>'stopped'
             ORDER BY id",
        )
        .bind(now - REREAD_MS)
        .fetch_all(&self.pool)
        .await?;
        let mut db = self.pool.acquire().await?;
        for link in stale {
            self.queue_pull(&mut db, &link).await?;
        }
        drop(db);
        self.schedule_retirement().await
    }

    /// A save the pair does not name yet. A copy follows Aulora's branch only while
    /// its conflict waits for a person. A paused push of the same revision
    /// waits for `retry` rather than looping.
    async fn schedule_pushes(&self) -> Result<(), Error> {
        let unpushed = sqlx::query_as::<_, (String, i64)>(
            "SELECT l.id, h.revision_id FROM drive_links l JOIN file_heads h USING (file_id)
             WHERE h.revision_id<>l.pair_revision AND drive_state(l.id)='active'
             AND (l.copy_of IS NULL OR EXISTS (SELECT FROM drive_divergences d
               JOIN file_conflicts c ON c.id=d.conflict_id WHERE d.link_id=l.copy_of
               AND d.closed_at IS NULL AND c.resolved_by IS NULL)) AND NOT EXISTS
             (SELECT FROM drive_jobs j WHERE j.link_id=l.id AND j.kind='push' AND
              (j.state='queued' OR (j.state='paused' AND j.queued=h.revision_id)))
             ORDER BY l.id",
        )
        .fetch_all(&self.pool)
        .await?;
        let now = self.now();
        let mut db = self.pool.acquire().await?;
        for (link, queued) in unpushed {
            let job = NewJob {
                kind: JobKind::Push,
                link: &link,
                session: None,
                not_before: now,
                deadline: now + PUSH_DEADLINE_MS,
                queued: Some(queued),
            };
            store::enqueue(&mut db, job).await?;
        }
        Ok(())
    }

    async fn schedule_retirement(&self) -> Result<(), Error> {
        let watched = sqlx::query_as::<_, (String, String, Option<i64>, Option<i64>, i64)>(
            "SELECT id,link_id,payload_at,status_at,created_at FROM drive_sessions s
             WHERE NOT retired AND state<>'active' AND NOT EXISTS
             (SELECT FROM drive_jobs j WHERE j.session_id=s.id AND j.kind='retire'
              AND j.state<>'done')
             AND NOT EXISTS (SELECT FROM drive_links l WHERE l.id=s.link_id
              AND l.ended_at IS NOT NULL)
             ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await?;
        let now = self.now();
        let mut db = self.pool.acquire().await?;
        for (session, link, payload, status, created) in watched {
            if watch::retirement_due(payload, status, created) <= now {
                let job = NewJob {
                    kind: JobKind::Retire,
                    link: &link,
                    session: Some(&session),
                    not_before: now,
                    deadline: now + PUSH_DEADLINE_MS,
                    queued: None,
                };
                store::enqueue(&mut db, job).await?;
            }
        }
        Ok(())
    }

    /// When there is something to do next: the earliest queued job becomes
    /// runnable, or `schedule` has something to queue.
    pub async fn next_due(&self) -> Result<Option<i64>, Error> {
        let mut db = self.pool.acquire().await?;
        let job: Option<i64> = sqlx::query_scalar(
            "SELECT min(greatest(j.not_before, j.lease_until,
               CASE WHEN j.kind='capture' THEN 0 ELSE coalesce(l.lease_until,0) END)) FROM drive_jobs j
             LEFT JOIN drive_links l ON l.id=j.link_id WHERE j.state='queued'",
        )
        .fetch_one(&mut *db)
        .await?;
        let look = self.to_inspect(&mut db).await?.into_iter();
        let share = store::to_share(&mut db).await?.into_iter();
        let notify = store::to_notify(&mut db).await?.into_iter();
        let remind = store::to_remind(&mut db).await?.into_iter();
        let due = look.chain(share).chain(notify).map(|(_, at)| at);
        Ok(due.chain(remind.map(|(_, _, at)| at)).chain(job).min())
    }
}

async fn takeover(db: &mut PgConnection, link: &str, lease_until: i64) -> Result<(), Error> {
    store::record_prior_lease(db, link, lease_until).await?;
    let active = sqlx::query_scalar::<_, String>(
        "SELECT id FROM drive_sessions WHERE link_id=$1 AND state='active' ORDER BY id",
    )
    .bind(link)
    .fetch_all(&mut *db)
    .await?;
    for session in active {
        store::advance(db, &session, Event::Takeover).await?;
    }
    Ok(())
}

/// Close a job, or put it off. A drain that another worker already closed stays
/// as that worker left it.
///
/// A pull or drain asked for again while it ran is queued anew, whether it
/// finished or paused: what prompted the second request may have come after it
/// looked. The new job has a budget and a deadline of its own.
pub(crate) async fn record_outcome(
    db: &mut PgConnection,
    job: &Job,
    outcome: &Outcome,
    now: i64,
) -> Result<(), Error> {
    let (state, not_before, why) = match outcome {
        Outcome::Done => ("done", job.not_before, None),
        Outcome::Again(at) => ("queued", *at, None),
        Outcome::Paused(why) => ("paused", job.not_before, Some(why)),
    };
    // Lock first and read after, so that an ask that is committing counts.
    let asked = sqlx::query_scalar::<_, i32>(
        "SELECT asked FROM drive_jobs WHERE id=$1 AND state='queued' FOR UPDATE",
    )
    .bind(job.id)
    .fetch_optional(&mut *db)
    .await?;
    let Some(asked) = asked else { return Ok(()) };
    sqlx::query("UPDATE drive_jobs SET state=$2, not_before=$3, why=$4 WHERE id=$1")
        .bind(job.id)
        .bind(state)
        .bind(not_before)
        .bind(why)
        .execute(&mut *db)
        .await?;
    if asked != job.asked && state != "queued" {
        store::ask_again(db, job, now, now + PUSH_DEADLINE_MS).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_has_waited_longest_is_next() {
        let due = |id, holder: &str, later, not_before| Due {
            id,
            holder: holder.into(),
            later,
            not_before,
        };
        let turns = Turns::default();
        assert_eq!(turns.next(&[]), None);
        let all = [
            due(1, "mira", true, 5),
            due(2, "theo", true, 9),
            due(3, "vera", true, 7),
        ];
        let order: Vec<_> = (0..4).map(|_| turns.next(&all).unwrap()).collect();
        assert_eq!(order, [1, 3, 2, 1], "the oldest first, and then in turn");
        // Who may see a copy comes before all else, also twice.
        let mut all = all;
        all[0].later = false;
        assert_eq!((turns.next(&all), turns.next(&all)), (Some(1), Some(1)));
        // Somebody new has had no turn yet.
        let new = [due(3, "vera", true, 1), due(4, "sam", true, 99)];
        assert_eq!(turns.next(&new), Some(4));
    }
}
