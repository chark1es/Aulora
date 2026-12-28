//! D17's cleanup: whether a pin Aulora asked for could ever be taken back with
//! its revision. On a live grant the answer is always no, since nothing there
//! proves whose pin it is, and this says so in the audit. A `Drive` cannot delete
//! a revision at all. Only an adapter made of synthetic files can, and only a
//! build with the `synthetic` feature knows of one.

use super::{Engine, access::unusable};
use crate::{
    Drive, Error,
    rules::capture::{self, Pinned},
    store::{self, Link},
};
use aulora_files::{Host, ObjectStore};
use sqlx::{PgConnection, Row};

/// What the journal has on one pin.
struct Case {
    file: String,
    revision: String,
    #[cfg_attr(not(feature = "synthetic"), allow(dead_code))]
    link: Link,
    facts: Pinned,
}

const CASES: &str = "SELECT p.drive_file_id, p.revision_id, p.link_id, p.state='owned' AS owned,
      NOT p.prior AND p.settled_at IS NOT NULL AND p.asked>0 AS journalled,
      EXISTS (SELECT FROM drive_captures c JOIN file_object_refs r ON r.revision_id=c.captured
        WHERE c.link_id=p.link_id AND c.revision_id=p.revision_id) AS stored,
      EXISTS (SELECT FROM drive_captures c JOIN file_events e ON e.revision_id=c.captured
        JOIN file_conflicts b ON b.id=e.conflict_id AND b.branch=c.branch
        WHERE c.link_id=p.link_id AND c.revision_id=p.revision_id
        AND b.resolved_by IS NOT NULL) AS resolved
    FROM drive_pins p WHERE p.gone_at IS NULL AND p.state<>'intended'
      AND ($1::text IS NULL OR p.drive_file_id=$1) ORDER BY 1,2";

async fn cases(
    host: &dyn Host,
    db: &mut PgConnection,
    file: Option<&str>,
) -> Result<Vec<Case>, Error> {
    let rows = sqlx::query(CASES).bind(file).fetch_all(&mut *db).await?;
    let mut cases = Vec::new();
    for row in rows {
        let link = store::load_link(db, row.try_get("link_id")?).await?;
        let revision: String = row.try_get("revision_id")?;
        let newest = store::newest_head(db, &link.id, i64::MAX).await?;
        cases.push(Case {
            file: row.try_get("drive_file_id")?,
            facts: Pinned {
                owned: row.try_get("owned")?,
                journalled: row.try_get("journalled")?,
                stored: row.try_get("stored")?,
                resolved: row.try_get("resolved")?,
                displaced: newest.is_some_and(|seen| seen.revision != revision),
                authorized: unusable(host, db, &link).await?.is_none(),
            },
            revision,
            link,
        });
    }
    Ok(cases)
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Go over every pin and note, once each, why it stays. Returns how many
    /// decisions were new. Nothing is asked of Drive.
    pub async fn audit_pins(&self) -> Result<usize, Error> {
        let mut db = self.pool.acquire().await?;
        let mut new = 0;
        for case in cases(self.files.host(), &mut db, None).await? {
            if let Err(why) = capture::deletable(&case.facts) {
                let at = self.now();
                let added = store::audit_pin(&mut db, &case.file, &case.revision, why, at).await?;
                new += usize::from(added);
            }
        }
        Ok(new)
    }
}

/// An adapter to synthetic files, which can take a revision out of a history. No
/// adapter to a live Drive may implement it.
#[cfg(feature = "synthetic")]
pub trait SyntheticDrive: Drive {
    fn delete_revision(
        &self,
        call: &crate::Call,
        file: &str,
        revision: &str,
    ) -> impl Future<Output = crate::Reply<()>> + Send;
}

#[cfg(feature = "synthetic")]
impl<D: SyntheticDrive, S: ObjectStore> Engine<D, S> {
    /// Pretend that a pin was proven to be Aulora's (RT7). Nothing on a live grant
    /// can prove that.
    pub async fn inject_ownership(&self, file: &str, revision: &str) -> Result<(), Error> {
        let mut db = self.begin().await?;
        sqlx::query("SET LOCAL aulora.synthetic='on'")
            .execute(&mut *db)
            .await?;
        sqlx::query(
            "UPDATE drive_pins SET state='owned', reason=NULL
             WHERE drive_file_id=$1 AND revision_id=$2",
        )
        .bind(file)
        .bind(revision)
        .execute(&mut *db)
        .await?;
        self.commit(db, "inject ownership").await
    }

    /// Delete each revision for which every condition of D17 holds. Returns how
    /// many slots that freed.
    pub async fn clean_up(&self, file: &str) -> Result<usize, Error> {
        self.audit_pins().await?;
        let mut db = self.pool.acquire().await?;
        let found = cases(self.files.host(), &mut db, Some(file)).await?;
        drop(db);
        let mut freed = 0;
        for case in found {
            if capture::deletable(&case.facts).is_ok() {
                freed += usize::from(self.delete_one(&case).await?);
            }
        }
        Ok(freed)
    }

    async fn delete_one(&self, case: &Case) -> Result<bool, Error> {
        use super::call::{point, request};
        // Asked again right before, and journalled: a replay settles by ID.
        let mut db = self.begin().await?;
        store::lock_ledger(&mut db, &case.link.id).await?;
        let now = cases(self.files.host(), &mut db, Some(&case.file)).await?;
        let still = now.iter().find(|c| c.revision == case.revision);
        if still.is_none_or(|c| capture::deletable(&c.facts).is_err()) {
            db.rollback().await?;
            return Ok(false);
        }
        sqlx::query(
            "UPDATE drive_pins SET deleting_at=coalesce(deleting_at,$3)
             WHERE drive_file_id=$1 AND revision_id=$2",
        )
        .bind(&case.file)
        .bind(&case.revision)
        .bind(self.now())
        .execute(&mut *db)
        .await?;
        self.commit(db, "journal the deletion").await?;
        let call = request(&case.link);
        let request = self
            .drive
            .inner
            .delete_revision(&call, &case.file, &case.revision);
        match self.once(point!("delete revision"), request).await {
            // Gone already: an earlier attempt's answer was lost.
            Ok(()) | Err(crate::DriveError::NotFound) => {}
            Err(_) => return Ok(false),
        }
        let mut db = self.begin().await?;
        let now = self.now();
        store::mark_pin_gone(&mut db, &case.file, &case.revision, now).await?;
        store::audit_pin(&mut db, &case.file, &case.revision, "deleted", now).await?;
        self.commit(db, "record the deletion").await?;
        Ok(true)
    }
}
