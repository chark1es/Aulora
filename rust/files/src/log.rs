//! Writes to a file's log: its head, revisions, references and events.

use crate::{CHANNEL, Change, Error, Files, ObjectStore, Staged, commit::Publication};
use sqlx::PgConnection;

/// A revision about to be appended.
pub(crate) struct Append<'a> {
    pub file: &'a str,
    pub key: &'a str,
    pub digest: &'a [u8],
    pub length: i64,
    pub parents: &'a [i64],
    pub forked_from: Option<i64>,
}

impl<'a> Append<'a> {
    pub(crate) fn staged(file: &'a str, staged: &'a Staged, parents: &'a [i64]) -> Self {
        Self {
            file,
            key: &staged.key,
            digest: &staged.digest,
            length: staged.length,
            parents,
            forked_from: None,
        }
    }
}

/// Lock a file's head and return it. The lock is an update, so under
/// `SERIALIZABLE` a transaction whose snapshot predates another holder's commit
/// fails here and retries. A row lock alone would let it read old rows.
pub(crate) async fn lock_head(db: &mut PgConnection, file: &str) -> Result<i64, Error> {
    sqlx::query_scalar(
        "UPDATE file_heads SET generation=generation+1 WHERE file_id=$1 RETURNING revision_id",
    )
    .bind(file)
    .fetch_optional(db)
    .await?
    .ok_or(Error::Denied)
}

pub(crate) async fn set_head(
    db: &mut PgConnection,
    file: &str,
    revision: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO file_heads(file_id,revision_id) VALUES ($1,$2)
         ON CONFLICT (file_id) DO UPDATE SET revision_id=excluded.revision_id",
    )
    .bind(file)
    .bind(revision)
    .execute(db)
    .await?;
    Ok(())
}

impl<S: ObjectStore> Files<S> {
    /// Append to a file's stream. Its head row orders commits, so sequence numbers
    /// are gapless in commit order.
    pub(crate) async fn event(
        &self,
        db: &mut PgConnection,
        workspace: &str,
        file: &str,
        kind: &'static str,
        revision: i64,
        conflict: Option<i64>,
    ) -> Result<(), Error> {
        let seq = sqlx::query_scalar::<_, i64>(
            "INSERT INTO file_streams VALUES ($1,$2,1)
         ON CONFLICT (workspace,stream_id) DO UPDATE SET head=file_streams.head+1
         RETURNING head",
        )
        .bind(workspace)
        .bind(file)
        .fetch_one(&mut *db)
        .await?;
        sqlx::query("INSERT INTO file_events VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(workspace)
            .bind(file)
            .bind(seq)
            .bind(kind)
            .bind(revision)
            .bind(conflict)
            .execute(&mut *db)
            .await?;
        sqlx::query("SELECT pg_notify($1,'')")
            .bind(CHANNEL)
            .execute(&mut *db)
            .await?;
        let change = Change {
            workspace,
            file,
            kind,
            revision,
            conflict,
        };
        self.host.announce(db, change).await
    }

    /// Turn the live, unclaimed, verified stage of exactly this command into a
    /// live object.
    pub(crate) async fn consume(
        &self,
        db: &mut PgConnection,
        publication: &Publication<'_>,
        file: &str,
        staged: &Staged,
    ) -> Result<(), Error> {
        // Lock first: the wait for the row may outlast the lease.
        let lease_until = sqlx::query_scalar::<_, i64>(
            "SELECT lease_until FROM file_objects WHERE key=$1 FOR UPDATE",
        )
        .bind(&staged.key)
        .fetch_optional(&mut *db)
        .await?;
        if lease_until.is_none_or(|until| until <= self.clock.now_ms()) {
            return Err(Error::StageLost);
        }
        let taken = sqlx::query(
            "UPDATE file_objects SET state='live' WHERE key=$1 AND file_id=$2 AND member=$3
             AND payload=$4 AND digest=$5 AND state='verified'",
        )
        .bind(&staged.key)
        .bind(file)
        .bind(&publication.actor.member)
        .bind(&publication.payload)
        .bind(&staged.digest)
        .execute(db)
        .await?;
        if taken.rows_affected() == 1 {
            Ok(())
        } else {
            Err(Error::StageLost)
        }
    }

    pub(crate) async fn append(
        &self,
        db: &mut PgConnection,
        publication: &Publication<'_>,
        new: &Append<'_>,
    ) -> Result<i64, Error> {
        let revision = sqlx::query_scalar::<_, i64>(
            "INSERT INTO file_revisions(file_id,author,save_id,object_key,digest,length,created_at,
             forked_from) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id",
        )
        .bind(new.file)
        .bind(&publication.actor.member)
        .bind(publication.command.save())
        .bind(new.key)
        .bind(new.digest)
        .bind(new.length)
        .bind(self.clock.now_ms())
        .bind(new.forked_from)
        .fetch_one(&mut *db)
        .await?;
        for parent in new.parents {
            sqlx::query("INSERT INTO file_parents VALUES ($1,$2,$3)")
                .bind(revision)
                .bind(parent)
                .bind(new.file)
                .execute(&mut *db)
                .await?;
        }
        sqlx::query("INSERT INTO file_object_refs VALUES ($1,$2,$3)")
            .bind(revision)
            .bind(new.file)
            .bind(new.key)
            .execute(db)
            .await?;
        Ok(revision)
    }
}
