//! Fetch one pinned revision and commit it to the log, on its push's branch.
//!
//! This runs beside the link's other jobs, under a claim on its own job: a large
//! download would keep the link busy for minutes, and nothing it does can go wrong
//! beside a pull or a push. It reads bytes that cannot change, never moves the
//! pair or the head, and what it commits is judged under the link's lock.

use super::{
    Engine, Planted,
    access::barred,
    call::{Budget, Held, point},
    drain::download_context,
    pull::log_error,
    worker::{Outcome, record_outcome},
};
use crate::{
    Drive, DriveError, Error,
    rules::{BARRED_MS, LEASE_MS, PUSH_DEADLINE_MS, budget::Phase, capture::Loss},
    store::{self, Counter, DOUBT, Gap, Job, JobKind, Link, NewJob, Placement, Wanted},
};
use aulora_files::{Attach, Capture, Holder, Host, ObjectStore, Receipt, Step};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};

/// A capture in hand.
struct Fetch {
    job: Job,
    link: String,
    revision: String,
    generation: i64,
}

impl Fetch {
    fn budget(&self) -> Budget<'_> {
        Budget {
            job: self.job.id,
            counter: Counter::Provider(Phase::Job),
            deadline: self.job.deadline,
            claim: Held::Job(&self.link, self.generation),
        }
    }
}

/// How an attempt to get the bytes ended.
enum Got {
    Bytes(Vec<u8>),
    /// Drive says it has no such revision.
    Missing,
    Failed(Loss, &'static str, Value),
}

/// The rows that commit with a captured revision.
struct Captured<'a> {
    host: &'a dyn Host,
    fetch: &'a Fetch,
    placed: &'a Placement,
    at: i64,
    /// Each true only for a planted bug.
    by_seq: bool,
    unchecked: bool,
}

impl Captured<'_> {
    async fn check(&self, db: &mut PgConnection) -> Result<(), Error> {
        let (link, fetch) = (&self.fetch.link, self.fetch);
        store::lock_ledger(db, link).await?;
        store::hold_job(db, fetch.job.id, fetch.generation, 0).await?;
        let now = store::load_link(db, link).await?;
        if barred(self.host, db, &now).await?.is_some() {
            return Err(Error::Stale);
        }
        // What the evidence says now, not when the bytes were asked for (R14, R15).
        let placed = store::placement(db, link, &fetch.revision).await?;
        if placed.is_some_and(|p| self.unchecked || p.same_place(self.placed)) {
            Ok(())
        } else {
            Err(Error::Stale)
        }
    }

    async fn write(&self, db: &mut PgConnection, receipt: &Receipt) -> Result<(), Error> {
        let (link, revision) = (self.fetch.link.as_str(), self.fetch.revision.as_str());
        let placed = store::placement(db, link, revision).await?;
        let placed = placed.ok_or(Error::Stale)?;
        let doubted = store::has_halt(db, link, DOUBT).await?;
        for detail in &placed.gaps {
            let gap = Gap {
                revision: Some(revision),
                seen: placed.facts.clone(),
                ..Gap::of(link, placed.operation.as_deref(), "G7", detail)
            };
            store::record_gap(db, gap, self.at).await?;
        }
        let aulora = receipt.revision;
        let after = match self.unchecked {
            true => self.placed.after,
            false => placed.after,
        };
        let placed = Placement { after, ..placed };
        store::insert_capture(db, link, revision, &placed, aulora, self.at).await?;
        store::set_held(db, link, revision, aulora).await?;
        if self.by_seq {
            return Ok(());
        }
        store::account(db, link, self.at).await?;
        // A pull that paused over the doubt speaks until another has ended.
        if doubted && !store::has_halt(db, link, DOUBT).await? {
            let job = NewJob {
                kind: JobKind::Pull,
                link,
                session: None,
                not_before: self.at,
                deadline: self.at + PUSH_DEADLINE_MS,
                queued: None,
            };
            store::enqueue(db, job).await?;
        }
        Ok(())
    }
}

