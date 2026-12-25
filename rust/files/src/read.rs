//! Authorized reads. A missing file and a refused one answer alike.

use crate::{Actor, Error, Files, Holder, ObjectStore, tx};
use sqlx::PgConnection;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub id: i64,
    pub parents: Vec<i64>,
    pub author: String,
    pub digest: Vec<u8>,
    pub length: i64,
    pub created_at: i64,
    /// False once retention has removed the bytes.
    pub retained: bool,
}

/// An open sibling branch awaiting explicit resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub id: i64,
    pub base: i64,
    pub tip: i64,
    /// The push that displaced it, if this was recovered from Drive.
    pub branch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    pub id: i64,
    pub file_id: String,
    pub revision_id: i64,
    pub conflict_id: i64,
}

type RevisionRow = (i64, String, Vec<u8>, i64, i64, Vec<i64>, bool);

fn revision((id, author, digest, length, created_at, parents, retained): RevisionRow) -> Revision {
    Revision {
        id,
        parents,
        author,
        digest,
        length,
        created_at,
        retained,
    }
}

const REVISION: &str = "SELECT v.id, v.author, v.digest, v.length, v.created_at,
    ARRAY(SELECT parent_id FROM revision_parents p WHERE p.revision_id=v.id
          ORDER BY parent_id) AS parents,
    EXISTS (SELECT FROM object_refs r WHERE r.revision_id=v.id) AS retained
    FROM revisions v WHERE v.file_id=$1";

/// History pages hold this many revisions.
const PAGE: i64 = 100;

async fn one(db: &mut PgConnection, file: &str, id: i64) -> Result<Revision, Error> {
    sqlx::query_as::<_, RevisionRow>(&format!("{REVISION} AND v.id=$2"))
        .bind(file)
        .bind(id)
        .fetch_optional(db)
        .await?
        .map(revision)
        .ok_or(Error::Denied)
}

impl<S: ObjectStore> Files<S> {
    pub async fn head_for(&self, holder: &Holder, file: &str) -> Result<Revision, Error> {
        self.head(&holder.0, file).await
    }

    /// A revision's bytes, for a background job acting for `holder`.
    pub async fn bytes_for(
        &self,
        holder: &Holder,
        file: &str,
        revision: i64,
    ) -> Result<ByteStream<S>, Error> {
        self.bytes(&holder.0, file, revision).await
    }

    pub async fn head(&self, actor: &Actor, file: &str) -> Result<Revision, Error> {
        let mut db = tx::snapshot(&self.pool).await?;
        actor.access(&mut db, file, false).await?;
        let head = sqlx::query_scalar("SELECT revision_id FROM file_heads WHERE file_id=$1")
            .bind(file)
            .fetch_one(&mut *db)
            .await?;
        one(&mut db, file, head).await
    }

    pub async fn revision(
        &self,
        actor: &Actor,
        file: &str,
        revision: i64,
    ) -> Result<Revision, Error> {
        let mut db = tx::snapshot(&self.pool).await?;
        actor.access(&mut db, file, false).await?;
        one(&mut db, file, revision).await
    }

    /// Revisions after `after`, oldest first. Pass 0 for the start.
    pub async fn history(
        &self,
        actor: &Actor,
        file: &str,
        after: i64,
    ) -> Result<Vec<Revision>, Error> {
        let mut db = tx::snapshot(&self.pool).await?;
        actor.access(&mut db, file, false).await?;
        let query = format!("{REVISION} AND v.id>$2 ORDER BY v.id LIMIT $3");
        let rows = sqlx::query_as::<_, RevisionRow>(&query)
            .bind(file)
            .bind(after)
            .bind(PAGE)
            .fetch_all(&mut *db)
            .await?;
        Ok(rows.into_iter().map(revision).collect())
    }

    pub async fn conflicts(&self, actor: &Actor, file: &str) -> Result<Vec<Conflict>, Error> {
        let mut db = tx::snapshot(&self.pool).await?;
        actor.access(&mut db, file, false).await?;
        let rows = sqlx::query_as::<_, (i64, i64, i64, Option<String>)>(
            "SELECT id,base,tip,branch FROM conflicts WHERE file_id=$1 AND resolved_by IS NULL
             ORDER BY id",
        )
        .bind(file)
        .fetch_all(&mut *db)
        .await?;
        let conflict = |(id, base, tip, branch)| Conflict {
            id,
            base,
            tip,
            branch,
        };
        Ok(rows.into_iter().map(conflict).collect())
    }

    /// The actor's own alerts for files they can still read.
    pub async fn alerts(&self, actor: &Actor) -> Result<Vec<Alert>, Error> {
        let mut db = tx::snapshot(&self.pool).await?;
        let workspace = actor.live(&mut db, false).await?;
        let rows = sqlx::query_as::<_, (i64, String, i64, i64)>(
            "SELECT j.id,j.file_id,j.revision_id,j.conflict_id FROM file_jobs j
             JOIN files f ON f.id=j.file_id AND f.workspace=$2
             JOIN file_grants g ON g.file_id=j.file_id AND g.member=j.member
             WHERE j.member=$1 AND g.revoked_at IS NULL ORDER BY j.id",
        )
        .bind(&actor.member)
        .bind(&workspace)
        .fetch_all(&mut *db)
        .await?;
        let alert = |(id, file_id, revision_id, conflict_id)| Alert {
            id,
            file_id,
            revision_id,
            conflict_id,
        };
        Ok(rows.into_iter().map(alert).collect())
    }

    /// A revision's bytes, verified against its digest before the first chunk.
    pub async fn bytes(
        &self,
        actor: &Actor,
        file: &str,
        revision: i64,
    ) -> Result<ByteStream<S>, Error> {
        let mut db = tx::snapshot(&self.pool).await?;
        actor.access(&mut db, file, false).await?;
        let meta = one(&mut db, file, revision).await?;
        let key = sqlx::query_scalar::<_, String>(
            "SELECT object_key FROM object_refs WHERE revision_id=$1",
        )
        .bind(revision)
        .fetch_optional(&mut *db)
        .await?
        .ok_or(Error::Gone)?;
        drop(db);
        Ok(ByteStream {
            data: self.load(&key, file, &meta.digest, meta.length).await?.0,
            sent: 0,
            files: self.clone(),
            actor: actor.clone(),
            file: file.to_owned(),
        })
    }
}

const CHUNK: usize = 64 * 1024;

pub struct ByteStream<S> {
    data: Vec<u8>,
    sent: usize,
    files: Files<S>,
    actor: Actor,
    file: String,
}

// Never the bytes.
impl<S> std::fmt::Debug for ByteStream<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ByteStream")
            .field("sent", &self.sent)
            .finish_non_exhaustive()
    }
}

impl<S: ObjectStore> ByteStream<S> {
    /// The next chunk, after checking that access still holds.
    pub async fn next(&mut self) -> Result<Option<&[u8]>, Error> {
        if self.sent >= self.data.len() {
            return Ok(None);
        }
        let mut db = tx::snapshot(&self.files.pool).await?;
        self.actor.access(&mut db, &self.file, false).await?;
        let start = self.sent;
        self.sent = self.data.len().min(start + CHUNK);
        Ok(Some(&self.data[start..self.sent]))
    }
}
