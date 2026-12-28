//! Provider calls: their context, their budgets and their jittered waits.

use super::Engine;
use crate::{
    Call, Drive, DriveError, Error, Reply,
    rules::{REQUEST_MS, budget},
    store::{self, Counter, Link},
};
use aulora_files::ObjectStore;
use std::sync::atomic::Ordering::SeqCst;

/// Where a call's retries come from, and when the job must have ended.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Budget<'a> {
    pub job: i64,
    pub counter: Counter,
    pub deadline: i64,
    pub claim: Held<'a>,
}

/// What a job runs under: a worker that has lost it spends nothing of the job's.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Held<'a> {
    /// A drain, which any worker may run beside another.
    Nothing,
    /// The link's claim, and its generation.
    Link(&'a str, i64),
    /// The claim of a capture on its own job.
    Job(&'a str, i64),
}

/// The names a probe is given around one kind of provider call.
pub(crate) type Point = (&'static str, &'static str);

macro_rules! point {
    ($name:literal) => {
        (concat!("call ", $name), concat!("answer ", $name))
    };
}
pub(crate) use point;

pub(crate) fn context(link: &Link, timeout_ms: i64) -> Call {
    Call {
        grant: link.reference.clone(),
        timeout_ms,
        shared_drive: link.drive_id.clone(),
    }
}

pub(crate) fn request(link: &Link) -> Call {
    context(link, REQUEST_MS)
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// One request with no retry, marked for the probe.
    pub(crate) async fn once<T>(
        &self,
        point: Point,
        request: impl Future<Output = Reply<T>>,
    ) -> Reply<T> {
        self.probe(point.0).await;
        let reply = request.await;
        self.probe(point.1).await;
        if matches!(reply, Err(DriveError::RateLimited)) {
            self.limited_until.store(self.now() + 16_000, SeqCst);
        }
        reply
    }

    /// Draw one retry and wait, or say that there is none left.
    pub(crate) async fn back_off(&self, budget: Budget<'_>) -> Result<bool, Error> {
        if self.now() >= budget.deadline {
            return Ok(false);
        }
        let mut db = self.begin().await?;
        match budget.claim {
            Held::Nothing => {}
            Held::Link(link, generation) => {
                store::lock_link(&mut db, link, generation).await?;
            }
            Held::Job(link, generation) => {
                store::lock_ledger(&mut db, link).await?;
                store::hold_job(&mut db, budget.job, generation, 0).await?;
            }
        }
        let drawn = store::draw(&mut db, budget.job, budget.counter).await?;
        db.commit().await?;
        let Some(used) = drawn else {
            return Ok(false);
        };
        self.probe("drew a retry").await;
        let wait = budget::backoff_ms(used - 1, self.ids.next());
        self.time.sleep(wait).await;
        Ok(true)
    }

    /// A read that is retried on rate limits, transient failures and timeouts.
    pub(crate) async fn call<T, F, R>(
        &self,
        budget: Budget<'_>,
        point: Point,
        request: F,
    ) -> Result<T, Error>
    where
        F: Fn() -> R,
        R: Future<Output = Reply<T>>,
    {
        loop {
            match self.once(point, request()).await {
                Ok(value) => return Ok(value),
                Err(error) if error.retryable() && self.back_off(budget).await? => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}
