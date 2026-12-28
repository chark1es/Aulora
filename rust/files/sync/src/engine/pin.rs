//! D17: make sure a displaced revision is pinned, since Drive serves no other
//! (fact D). A pin is for good and takes one of the file's 200 slots, so it is
//! asked for only when nothing else will do, once, with the intent journalled and
//! the flag read again before any second request.

use super::{
    Engine, Planted,
    access::barred,
    call::{point, request},
    observe::{About, Snapshot, take},
    worker::Claim,
};
use crate::{
    Drive, DriveError, Error, RevisionMeta,
    rules::{
        PIN_HEADROOM, PIN_ORDINARY, PUSH_DEADLINE_MS,
        budget::Phase,
        capture::{self, Answer, Loss, RESERVE},
    },
    store::{self, Intent, Link, Obs, Pin, Source, Wanted},
};
use aulora_files::ObjectStore;
use serde_json::json;
use sqlx::PgConnection;

/// How far a revision is from being readable.
enum Step {
    Pinned,
    /// The intent is journalled: ask.
    Ask,
    /// Nothing more to do here: it is not wanted any more, or a gap says why not.
    Over,
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Pin the revision unless it is pinned, and queue the fetch of its bytes.
    pub(crate) async fn secure(
        &self,
        claim: &Claim,
        wanted: &Wanted,
        mut entry: RevisionMeta,
        snapshot: &Snapshot,
    ) -> Result<(), Error> {
        let (id, budget) = (wanted.id(), claim.budget(Phase::Job));
        loop {
            match self.step(claim, id, &entry, snapshot).await? {
                Step::Pinned | Step::Over => return Ok(()),
                Step::Ask => {}
            }
            let call = request(&claim.link);
            let request = self.drive.pin_revision(&call, &claim.link.drive_file, id);
            let error = match self.once(point!("pin"), request).await {
                Ok(done) if done.id == id && done.keep_forever => {
                    return self.acknowledged(claim, id, &done).await;
                }
                Ok(_) => DriveError::Unreadable,
                Err(error) => error,
            };
            let (mut db, link) = self.fenced(claim).await?;
            store::record_answer(&mut db, &link.drive_file, id, Answer::of(error)).await?;
            self.commit(db, "record the pin's answer").await?;
            if error == DriveError::NotFound {
                return self.missing(claim, id, "revisions.update").await;
            }
            // Whatever it answered, the flag says whether it is pinned now.
            let again = error.retryable() && self.back_off(budget).await?;
            if self.planted(Planted::AskAgainUnread) && again {
                continue;
            }
            entry = match self.revision_now(claim, id, false).await? {
                Some(entry) => entry,
                None => return Ok(()),
            };
            if entry.keep_forever || again {
                continue;
            }
            if error.retryable() {
                return Err(error.into());
            }
            return self.refused(claim, id, error, snapshot).await;
        }
    }

    /// Decide what the flag and the journal allow, and write it down, under the
    /// link's lock.
    async fn step(
        &self,
        claim: &Claim,
        id: &str,
        entry: &RevisionMeta,
        snapshot: &Snapshot,
    ) -> Result<Step, Error> {
        let file = &claim.link.drive_file;
        let mut db = self.pool.acquire().await?;
        let known = store::find_pin(&mut db, file, id).await?;
        let pinned = entry.keep_forever || known.as_ref().is_some_and(|p| !p.intended());
        let counted = self.count_pins(&mut db, file, snapshot).await?;
        drop(db);
        // Only a deletion frees a slot. Before own pins that the listing leaves
        // out decide against a capture, make sure that they are still there.
        if !pinned && !capture::has_headroom(counted, false) {
            self.recount(claim, snapshot).await?;
        }
        let (mut db, link) = self.fenced(claim).await?;
        let newest = store::newest_head(&mut db, &link.id, i64::MAX).await?;
        let head = newest.is_some_and(|seen| seen.revision == id);
        let still = store::wanted(&mut db, &link.id, id).await?;
        let head = head && !self.planted(Planted::PinWithoutLooking);
        let refused = barred(self.files.host(), &mut db, &link).await?;
        let fit = |w: &Wanted| w.checked && !head && refused.is_none();
        let Some(still) = still.filter(fit) else {
            db.rollback().await?;
            return Ok(Step::Over);
        };
        let known = store::find_pin(&mut db, file, id).await?;
        if entry.keep_forever || known.as_ref().is_some_and(|p| !p.intended()) {
            self.found_pinned(&mut db, &link, id, known).await?;
            self.queue_capture(&mut db, &link, id).await?;
            self.commit(db, "record the pin").await?;
            return Ok(Step::Pinned);
        }
        if !snapshot.stable {
            db.rollback().await?;
            // Without a bracket there is no count, and without one no pin.
            return Err(DriveError::Unreadable.into());
        }
        let counted = self.count_pins(&mut db, file, snapshot).await?;
        let reserved = store::is_reserved(&mut db, &link, &still).await?;
        if !capture::has_headroom(counted, reserved) {
            let (why, most) = match capture::has_headroom(counted, true) {
                true => (RESERVE, PIN_ORDINARY),
                false => ("pin-headroom", PIN_HEADROOM),
            };
            // From now on this is how it goes with every one like it. Once is enough to say so.
            if why == RESERVE && !store::has_gap(&mut db, &link.id, RESERVE).await? {
                self.tell_of_reserve(&mut db, &link).await?;
            }
            let seen = json!({ "pinned_at_least": counted, "headroom": most });
            self.lose(&mut db, &link.id, id, Loss::Headroom, why, seen)
                .await?;
            self.commit(db, "record a gap").await?;
            return Ok(Step::Over);
        }
        let placed = store::placement(&mut db, &link.id, id).await?;
        let writer = format!("{}:{}", link.id, claim.generation);
        let intent = Intent {
            file,
            revision: id,
            link: &link.id,
            operation: placed.as_ref().and_then(|p| p.operation.as_deref()),
            writer: &writer,
            counted,
        };
        store::intend(&mut db, intent, self.now()).await?;
        self.renew(&mut db, &link.id).await?;
        self.commit(db, "journal the pin").await?;
        Ok(Step::Ask)
    }

