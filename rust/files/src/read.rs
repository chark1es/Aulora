//! Authorized reads. A missing file and a refused one answer alike.

use crate::{Actor, Error, Files, Holder, ObjectStore, restore::why_gone, tx};
use sqlx::PgConnection;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub id: i64,
    pub parents: Vec<i64>,
    pub author: String,
    pub digest: Vec<u8>,
    pub length: i64,
    pub created_at: i64,
    /// False once retention has removed the bytes, or if they were lost.
    pub retained: bool,
    /// A restore couldn't bring the bytes back.
    pub lost: bool,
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

type RevisionRow = (i64, String, Vec<u8>, i64, i64, Vec<i64>, bool, bool);

fn revision(
    (id, author, digest, length, created_at, parents, retained, lost): RevisionRow,
) -> Revision {
    Revision {
        id,
        parents,
        author,
        digest,
        length,
        created_at,
        retained,
        lost,
    }
}

const REVISION: &str = "SELECT v.id, v.author, v.digest, v.length, v.created_at,
    ARRAY(SELECT parent_id FROM file_parents p WHERE p.revision_id=v.id
          ORDER BY parent_id) AS parents,
    EXISTS (SELECT FROM file_object_refs r WHERE r.revision_id=v.id) AS retained,
    EXISTS (SELECT FROM file_losses l WHERE l.revision_id=v.id) AS lost
    FROM file_revisions v WHERE v.file_id=$1";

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
        self.reader(&mut db, actor, file, false).await?;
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
        self.reader(&mut db, actor, file, false).await?;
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
        self.reader(&mut db, actor, file, false).await?;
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
        self.reader(&mut db, actor, file, false).await?;
        let rows = sqlx::query_as::<_, (i64, i64, i64, Option<String>)>(
            "SELECT id,base,tip,branch FROM file_conflicts WHERE file_id=$1 AND resolved_by IS NULL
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
        self.host.live(&mut db, actor, false).await?;
        let rows = sqlx::query_as::<_, (i64, String, i64, i64)>(
            "SELECT id,file_id,revision_id,conflict_id FROM file_jobs WHERE member=$1 ORDER BY id",
        )
        .bind(&actor.member)
        .fetch_all(&mut *db)
        .await?;
        let mut alerts = Vec::new();
        for (id, file_id, revision_id, conflict_id) in rows {
            if self.host.reads(&mut db, &file_id, &actor.member).await? {
                alerts.push(Alert {
                    id,
                    file_id,
                    revision_id,
                    conflict_id,
                });
            }
        }
        Ok(alerts)
    }

    /// A revision's bytes, verified against its digest before the first chunk.
    pub async fn bytes(
        &self,
        actor: &Actor,
        file: &str,
        revision: i64,
    ) -> Result<ByteStream<S>, Error> {
        let mut db = tx::snapshot(&self.pool).await?;
        self.reader(&mut db, actor, file, false).await?;
        let meta = one(&mut db, file, revision).await?;
        let key = sqlx::query_scalar::<_, String>(
            "SELECT object_key FROM file_object_refs WHERE revision_id=$1",
        )
        .bind(revision)
        .fetch_optional(&mut *db)
        .await?;
        let Some(key) = key else {
            return Err(why_gone(&mut db, revision).await?);
        };
        drop(db);
        Ok(ByteStream {
            data: self
                .load(&key, file, &meta.digest, meta.length)
                .await?
                .bytes,
            sent: 0,
            chunk: CHUNK,
            files: self.clone(),
            actor: actor.clone(),
            file: file.to_owned(),
        })
    }
}

/// Access is asked for again after this many bytes, unless a reader says otherwise.
const CHUNK: usize = 64 * 1024;

pub struct ByteStream<S> {
    data: Vec<u8>,
    sent: usize,
    chunk: usize,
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
    /// The length of the whole revision, or of the part that [`range`](Self::range)
    /// left.
    pub fn len(&self) -> usize {
        self.data.len() - self.sent
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Only the bytes from `start` up to `end`, before any was taken.
    pub fn range(mut self, start: usize, end: usize) -> Self {
        self.data.truncate(end);
        self.sent = start.min(self.data.len());
        self
    }

    pub fn chunk(mut self, bytes: usize) -> Self {
        self.chunk = bytes.max(1);
        self
    }

    /// Everything at once, for whoever works on the whole file.
    pub fn into_bytes(self) -> Vec<u8> {
        self.data
    }

    /// The next chunk, after checking that access still holds.
    pub async fn next(&mut self) -> Result<Option<&[u8]>, Error> {
        if self.sent >= self.data.len() {
            return Ok(None);
        }
        let mut db = tx::snapshot(&self.files.pool).await?;
        self.files
            .reader(&mut db, &self.actor, &self.file, false)
            .await?;
        let start = self.sent;
        self.sent = self.data.len().min(start + self.chunk);
        Ok(Some(&self.data[start..self.sent]))
    }
}
