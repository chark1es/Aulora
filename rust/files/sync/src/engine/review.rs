//! What a person decides about a gap: that an uncertain write was looked at (G8),
//! that the lost bytes are here after all, or that they are gone. The gap stays as
//! it is, and the decision is added beside it.

use super::Engine;
use crate::{
    Drive, Error,
    rules::session::{Event, State},
    store::{self, Link},
};
use aulora_files::{Actor, Attach, Capture, Holder, ObjectStore, Receipt, Step};
use sqlx::PgConnection;

/// A gap as a decision needs it.
struct Gap {
    id: i64,
    operation: Option<String>,
    revision: Option<String>,
    reason: String,
    detail: String,
}

async fn gap(db: &mut PgConnection, link: &str, id: i64) -> Result<Gap, Error> {
    let row = sqlx::query_as::<_, (Option<String>, Option<String>, String, String)>(
        "SELECT operation,revision_id,reason,detail FROM drive_gaps WHERE id=$1 AND link_id=$2",
    )
    .bind(id)
    .bind(link)
    .fetch_optional(db)
    .await?;
    let (operation, revision, reason, detail) = row.ok_or(Error::Invalid("unknown gap"))?;
    Ok(Gap {
        id,
        operation,
        revision,
        reason,
        detail,
    })
}

async fn decide(
    db: &mut PgConnection,
    gap: i64,
    member: &str,
    decision: &str,
    revision: Option<i64>,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_reviews(gap_id,member,decision,revision,at) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(gap)
    .bind(member)
    .bind(decision)
    .bind(revision)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// An editor has looked at an uncertain write (G8). That proves nothing about
    /// it, and nothing is assumed: the pair stays, the halt ends, and a pull then
    /// finds out like any other what Drive has now. If those are the queued bytes,
    /// both sides converge. If Drive never took them, the save is pushed again. If
    /// it has something else, that is a conflict like any other.
    ///
    /// Refused while an inspection of that write is still going on.
    pub async fn review(&self, actor: &Actor, link: &str, id: i64) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let found = self.editable(&mut db, actor, link).await?;
        drop(db);
        let mut db = self.begin().await?;
        aulora_files::lock_file(&mut db, &found.file).await?;
        store::lock_ledger(&mut db, &found.id).await?;
        let gap = gap(&mut db, &found.id, id).await?;
        let refused = match &gap.operation {
            _ if gap.reason != "G8" => Some("only an uncertain write is reviewed"),
            Some(operation) if store::inspecting(&mut db, operation).await? => {
                Some("what this write replaced is still being recovered")
            }
            _ => None,
        };
        if let Some(why) = refused {
            db.rollback().await?;
            return Err(Error::Invalid(why));
        }
        let at = self.now();
        decide(&mut db, gap.id, &actor.member, "reviewed", None, at).await?;
        if let Some(operation) = &gap.operation {
            self.settle_reviewed(&mut db, &found, operation).await?;
        }
        // One halt may stand for several writes with the same doubt.
        if !store::doubted_still(&mut db, &found.id, &gap.detail).await? {
            store::lift(&mut db, &found.id, &format!("G8: {}", gap.detail), at).await?;
        }
        store::account(&mut db, &found.id, at).await?;
        self.queue_pull(&mut db, &found.id).await?;
        self.commit(db, "review an uncertain write").await
    }

    /// Its session gets no more queries, and stays watched. What matched it may count as
    /// held from here on, which `account` sees to.
    async fn settle_reviewed(
        &self,
        db: &mut PgConnection,
        link: &Link,
        operation: &str,
    ) -> Result<(), Error> {
        let push = store::load_push(db, operation).await?;
        let Some(session) = &push.session else {
            return Ok(());
        };
        let row = store::load_session(db, session).await?;
        if row.state == State::Outstanding {
            store::advance(db, session, Event::Reviewed).await?;
        }
        if !store::under_review(db, operation).await? {
            let hold = aulora_files::Hold::PendingDelivery;
            aulora_files::release_in(db, &link.file, hold, operation).await?;
        }
        Ok(())
    }

    /// An editor accepts that a version is lost. The gap stays on record.
    pub async fn acknowledge(&self, actor: &Actor, link: &str, id: i64) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let found = self.editable(&mut db, actor, link).await?;
        drop(db);
        let mut db = self.begin().await?;
        store::lock_ledger(&mut db, &found.id).await?;
        let gap = gap(&mut db, &found.id, id).await?;
        if gap.reason == "G8" {
            db.rollback().await?;
            return Err(Error::Invalid("an uncertain write needs a review"));
        }
        decide(
            &mut db,
            gap.id,
            &actor.member,
            "acknowledged",
            None,
            self.now(),
        )
        .await?;
        self.commit(db, "acknowledge a loss").await
    }

    /// An editor has the bytes that could not be recovered. They go where the
    /// capture would have gone, if they are the revision's by its MD5 and size.
    pub async fn supply(
        &self,
        actor: &Actor,
        link: &str,
        id: i64,
        bytes: &[u8],
    ) -> Result<Receipt, Error> {
        let mut db = self.pool.acquire().await?;
        let found = self.editable(&mut db, actor, link).await?;
        let gap = gap(&mut db, &found.id, id).await?;
        let revision = gap.revision.clone();
        let revision = revision.ok_or(Error::Invalid("this gap is about no one version"))?;
        let lost = store::lost_revision(&mut db, &found.id, &revision).await?;
        drop(db);
        let lost = lost.ok_or(Error::Invalid("this version is not missing"))?;
        if lost.md5.is_none() {
            let why = "Drive has not said yet which bytes this version has";
            return Err(Error::Invalid(why));
        }
        let supplied = (self.drive.of(bytes), bytes.len() as u64);
        if !lost.has(&supplied) {
            return Err(Error::Invalid("these are not that version's bytes"));
        }
        let command = Capture {
            file: found.file.clone(),
            save: format!("capture:supplied{id}"),
            link: found.id.clone(),
            drive_file: found.drive_file.clone(),
            remote_revision: revision.clone(),
            branch: gap
                .operation
                .clone()
                .unwrap_or(format!("link:{}", found.id)),
            base: lost.base,
            after: None,
        };
        let attach = Supplied {
            link: &found.id,
            revision: &revision,
            bytes: supplied,
            gap: gap.id,
            member: &actor.member,
            at: self.now(),
        };
        // As the editor themselves: their membership and grant are checked again.
        let editor = Holder::new(&actor.member);
        match self.files.capture(&editor, command, bytes, &attach).await {
            Err(aulora_files::Error::Moved) => Err(Error::Invalid(
                "this version is not missing any more, or Drive says that it has other bytes",
            )),
            done => Ok(done?),
        }
    }
}

