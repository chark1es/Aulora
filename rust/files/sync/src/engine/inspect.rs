//! Step 4, under the link's claim: list the file once more, say what a listing
//! left out, and see to it that each revision still wanted can be read. The bytes
//! themselves are fetched beside the link's other work (`capture`).
//!
//! What it does to Drive it does under the claim, so that no pull is importing a
//! revision while a pin is spent on it.

use super::{
    Engine, Planted,
    access::{barred, lost},
    call::{point, request},
    observe::{About, Snapshot, take},
    worker::{Claim, Outcome},
};
use crate::{
    Drive, DriveError, Error, RevisionMeta,
    rules::{
        BARRED_MS, LEASE_MS, NOT_NOW_MS, PUSH_DEADLINE_MS, SNAPSHOT_ATTEMPTS, budget::Phase,
        capture::Loss,
    },
    store::{self, Gap, Group, JobKind, Link, LinkState, Lost, NewJob, Obs, Source, Wanted},
};
use aulora_files::{Hold, ObjectStore};
use serde_json::{Value, json};
use sqlx::{PgConnection, Postgres, Transaction};

/// On the gap of a revision whose attempts ended with "not found", though not each of them did.
const UNCLEAR: &str = "Drive gave no clear answer about it";

/// What one run is for.
struct Work {
    /// Every inspection that still waits for a listing.
    groups: Vec<Group>,
    /// The revision whose turn it is.
    wanted: Option<Wanted>,
    /// The newest row of the ledger before anything was asked.
    known: i64,
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    pub(crate) async fn schedule_inspections(&self) -> Result<(), Error> {
        let now = self.now();
        let mut db = self.pool.acquire().await?;
        let due = self.to_inspect(&mut db).await?.into_iter();
        for (link, _) in due.filter(|(_, at)| *at <= now) {
            let job = NewJob {
                kind: JobKind::Inspect,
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

    /// The links with something to inspect, and from when on.
    pub(crate) async fn to_inspect(
        &self,
        db: &mut PgConnection,
    ) -> Result<Vec<(String, i64)>, Error> {
        let mut due = store::to_inspect(&mut *db).await?;
        if self.planted(Planted::OwedWhileDiverged) {
            let mut written = Vec::new();
            for (link, at) in due {
                if store::has_written(&mut *db, &link).await? {
                    written.push((link, at));
                }
            }
            due = written;
        }
        Ok(due)
    }

    /// Let go of what an inspection or a branch that is over by now had held, and a link that
    /// has ended.
    pub(crate) async fn release_held(&self) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let over = store::released(&mut db).await?;
        drop(db);
        for (file, operation) in over {
            let mut db = self.begin().await?;
            aulora_files::lock_file(&mut db, &file).await?;
            // Another capture may have come since.
            let still = store::released(&mut db).await?;
            if still.contains(&(file.clone(), operation.clone())) {
                aulora_files::release_in(&mut db, &file, Hold::OpenGap, &operation).await?;
                self.commit(db, "release held bytes").await?;
            } else {
                db.rollback().await?;
            }
        }
        let mut db = self.pool.acquire().await?;
        let over = store::held_by_ended(&mut db).await?;
        drop(db);
        // Nothing brings an ended link back, so there is nothing to ask again.
        for (file, holder) in over {
            let mut db = self.begin().await?;
            for why in [Hold::OpenGap, Hold::CommonBase, Hold::PendingDelivery] {
                aulora_files::release_in(&mut db, &file, why, &holder).await?;
            }
            self.commit(db, "release what an ended link held").await?;
        }
        Ok(())
    }

    /// Keep a revision's bytes for an operation's inspection and branch. What
    /// retention has already taken cannot be kept. The caller holds the file.
    pub(crate) async fn hold_for(
        &self,
        db: &mut PgConnection,
        file: &str,
        revision: i64,
        operation: &str,
    ) -> Result<(), Error> {
        match aulora_files::hold_in(db, file, revision, Hold::OpenGap, operation).await {
            Ok(()) | Err(aulora_files::Error::Gone | aulora_files::Error::Lost) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) async fn run_inspect(&self, claim: &Claim) -> Result<Outcome, Error> {
        let link = &claim.link;
        // What such a push left is judged from its own session first.
        if self.unjudged_push(&link.id).await? {
            return Ok(Outcome::Again(self.now() + 1000));
        }
        let mut db = self.pool.acquire().await?;
        let refused = barred(self.files.host(), &mut db, link).await?;
        drop(db);
        let budget = claim.budget(Phase::Job);
        let refused = match refused {
            Some(why) => Ok(Some(why)),
            None => self.refusal(link, budget, false).await,
        };
        let work = self.begin_inspection(claim).await?;
        match refused {
            Ok(None) => {}
            Ok(Some(why)) => {
                self.stop(claim, why).await?;
                self.put_off_link(claim).await?;
                return Ok(Outcome::Done);
            }
            Err(Error::Drive(error)) => {
                return self.failed(claim, &work, error).await;
            }
            Err(error) => return Err(error),
        }
        if work.groups.is_empty() && work.wanted.is_none() {
            return Ok(Outcome::Done);
        }
        if self.now() > claim.job.deadline {
            return self.failed(claim, &work, DriveError::Timeout).await;
        }
        match self.examine(claim, &work).await {
            // The file itself is out of reach: the caller stops the link.
            Err(Error::Drive(error)) => {
                if lost(error).is_none() {
                    return self.failed(claim, &work, error).await;
                }
                self.put_off_link(claim).await?;
                Err(error.into())
            }
            done => done.map(|()| Outcome::Done),
        }
    }

    async fn put_off_link(&self, claim: &Claim) -> Result<(), Error> {
        let (mut db, link) = self.fenced(claim).await?;
        store::put_off_all(&mut db, &link.id, self.now() + BARRED_MS).await?;
        self.commit(db, "put the inspection off").await
    }

    /// Outlast the next requests: another worker must not take the link while a
    /// pin is asked for.
    pub(crate) async fn renew(&self, db: &mut PgConnection, link: &str) -> Result<(), Error> {
        sqlx::query("UPDATE drive_links SET lease_until=greatest(lease_until,$2) WHERE id=$1")
            .bind(link)
            .bind(self.now() + LEASE_MS)
            .execute(db)
            .await?;
        Ok(())
    }

    /// Take up what there is to do, and keep the bytes it rests on.
    async fn begin_inspection(&self, claim: &Claim) -> Result<Work, Error> {
        let mut db = self.begin().await?;
        aulora_files::lock_file(&mut db, &claim.link.file).await?;
        let link = store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        let groups = store::uninspected(&mut db, &link.id).await?;
        for session in groups.iter().filter_map(Group::session) {
            let session = store::load_session(&mut db, session).await?;
            let push = store::load_push(&mut db, &session.operation).await?;
            for needed in session.boundary.into_iter().chain([push.queued_revision]) {
                self.hold_for(&mut db, &link.file, needed, &push.operation)
                    .await?;
            }
        }
        let work = Work {
            groups,
            wanted: store::next_wanted(&mut db, &link.id, self.now()).await?,
            known: store::last_seq(&mut db, &link.id).await?,
        };
        self.commit(db, "begin the inspection").await?;
        Ok(work)
    }

    /// An attempt came to nothing. The revision in hand, or each listing owed, has
    /// two more, some time apart; then a gap says so for good.
    async fn failed(
        &self,
        claim: &Claim,
        work: &Work,
        error: DriveError,
    ) -> Result<Outcome, Error> {
        let now = self.now();
        let (mut db, link) = self.fenced(claim).await?;
        let seen = json!({ "error": error.to_string() });
        if let Some(wanted) = &work.wanted {
            let id = wanted.id();
            if store::failed_try(&mut db, &link.id, id, now, false)
                .await?
                .is_none()
            {
                self.lose(
                    &mut db,
                    &link.id,
                    id,
                    Loss::Pin,
                    "pin state unreadable",
                    seen,
                )
                .await?;
            }
        } else {
            let mut over = Vec::new();
            for group in &work.groups {
                if !store::failed_group(&mut db, group, now).await? {
                    let operation = operation_of(&mut db, group).await?;
                    let what = "the file could not be listed";
                    let gap = Gap {
                        seen: seen.clone(),
                        ..Gap::of(&link.id, operation.as_deref(), "G7", what)
                    };
                    store::record_gap(&mut db, gap, now).await?;
                    over.push(group.clone());
                }
            }
            store::mark_inspected(&mut db, &over).await?;
        }
        self.account_in(&mut db, &link.id).await?;
        self.commit(db, "record a failed attempt").await?;
        Ok(Outcome::Done)
    }

    /// Record why a revision's bytes are not coming, and what that changes.
    pub(crate) async fn lose(
        &self,
        db: &mut PgConnection,
        link: &str,
        revision: &str,
        loss: Loss,
        detail: &str,
        seen: Value,
    ) -> Result<(), Error> {
        let lost = Lost {
            link,
            revision,
            loss,
            detail,
            seen,
            as_gone: self.planted(Planted::GapEndsDoubt),
        };
        store::lose(db, lost, self.now()).await?;
        self.account_in(db, link).await
    }

    /// `account`, which a planted rule goes without.
    pub(crate) async fn account_in(&self, db: &mut PgConnection, link: &str) -> Result<(), Error> {
        if self.by_seq() {
            return Ok(());
        }
        store::account(db, link, self.now()).await
    }

    /// One bracketed listing for everything that waits for one, then the revision
    /// in hand.
    async fn examine(&self, claim: &Claim, work: &Work) -> Result<(), Error> {
        let snapshot = self.bracketed(claim, work).await?;
        // A late completion is no edit to capture, and must be known first.
        self.match_digests(claim, None).await?;
        let (mut db, link) = self.fenced(claim).await?;
        self.renew(&mut db, &link.id).await?;
        store::mark_inspected(&mut db, &work.groups).await?;
        if !snapshot.stable {
            for group in work.groups.iter().filter(|g| g.kind == "interval") {
                let gap = Gap::of(&link.id, Some(&group.subject), "G7", "unstable listing");
                store::record_gap(&mut db, gap, self.now()).await?;
            }
        }
        self.account_in(&mut db, &link.id).await?;
        self.commit(db, "record the inspection").await?;
        match &work.wanted {
            Some(wanted) => self.recover_one(claim, wanted, &snapshot, work.known).await,
            None => Ok(()),
        }
    }

    /// Snapshots until one is stable, within the attempts and the deadline (R9).
    async fn bracketed(&self, claim: &Claim, work: &Work) -> Result<Snapshot, Error> {
        let interval = work.groups.iter().find(|g| g.kind == "interval");
        let operation = match &work.wanted {
            Some(wanted) => wanted.about.candidate_of.clone(),
            None => interval.map(|g| g.subject.clone()),
        };
        let about = About {
            operation: operation.as_deref(),
            committed: true,
        };
        let budget = claim.budget(Phase::Job);
        let mut attempt = 1;
        loop {
            let snapshot = self.snapshot(&claim.link, budget, about).await?;
            let over = attempt >= SNAPSHOT_ATTEMPTS || self.now() >= claim.job.deadline;
            if snapshot.stable || over {
                return Ok(snapshot);
            }
            attempt += 1;
        }
    }

    /// See to one revision: leave the head to a pull, note an omission, and get it
    /// pinned, or say why it cannot be.
    async fn recover_one(
        &self,
        claim: &Claim,
        wanted: &Wanted,
        snapshot: &Snapshot,
        known: i64,
    ) -> Result<(), Error> {
        let id = wanted.id();
        if self.is_head(claim, id).await? {
            return Ok(());
        }
        // Seen before this listing was asked for, so it was there to be listed.
        let omitted = wanted.first_seq <= known && !snapshot.listing.iter().any(|r| r.id == id);
        let entry = match self.revision_now(claim, id, omitted).await? {
            Some(entry) => entry,
            None => return Ok(()),
        };
        if entry.size > self.files.max_bytes() as u64 {
            let (mut db, link) = self.fenced(claim).await?;
            let seen = json!({ "size": entry.size, "most": self.files.max_bytes() });
            let why = "not downloaded: the file is too large";
            self.lose(&mut db, &link.id, id, Loss::Download, why, seen)
                .await?;
            return self.commit(db, "record a gap").await;
        }
        self.secure(claim, wanted, entry, snapshot).await
    }

    /// Whether the revision is the newest head there is evidence of. A pull
    /// imports that one, and a link that cannot be pulled keeps it owed: it is
    /// never pinned, and Drive never purges it (fact C).
    async fn is_head(&self, claim: &Claim, id: &str) -> Result<bool, Error> {
        if self.planted(Planted::PinWithoutLooking) {
            return Ok(false);
        }
        let (mut db, link) = self.fenced(claim).await?;
        let newest = store::newest_head(&mut db, &link.id, i64::MAX).await?;
        if newest.is_none_or(|seen| seen.revision != id) {
            db.rollback().await?;
            return Ok(false);
        }
        let mut next = self.now() + NOT_NOW_MS;
        if link.state != LinkState::Stopped {
            self.queue_pull(&mut db, &link.id).await?;
            next = self.now() + crate::rules::GRACE_MS;
        }
        store::put_off(&mut db, &link.id, id, next).await?;
        self.commit(db, "leave the head to a pull").await?;
        Ok(true)
    }

    /// `revisions.get`, recorded with the omission that led to it (R19). Nothing
    /// if Drive says it has no such revision.
    pub(crate) async fn revision_now(
        &self,
        claim: &Claim,
        id: &str,
        omitted: bool,
    ) -> Result<Option<RevisionMeta>, Error> {
        let call = request(&claim.link);
        let file = &claim.link.drive_file;
        let read = self
            .call(claim.budget(Phase::Job), point!("revision"), || {
                self.drive.revision(&call, file, id)
            })
            .await;
        let entry = match read {
            Ok(entry) if entry.id == id => entry,
            Ok(_) => return Err(DriveError::Unreadable.into()),
            Err(Error::Drive(DriveError::NotFound)) => {
                self.missing(claim, id, "revisions.get").await?;
                return Ok(None);
            }
            // The file answers, as the head read just before showed: this refusal
            // is about the revision.
            Err(Error::Drive(DriveError::Denied)) => return Err(DriveError::Refused(403).into()),
            Err(error) => return Err(error),
        };
        let (mut db, link) = self.fenced(claim).await?;
        let seen = self.entry(&link.id, Source::Revision, None);
        take(&mut db, seen, &[Obs::listed(&entry)]).await?;
        if omitted {
            let placed = store::placement(&mut db, &link.id, id).await?;
            let operation = placed.and_then(|p| p.operation);
            let gap = Gap {
                revision: Some(id),
                seen: json!({ "read_directly": true }),
                ..Gap::of(
                    &link.id,
                    operation.as_deref(),
                    "G1",
                    "a listing left it out",
                )
            };
            store::record_gap(&mut db, gap, self.now()).await?;
        }
        self.commit(db, "record observations").await?;
        Ok(Some(entry))
    }

    /// Drive says it has no such revision. One answer may come from a copy that
    /// has not heard of it yet, so it takes three, minutes apart, with the file
    /// itself in reach each time. If the revision is seen again after that, the
    /// gap stands as what Drive answered and the revision is wanted once more.
    pub(crate) async fn missing(&self, claim: &Claim, id: &str, asked: &str) -> Result<(), Error> {
        let budget = claim.budget(Phase::Job);
        // Fails as the file does, if that is what is gone.
        let (head, _) = self
            .read_head(&claim.link, budget, Source::HeadRead, None)
            .await?;
        let (mut db, link) = self.fenced(claim).await?;
        self.not_found(
            &mut db,
            &link,
            id,
            json!({ "asked": asked, "head": head.revision }),
        )
        .await?;
        self.commit(db, "record a missing revision").await
    }

    /// Count an answer that a revision does not exist. Only that answer at every attempt says
    /// that it is gone.
    pub(crate) async fn not_found(
        &self,
        db: &mut Transaction<'static, Postgres>,
        link: &Link,
        id: &str,
        seen: Value,
    ) -> Result<(), Error> {
        let now = self.now();
        let next = store::failed_try(db, &link.id, id, now, true).await?;
        if next.is_some() {
            return Ok(());
        }
        if store::is_gone(db, &link.id, id, now).await? {
            let why = "Drive no longer has it";
            self.lose(db, &link.id, id, Loss::Gone, why, seen).await?;
            return store::mark_pin_gone(db, &link.drive_file, id, now).await;
        }
        // It may be there, and even be the head. So the doubt stays.
        self.lose(db, &link.id, id, Loss::Pin, UNCLEAR, seen).await
    }
}

async fn operation_of(db: &mut PgConnection, group: &Group) -> Result<Option<String>, Error> {
    Ok(match group.session() {
        Some(session) => Some(store::load_session(db, session).await?.operation),
        None if group.kind == "interval" => Some(group.subject.clone()),
        None => None,
    })
}