    /// A lower bound, however it is taken: a listing may leave a pinned revision
    /// out, or show a pin late.
    async fn count_pins(
        &self,
        db: &mut PgConnection,
        file: &str,
        snapshot: &Snapshot,
    ) -> Result<usize, Error> {
        let known = store::known_pins(db, file).await?;
        Ok(capture::pinned(&snapshot.listing, &known))
    }

    /// Ask for each pin the listing does not show, and drop those that are gone.
    async fn recount(&self, claim: &Claim, snapshot: &Snapshot) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let file = &claim.link.drive_file;
        let known = store::known_pins(&mut db, file).await?;
        drop(db);
        let listed = |id: &String| snapshot.listing.iter().any(|r| r.id == *id);
        let call = request(&claim.link);
        for id in known.iter().filter(|id| !listed(id)) {
            let read = self
                .call(claim.budget(Phase::Job), point!("revision"), || {
                    self.drive.revision(&call, file, id)
                })
                .await;
            if matches!(read, Err(Error::Drive(DriveError::NotFound))) {
                let (mut db, _) = self.fenced(claim).await?;
                store::mark_pin_gone(&mut db, file, id, self.now()).await?;
                self.commit(db, "record a pin that is gone").await?;
            }
        }
        Ok(())
    }

    /// The flag is set. Before any intent it was somebody else's; after one,
    /// nothing says whose it is.
    async fn found_pinned(
        &self,
        db: &mut PgConnection,
        link: &Link,
        id: &str,
        known: Option<Pin>,
    ) -> Result<(), Error> {
        let (file, now) = (&link.drive_file, self.now());
        match known {
            None => store::insert_external(db, file, id, &link.id, now).await,
            Some(pin) if pin.intended() => {
                let reason = capture::unattributed(pin.answer.as_deref());
                store::settle_pin(db, file, id, reason, now).await
            }
            Some(_) => Ok(()),
        }
    }

    /// Drive acknowledged it, which somebody else's pin a moment earlier would
    /// look like too.
    async fn acknowledged(
        &self,
        claim: &Claim,
        id: &str,
        done: &RevisionMeta,
    ) -> Result<(), Error> {
        let (mut db, link) = self.fenced(claim).await?;
        let entry = self.entry(&link.id, Source::Revision, None);
        take(&mut db, entry, &[Obs::listed(done)]).await?;
        let file = &link.drive_file;
        store::settle_pin(&mut db, file, id, "acked-unproven", self.now()).await?;
        self.queue_capture(&mut db, &link, id).await?;
        self.commit(db, "record the pin").await
    }

    async fn queue_capture(
        &self,
        db: &mut PgConnection,
        link: &Link,
        id: &str,
    ) -> Result<(), Error> {
        let now = self.now();
        store::enqueue_capture(db, &link.id, id, now, now + PUSH_DEADLINE_MS).await
    }

    /// Drive refuses the pin, and the revision is not pinned. Its limit has no
    /// error of its own (fact V), so a new count tells the two apart.
    async fn refused(
        &self,
        claim: &Claim,
        id: &str,
        error: DriveError,
        before: &Snapshot,
    ) -> Result<(), Error> {
        let budget = claim.budget(Phase::Job);
        let after = self.snapshot(&claim.link, budget, About::default()).await?;
        let (mut db, link) = self.fenced(claim).await?;
        let file = &link.drive_file;
        let earlier = self.count_pins(&mut db, file, before).await?;
        let counted = self.count_pins(&mut db, file, &after).await?;
        let (loss, why) = capture::refused(counted);
        let seen = json!({ "error": error.to_string(), "pinned_at_least_before": earlier,
            "pinned_at_least_after": counted });
        self.lose(&mut db, &link.id, id, loss, why, seen).await?;
        self.commit(db, "record a gap").await
    }
}