/// The rows that go with supplied bytes.
struct Supplied<'a> {
    link: &'a str,
    revision: &'a str,
    /// Their MD5 and size.
    bytes: (String, u64),
    gap: i64,
    member: &'a str,
    at: i64,
}

impl Supplied<'_> {
    /// Under the link's lock the version is still missing, and these are still its bytes. Drive
    /// may have said something else since they were looked at.
    async fn check(&self, db: &mut PgConnection) -> Result<(), Error> {
        store::lock_ledger(db, self.link).await?;
        let lost = store::lost_revision(db, self.link, self.revision).await?;
        match lost.is_some_and(|lost| lost.has(&self.bytes)) {
            true => Ok(()),
            false => Err(Error::Stale),
        }
    }

    async fn write(&self, db: &mut PgConnection, receipt: &Receipt) -> Result<(), Error> {
        store::set_held(db, self.link, self.revision, receipt.revision).await?;
        let kept = Some(receipt.revision);
        decide(db, self.gap, self.member, "supplied", kept, self.at).await?;
        store::account(db, self.link, self.at).await
    }
}

impl Attach for Supplied<'_> {
    fn lock<'a>(&'a self, db: &'a mut PgConnection) -> Step<'a> {
        Box::pin(async move { self.check(db).await.map_err(super::pull::log_error) })
    }

    fn record<'a>(&'a self, db: &'a mut PgConnection, receipt: &'a Receipt) -> Step<'a> {
        Box::pin(async move {
            let written = self.write(db, receipt).await;
            written.map_err(super::pull::log_error)
        })
    }
}
