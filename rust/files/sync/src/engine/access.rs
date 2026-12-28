//! Rechecked on each job: the grant, the holder's export rights, the audience
//! and Drive's capabilities. No other grant is ever borrowed.

use super::{
    Engine,
    call::{Budget, point, request},
    worker::Claim,
};
use crate::{
    Drive, DriveError, Error,
    store::{self, Link, LinkState},
};
use aulora_files::ObjectStore;
use sqlx::PgConnection;

/// The stop reason that approval clears.
pub(crate) const AUDIENCE: &str = "the file's audience changed: review it";

pub(crate) const DISCONNECTED: &str = "the grant was disconnected";
/// Consent alone brings back no file: each has to be picked again.
pub(crate) const PICK_AGAIN: &str = "pick this file again in Drive to go on";
const NOT_EDITOR: &str = "the grant holder can no longer edit the file";
const TRASHED: &str = "the Drive file is in the trash";
const MOVED: &str = "the Drive file moved";
const READ_ONLY: &str = "Drive does not allow changes";
const GONE: &str = "the Drive file is gone or no longer shared";
const LOST: &str = "access to the Drive file was lost";
/// What a person can put right in Drive or in Aulora, and then ask to go on.
pub(crate) const RESUMABLE: [&str; 9] = [
    NOT_EDITOR,
    TRASHED,
    MOVED,
    READ_ONLY,
    GONE,
    LOST,
    "access was lost",
    "the grant holder lost access to the file",
    "the grant holder can no longer read the file",
];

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

/// Why a link just read may not use its holder's grant, if anything.
pub(crate) async fn unusable(
    db: &mut PgConnection,
    link: &Link,
) -> Result<Option<&'static str>, Error> {
    if link.grant_revoked {
        return Ok(Some(DISCONNECTED));
    }
    if store::has_halt(db, &link.id, PICK_AGAIN).await? {
        return Ok(Some(PICK_AGAIN));
    }
    if !can_export(db, &link.file, &link.holder).await? {
        return Ok(Some(NOT_EDITOR));
    }
    Ok(None)
}

/// Why no bytes may cross a link just read, if anything. Everything here can
/// change while a job runs, so whatever acts on it asks under the link's lock.
pub(crate) async fn barred(
    db: &mut PgConnection,
    link: &Link,
) -> Result<Option<&'static str>, Error> {
    if let Some(why) = unusable(db, link).await? {
        return Ok(Some(why));
    }
    let changed = audience(db, &link.file).await? != link.audience;
    Ok(changed.then_some(AUDIENCE))
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Why this link may not be worked on now, if anything.
    pub(crate) async fn refusal(
        &self,
        link: &Link,
        budget: Budget<'_>,
        writing: bool,
    ) -> Result<Option<&'static str>, Error> {
        let mut db = self.pool.acquire().await?;
        let now = store::load_link(&mut db, &link.id).await?;
        if let Some(why) = barred(&mut db, &now).await? {
            return Ok(Some(why));
        }
        drop(db);
        let call = request(link);
        // With the parameter, whatever the link says: a file that has moved to a
        // shared drive is not found without it, and would look deleted.
        let found = self
            .call(budget, point!("metadata"), || {
                self.drive.metadata(&call, &link.drive_file, true)
            })
            .await;
        Ok(match found {
            Ok(file) if file.trashed => Some(TRASHED),
            Ok(file) if file.drive_id != link.drive_id => Some(MOVED),
            Ok(file) if file.google_native => Some("the Drive file is a Google document"),
            Ok(file) if writing && !file.can_modify => Some(READ_ONLY),
            Ok(_) => None,
            Err(Error::Drive(error)) => Some(lost(error).ok_or(error)?),
            Err(error) => return Err(error),
        })
    }

    /// Stop the link visibly, keeping the pair.
    pub(crate) async fn stop(&self, claim: &Claim, reason: &str) -> Result<(), Error> {
        let (mut db, link) = self.fenced(claim).await?;
        store::halt(&mut db, &link.id, LinkState::Stopped, reason, self.now()).await?;
        self.commit(db, "stop the link").await
    }
}

/// The replies that mean the link cannot go on at all.
pub(crate) fn lost(error: DriveError) -> Option<&'static str> {
    match error {
        DriveError::NotFound => Some(GONE),
        DriveError::Denied => Some(LOST),
        _ => None,
    }
}
