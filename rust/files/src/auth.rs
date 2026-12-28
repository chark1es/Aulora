//! Who is asking. The server's `Session` only answers for its one channel and
//! hides its token hash, so this reads the same tables itself. See README.

use crate::{Error, Format};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};

#[derive(Clone)]
pub struct Actor {
    pub member: String,
    token_hash: Vec<u8>,
    /// The session's retry epoch, as the server issues it.
    pub epoch: i64,
}

/// A background job's authority for a grant holder, such as a sync worker's.
/// It has no session, and only the import, capture and read paths take it: membership
/// and the file grant are checked, and locked, as for a session.
///
/// It cannot save, or create, resolve or stage. The same call compiles for an
/// [`Actor`], so it is the type that is refused:
///
/// ```compile_fail,E0308
/// # use aulora_files::{Actor, Files, Holder, S3, Save};
/// fn saves(files: &Files<S3>, holder: &Holder, save: Save) {
///     let _ = files.save(holder, save, b"");
/// }
/// ```
/// ```no_run
/// # use aulora_files::{Actor, Files, Holder, S3, Save};
/// fn saves(files: &Files<S3>, actor: &Actor, save: Save) {
///     let _ = files.save(actor, save, b"");
/// }
/// ```
#[derive(Clone)]
pub struct Holder(pub(crate) Actor);

impl Holder {
    pub fn new(member: &str) -> Self {
        Self(Actor {
            member: member.to_owned(),
            token_hash: Vec::new(),
            epoch: 0,
        })
    }
}

pub(crate) struct Access {
    pub workspace: String,
    pub format: Format,
    pub editor: bool,
}

const EPOCH: &str = "floor(extract(epoch FROM expires))::bigint";

impl Actor {
    pub async fn authenticate(pool: &PgPool, token: &str) -> Result<Self, Error> {
        let token_hash = Sha256::digest(token).to_vec();
        let row = sqlx::query_as::<_, (String, i64)>(&format!(
            "SELECT s.member, {EPOCH} FROM sessions s JOIN members m ON m.name=s.member
             WHERE token_hash=$1 AND s.revoked_at IS NULL AND m.revoked_at IS NULL
             AND expires>clock_timestamp()"
        ))
        .bind(&token_hash)
        .fetch_optional(pool)
        .await?;
        let (member, epoch) = row.ok_or(Error::Denied)?;
        Ok(Self {
            member,
            token_hash,
            epoch,
        })
    }

    /// Fails unless the session and its member are live, before anything is
    /// done on their behalf that reads no file.
    pub async fn verify(&self, pool: &PgPool) -> Result<(), Error> {
        let mut db = pool.acquire().await?;
        self.live(&mut db, false).await.map(drop)
    }

    /// The workspace of a live session and member. Locks sessions, then
    /// members, when `lock` is set.
    pub(crate) async fn live(&self, db: &mut PgConnection, lock: bool) -> Result<String, Error> {
        let share = if lock { " FOR SHARE" } else { "" };
        if !self.token_hash.is_empty() {
            self.session(db, share).await?;
        }
        sqlx::query_scalar(&format!(
            "SELECT workspace FROM members WHERE name=$1 AND revoked_at IS NULL{share}"
        ))
        .bind(&self.member)
        .fetch_optional(db)
        .await?
        .ok_or(Error::Denied)
    }

    async fn session(&self, db: &mut PgConnection, share: &str) -> Result<(), Error> {
        sqlx::query(&format!(
            "SELECT 1 FROM sessions WHERE token_hash=$1 AND member=$2 AND revoked_at IS NULL
             AND expires>clock_timestamp() AND {EPOCH}=$3{share}"
        ))
        .bind(&self.token_hash)
        .bind(&self.member)
        .bind(self.epoch)
        .fetch_optional(db)
        .await?
        .map(drop)
        .ok_or(Error::Denied)
    }

    /// Any grant reads. A missing file and a missing grant look the same.
    pub(crate) async fn access(
        &self,
        db: &mut PgConnection,
        file: &str,
        lock: bool,
    ) -> Result<Access, Error> {
        let workspace = self.live(db, lock).await?;
        let (key_share, share) = if lock {
            (" FOR KEY SHARE", " FOR SHARE")
        } else {
            ("", "")
        };
        let format = sqlx::query_scalar::<_, String>(&format!(
            "SELECT format FROM files WHERE id=$1 AND workspace=$2{key_share}"
        ))
        .bind(file)
        .bind(&workspace)
        .fetch_optional(&mut *db)
        .await?
        .ok_or(Error::Denied)?;
        let editor = sqlx::query_scalar::<_, bool>(&format!(
            "SELECT editor FROM file_grants WHERE file_id=$1 AND member=$2
             AND revoked_at IS NULL{share}"
        ))
        .bind(file)
        .bind(&self.member)
        .fetch_optional(db)
        .await?
        .ok_or(Error::Denied)?;
        Ok(Access {
            workspace,
            format: Format::parse(&format).ok_or(Error::Denied)?,
            editor,
        })
    }

    pub(crate) async fn editor(
        &self,
        db: &mut PgConnection,
        file: &str,
        lock: bool,
    ) -> Result<Access, Error> {
        let access = self.access(db, file, lock).await?;
        if access.editor {
            Ok(access)
        } else {
            Err(Error::Denied)
        }
    }
}

/// An administrator's primitive, like the server's `revoke_access`.
pub async fn revoke_grant(pool: &PgPool, file: &str, member: &str) -> Result<(), Error> {
    let revoked = sqlx::query(
        "UPDATE file_grants SET revoked_at=clock_timestamp() WHERE file_id=$1 AND member=$2",
    )
    .bind(file)
    .bind(member)
    .execute(pool)
    .await?;
    // A typo must not read as a successful revocation.
    if revoked.rows_affected() == 0 {
        return Err(Error::Denied);
    }
    Ok(())
}
