//! Rechecked on each job: the grant, the holder's export rights, the audience
//! and Drive's capabilities. No other grant is ever borrowed.

use super::{
    Engine,
    call::{Budget, point, request},
};
use crate::{
    Drive, DriveError, Error,
    store::{self, Link, LinkState},
};
use aulora_files::ObjectStore;
use sqlx::PgConnection;

/// The stop reason that approval clears.
pub(crate) const AUDIENCE: &str = "the file's audience changed: review it";

/// Who reads and edits the Aulora file, as JSON: two audiences never encode
/// alike, whatever a member is called.
pub(crate) async fn audience(db: &mut PgConnection, file: &str) -> Result<String, Error> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce(json_agg(json_build_array(member, editor) ORDER BY member)::text, '[]')
         FROM file_grants WHERE file_id=$1 AND revoked_at IS NULL",
    )
    .bind(file)
    .fetch_one(db)
    .await?)
}

pub(crate) async fn can_export(
    db: &mut PgConnection,
    file: &str,
    holder: &str,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM file_grants g JOIN members m ON m.name=g.member
         WHERE g.file_id=$1 AND g.member=$2 AND g.editor AND g.revoked_at IS NULL
         AND m.revoked_at IS NULL)",
    )
    .bind(file)
    .bind(holder)
    .fetch_one(db)
    .await?)
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Why this link may not be worked on now, if anything.
    pub(crate) async fn refusal(
        &self,
        link: &Link,
        budget: Budget,
        writing: bool,
    ) -> Result<Option<&'static str>, Error> {
        if link.grant_revoked {
            return Ok(Some("the grant was disconnected"));
        }
        let mut db = self.pool.acquire().await?;
        if !can_export(&mut db, &link.file, &link.holder).await? {
            return Ok(Some("the grant holder can no longer edit the file"));
        }
        if audience(&mut db, &link.file).await? != link.audience {
            return Ok(Some(AUDIENCE));
        }
        drop(db);
        let call = request(link);
        let found = self
            .call(budget, point!("metadata"), || {
                self.drive.metadata(&call, &link.drive_file, link.shared())
            })
            .await;
        Ok(match found {
            Ok(file) if file.trashed => Some("the Drive file is in the trash"),
            Ok(file) if file.drive_id != link.drive_id => Some("the Drive file moved"),
            Ok(file) if file.google_native => Some("the Drive file is a Google document"),
            Ok(file) if writing && !file.can_modify => Some("Drive does not allow changes"),
            Ok(_) => None,
            Err(Error::Drive(error)) => Some(lost(error).ok_or(error)?),
            Err(error) => return Err(error),
        })
    }

    /// Stop the link visibly, keeping the pair.
    pub(crate) async fn stop(
        &self,
        link: &Link,
        generation: i64,
        reason: &str,
    ) -> Result<(), Error> {
        let mut db = self.begin().await?;
        store::lock_link(&mut db, &link.id, generation).await?;
        store::halt(&mut db, &link.id, LinkState::Stopped, reason).await?;
        self.commit(db, "stop the link").await
    }
}

/// The replies that mean the link cannot go on at all.
pub(crate) fn lost(error: DriveError) -> Option<&'static str> {
    match error {
        DriveError::NotFound => Some("the Drive file is gone or no longer shared"),
        DriveError::Denied => Some("access to the Drive file was lost"),
        _ => None,
    }
}
