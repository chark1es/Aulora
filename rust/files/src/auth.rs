//! Who is asking. The [`Host`](crate::Host) proves it.

use crate::{Error, Files, Format, ObjectStore};
use sqlx::{AssertSqlSafe, PgConnection};

#[derive(Clone)]
pub struct Actor {
    pub member: String,
    /// What the host knows the session by. Empty for a background job.
    credential: Vec<u8>,
    /// The session's retry epoch, as the server issues it. A new command has to
    /// carry the same one.
    pub epoch: i64,
}

impl Actor {
    /// The host checks the credential in every transaction. An empty one names no
    /// session, so give a request's actor one that is not empty.
    pub fn new(member: impl Into<String>, credential: Vec<u8>, epoch: i64) -> Self {
        Self {
            member: member.into(),
            credential,
            epoch,
        }
    }

    pub fn credential(&self) -> &[u8] {
        &self.credential
    }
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
        Self(Actor::new(member, Vec::new(), 0))
    }

    /// The same for the host's own checks.
    pub fn actor(&self) -> &Actor {
        &self.0
    }
}

/// What the host allows, and what the file is.
pub(crate) struct Allowed {
    pub workspace: String,
    pub format: Format,
}

impl<S: ObjectStore> Files<S> {
    /// Fails unless the session and its member are live, before anything is
    /// done on their behalf that reads no file.
    pub async fn verify(&self, actor: &Actor) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        self.host.live(&mut db, actor, false).await.map(drop)
    }

    /// Any access reads. A missing file and a refused one look the same.
    pub(crate) async fn reader(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        file: &str,
        lock: bool,
    ) -> Result<(Allowed, bool), Error> {
        let access = self.host.access(db, actor, file, lock).await?;
        let share = if lock { " FOR KEY SHARE" } else { "" };
        let format = sqlx::query_scalar::<_, String>(AssertSqlSafe(format!(
            "SELECT format FROM files WHERE id=$1 AND workspace=$2{share}"
        )))
        .bind(file)
        .bind(&access.workspace)
        .fetch_optional(db)
        .await?
        .ok_or(Error::Denied)?;
        let allowed = Allowed {
            workspace: access.workspace,
            format: Format::parse(&format).ok_or(Error::Denied)?,
        };
        Ok((allowed, access.editor))
    }

    pub(crate) async fn editor(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        file: &str,
        lock: bool,
    ) -> Result<Allowed, Error> {
        match self.reader(db, actor, file, lock).await? {
            (allowed, true) => Ok(allowed),
            (_, false) => Err(Error::Denied),
        }
    }
}