impl Attach for Captured<'_> {
    fn lock<'a>(&'a self, db: &'a mut PgConnection) -> Step<'a> {
        Box::pin(async move { self.check(db).await.map_err(log_error) })
    }

    fn record<'a>(&'a self, db: &'a mut PgConnection, receipt: &'a Receipt) -> Step<'a> {
        Box::pin(async move { self.write(db, receipt).await.map_err(log_error) })
    }
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Nothing if another worker has this capture, or had it a moment ago.
    pub(crate) async fn run_capture(
        &self,
        mut job: Job,
        link: &str,
    ) -> Result<Option<Outcome>, Error> {
        let now = self.now();
        let mut db = self.begin().await?;
        store::lock_ledger(&mut db, link).await?;
        let claimed = store::claim_job(&mut db, job.id, now, now + LEASE_MS).await?;
        let Some(generation) = claimed else {
            db.rollback().await?;
            return Ok(None);
        };
        store::give_back_wait(&mut db, &mut job, 0, now).await?;
        self.commit(db, "claim the capture").await?;
        let revision = job.revision.clone();
        let fetch = Fetch {
            revision: revision.ok_or(Error::Invalid("a capture names a revision"))?,
            link: link.to_owned(),
            job,
            generation,
        };
        match self.fetch_and_publish(&fetch).await {
            // Another worker has it now.
            Err(Error::Stale) => Ok(Some(Outcome::Done)),
            done => done.map(|()| Some(Outcome::Done)),
        }
    }

    /// The link's lock and this capture's claim, as they are now.
    async fn fenced_fetch(
        &self,
        fetch: &Fetch,
        lease_until: i64,
    ) -> Result<(Transaction<'static, Postgres>, Link), Error> {
        let mut db = self.begin().await?;
        store::lock_ledger(&mut db, &fetch.link).await?;
        store::hold_job(&mut db, fetch.job.id, fetch.generation, lease_until).await?;
        let link = store::load_link(&mut db, &fetch.link).await?;
        Ok((db, link))
    }

    async fn fetch_and_publish(&self, fetch: &Fetch) -> Result<(), Error> {
        let (mut db, link) = self.fenced_fetch(fetch, 0).await?;
        let wanted = store::wanted(&mut db, &link.id, &fetch.revision).await?;
        if barred(self.files.host(), &mut db, &link).await?.is_some() {
            store::put_off(&mut db, &link.id, &fetch.revision, self.now() + BARRED_MS).await?;
            return self.end_fetch(db, fetch).await;
        }
        let Some(wanted) = wanted else {
            return self.end_fetch(db, fetch).await;
        };
        db.rollback().await?;
        match self.pinned_bytes(fetch, &link, &wanted).await? {
            Got::Bytes(bytes) => self.publish(fetch, &link, &bytes).await,
            Got::Missing => {
                let (mut db, link) = self.fenced_fetch(fetch, 0).await?;
                let seen = json!({ "asked": "revisions.get?alt=media" });
                self.not_found(&mut db, &link, &fetch.revision, seen)
                    .await?;
                self.end_fetch(db, fetch).await
            }
            Got::Failed(loss, why, seen) => self.failed_fetch(fetch, loss, why, seen).await,
        }
    }

    /// The attempt is over, with whatever the transaction says about it.
    async fn end_fetch(
        &self,
        mut db: Transaction<'static, Postgres>,
        fetch: &Fetch,
    ) -> Result<(), Error> {
        record_outcome(&mut db, &fetch.job, &Outcome::Done, self.now()).await?;
        self.commit(db, "finish the capture").await
    }

    /// Two more attempts, some time apart, and then a gap. The pin stays.
    async fn failed_fetch(
        &self,
        fetch: &Fetch,
        loss: Loss,
        why: &str,
        seen: Value,
    ) -> Result<(), Error> {
        let (mut db, link) = self.fenced_fetch(fetch, 0).await?;
        let (id, now) = (&fetch.revision, self.now());
        let wanted = store::wanted(&mut db, &link.id, id).await?.is_some();
        if wanted
            && store::failed_try(&mut db, &link.id, id, now, false)
                .await?
                .is_none()
        {
            self.lose(&mut db, &link.id, id, loss, why, seen).await?;
        }
        self.end_fetch(db, fetch).await
    }

    /// The exact revision's bytes, if they have the MD5 and size that Drive gave
    /// for it. A copy that lags may refuse a revision whose pin it has not seen, or
    /// serve other bytes, so both are asked for again within the budget.
    async fn pinned_bytes(
        &self,
        fetch: &Fetch,
        link: &Link,
        wanted: &Wanted,
    ) -> Result<Got, Error> {
        let (Some(md5), Some(size)) = (&wanted.md5, wanted.size) else {
            let seen = json!({ "md5": wanted.md5, "size": wanted.size });
            return Ok(Got::Failed(Loss::Bytes, "nothing to verify it by", seen));
        };
        let max = usize::try_from(size).map_err(|_| Error::Invalid("file is too large"))?;
        let call = download_context(link, size);
        loop {
            // Outlast the request, and the time it takes to store what comes.
            let lease = self.now() + call.timeout_ms + LEASE_MS;
            let (db, link) = self.fenced_fetch(fetch, lease).await?;
            if link.cut_off {
                // Its credential is not used again.
                db.rollback().await?;
                return Err(Error::Stale);
            }
            self.commit(db, "renew the capture").await?;
            let id = &fetch.revision;
            let request = self
                .drive
                .download_revision(&call, &link.drive_file, id, max);
            let failed = match self.once(point!("download revision"), request).await {
                Ok(bytes) if self.planted(Planted::UnverifiedCapture) => {
                    return Ok(Got::Bytes(bytes));
                }
                Ok(bytes) => {
                    let (got, length) = (self.drive.of(&bytes), bytes.len() as u64);
                    if got == *md5 && length == size {
                        return Ok(Got::Bytes(bytes));
                    }
                    let seen = json!({ "expected": { "md5": md5, "size": size },
                        "served": { "md5": got, "size": length } });
                    (Loss::Bytes, "byte verification failed", seen)
                }
                Err(DriveError::NotFound) => return Ok(Got::Missing),
                Err(error) => {
                    let seen = json!({ "error": error.to_string() });
                    (Loss::Download, "download denied or failed", seen)
                }
            };
            if !self.back_off(fetch.budget()).await? {
                return Ok(Got::Failed(failed.0, failed.1, failed.2));
            }
        }
    }

    /// Commit the verified bytes where the evidence puts them now.
    async fn publish(&self, fetch: &Fetch, link: &Link, bytes: &[u8]) -> Result<(), Error> {
        let identity = format!("{}\0{}\0{}", link.id, link.drive_file, fetch.revision);
        let hash: String = Sha256::digest(identity)[..20]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        for _ in 0..5 {
            let (mut db, _) = self.fenced_fetch(fetch, self.now() + LEASE_MS).await?;
            let placed = store::placement(&mut db, &link.id, &fetch.revision).await?;
            let Some(mut placed) = placed else {
                return self.end_fetch(db, fetch).await;
            };
            db.commit().await?;
            if self.planted(Planted::ChainByTime) {
                self.chain_by_time(fetch, &mut placed).await?;
            }
            let command = Capture {
                file: link.file.clone(),
                save: format!("capture:{hash}"),
                link: link.id.clone(),
                drive_file: link.drive_file.clone(),
                remote_revision: fetch.revision.clone(),
                branch: placed.branch.clone(),
                base: placed.base,
                after: placed.after,
            };
            let attach = Captured {
                host: self.files.host(),
                fetch,
                placed: &placed,
                at: self.now(),
                by_seq: self.by_seq(),
                unchecked: self.planted(Planted::ChainByTime),
            };
            let holder = Holder::new(&link.holder);
            self.probe("capture").await;
            let done = self.files.capture(&holder, command, bytes, &attach).await;
            self.probe("captured").await;
            match done {
                Ok(_) => {
                    let (db, _) = self.fenced_fetch(fetch, 0).await?;
                    return self.end_fetch(db, fetch).await;
                }
                // Something it rests on changed. The next round says what.
                Err(aulora_files::Error::Moved) => {}
                Err(aulora_files::Error::Denied | aulora_files::Error::Full(_)) => break,
                Err(aulora_files::Error::Invalid(why)) => {
                    let (mut db, link) = self.fenced_fetch(fetch, 0).await?;
                    let (id, seen) = (&fetch.revision, json!({ "refused": why }));
                    let what = "the log refused the content";
                    self.lose(&mut db, &link.id, id, Loss::Bytes, what, seen)
                        .await?;
                    return self.end_fetch(db, fetch).await;
                }
                Err(error) => return Err(error.into()),
            }
        }
        // Access went, there is no room, or the ground keeps moving: look again later.
        let (mut db, link) = self.fenced_fetch(fetch, 0).await?;
        let later = match barred(self.files.host(), &mut db, &link).await? {
            Some(_) => BARRED_MS,
            None => crate::rules::GRACE_MS,
        };
        store::put_off(&mut db, &link.id, &fetch.revision, self.now() + later).await?;
        self.end_fetch(db, fetch).await
    }

    /// The planted bug: take the order of the times for the order of the edits.
    async fn chain_by_time(&self, fetch: &Fetch, placed: &mut Placement) -> Result<(), Error> {
        placed.after = sqlx::query_scalar(
            "SELECT c.captured FROM drive_captures c JOIN drive_revisions r
               ON r.link_id=c.link_id AND r.revision_id=c.revision_id
             JOIN drive_revisions x ON x.link_id=c.link_id AND x.revision_id=$2
             WHERE c.link_id=$1 AND c.branch=$3 AND c.base_revision=$4
             AND r.modified_time<x.modified_time ORDER BY r.modified_time DESC LIMIT 1",
        )
        .bind(&fetch.link)
        .bind(&fetch.revision)
        .bind(&placed.branch)
        .bind(placed.base)
        .fetch_optional(&self.pool)
        .await?;
        Ok(())
    }
}
