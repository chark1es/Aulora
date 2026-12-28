use crate::{Error, drive::CompletedFile, rules::capture::Written};
use sqlx::{PgConnection, Row};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PushPhase {
    /// Nothing can have committed.
    Preparing,
    /// The last byte may have left.
    Sending,
    /// The completion reply is stored.
    Completed,
    Ended,
}

impl PushPhase {
    fn parse(text: &str) -> Self {
        match text {
            "preparing" => Self::Preparing,
            "sending" => Self::Sending,
            "completed" => Self::Completed,
            _ => Self::Ended,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Push {
    pub operation: String,
    pub phase: PushPhase,
    pub session: Option<String>,
    pub queued_revision: i64,
    pub queued_md5: String,
    pub queued_size: u64,
    pub base_revision: String,
    pub base_md5: String,
    pub base: i64,
    pub deadline: i64,
    /// The newest ledger row when the final chunk was first recorded, and last.
    pub first_sent_seq: i64,
    pub last_sent_seq: i64,
    pub reply: Option<CompletedFile>,
    /// The divergence whose resolution it carries.
    pub delivers: Option<i64>,
}

pub(crate) struct NewPush<'a> {
    pub operation: &'a str,
    pub link: &'a str,
    pub queued_revision: i64,
    pub queued_md5: &'a str,
    pub queued_size: u64,
    pub base_revision: &'a str,
    pub base_md5: &'a str,
    pub base_version: i64,
    /// P on the Aulora side.
    pub base: i64,
    pub deadline: i64,
    /// The divergence whose resolution it carries.
    pub delivers: Option<i64>,
}

/// Journal the intent, before anything is sent.
pub(crate) async fn insert_push(db: &mut PgConnection, push: NewPush<'_>) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_pushes(operation,link_id,phase,queued_revision,queued_md5,queued_size,
         base_drive_revision,base_md5,base_version,base_revision,deadline,delivers)
         VALUES ($1,$2,'preparing',$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(push.operation)
    .bind(push.link)
    .bind(push.queued_revision)
    .bind(push.queued_md5)
    .bind(push.queued_size as i64)
    .bind(push.base_revision)
    .bind(push.base_md5)
    .bind(push.base_version)
    .bind(push.base)
    .bind(push.deadline)
    .bind(push.delivers)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn load_push(db: &mut PgConnection, operation: &str) -> Result<Push, Error> {
    let row = sqlx::query("SELECT * FROM drive_pushes WHERE operation=$1")
        .bind(operation)
        .fetch_one(db)
        .await?;
    let reply: Option<String> = row.try_get("reply")?;
    Ok(Push {
        operation: row.try_get("operation")?,
        phase: PushPhase::parse(row.try_get("phase")?),
        session: row.try_get("session_id")?,
        queued_revision: row.try_get("queued_revision")?,
        queued_md5: row.try_get("queued_md5")?,
        queued_size: row.try_get::<i64, _>("queued_size")? as u64,
        base_revision: row.try_get("base_drive_revision")?,
        base_md5: row.try_get("base_md5")?,
        base: row.try_get("base_revision")?,
        deadline: row.try_get("deadline")?,
        first_sent_seq: row
            .try_get::<Option<i64>, _>("first_sent_seq")?
            .unwrap_or(0),
        last_sent_seq: row.try_get::<Option<i64>, _>("last_sent_seq")?.unwrap_or(0),
        reply: reply.and_then(|r| serde_json::from_str(&r).ok()),
        delivers: row.try_get("delivers")?,
    })
}

/// What a passing pre-check established.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Passed {
    /// Its row in the ledger.
    pub seq: i64,
    pub version: i64,
    /// When the response came.
    pub at: i64,
}

/// The final chunk is about to leave. `seq` is the newest row of the ledger,
/// read under its lock. From here until something proves otherwise, the push may
/// have written to Drive. The deadline counts from the first pre-check.
pub(crate) async fn mark_sending(
    db: &mut PgConnection,
    operation: &str,
    seq: i64,
    deadline: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_pushes SET last_sent_seq=$2, first_sent_seq=coalesce(first_sent_seq,$2),
         deadline=CASE WHEN phase='preparing' THEN $3 ELSE deadline END, phase='sending',
         may_have_written=true WHERE operation=$1",
    )
    .bind(operation)
    .bind(seq)
    .bind(deadline)
    .execute(db)
    .await?;
    Ok(())
}

/// The final chunk that was just recorded was never handed to Drive, by the worker
/// that recorded it. If it was the first, nothing of this push can have committed.
pub(crate) async fn mark_unsent(db: &mut PgConnection, operation: &str) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_pushes p SET phase='preparing', may_have_written=false,
         first_sent_seq=NULL, last_sent_seq=NULL WHERE operation=$1 AND phase='sending'
         AND (SELECT count(*) FROM drive_windows w WHERE w.operation=$1 AND sent_at IS NOT NULL)=1",
    )
    .bind(operation)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "UPDATE drive_windows SET sent_at=NULL WHERE operation=$1 AND precheck_seq=
         (SELECT max(precheck_seq) FROM drive_windows WHERE operation=$1 AND sent_at IS NOT NULL)",
    )
    .bind(operation)
    .execute(db)
    .await?;
    Ok(())
}

/// Whether any push of this link may have written to Drive.
pub(crate) async fn has_written(db: &mut PgConnection, link: &str) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_pushes WHERE link_id=$1 AND may_have_written)",
    )
    .bind(link)
    .fetch_one(db)
    .await?)
}

/// When each push that may have written to Drive did so: from its first check to the last answer.
pub(crate) async fn written(db: &mut PgConnection, link: &str) -> Result<Vec<Written>, Error> {
    let rows = sqlx::query_as::<_, (i64, Option<i64>)>(
        // Without each answer, its proof came before the push's deadline.
        "SELECT min(w.checked_at), CASE WHEN p.completed_version IS NOT NULL
           THEN greatest(max(w.answered_at), CASE WHEN bool_or(w.sent_at IS NOT NULL
             AND w.answered_at IS NULL) THEN p.deadline END) END
         FROM drive_pushes p JOIN drive_windows w ON w.operation=p.operation
         WHERE p.link_id=$1 AND p.may_have_written GROUP BY p.operation ORDER BY 1",
    )
    .bind(link)
    .fetch_all(db)
    .await?;
    let window = |(from, to)| Written { from, to };
    Ok(rows.into_iter().map(window).collect())
}

/// What is known of whether a push wrote to Drive, and up to which version.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Wrote {
    /// It has not (K7), or bytes are missing and nothing can be in flight (R7).
    Nothing,
    /// It completed, at this version.
    By(i64),
    /// Bytes like its own turned up late: when they landed is not known.
    Sometime,
}

pub(crate) async fn mark_wrote(
    db: &mut PgConnection,
    operation: &str,
    wrote: Wrote,
) -> Result<(), Error> {
    let (may, version) = match wrote {
        Wrote::Nothing => (false, None),
        Wrote::By(version) => (true, Some(version)),
        Wrote::Sometime => (true, None),
    };
    sqlx::query(
        "UPDATE drive_pushes SET may_have_written=$2,
         completed_version=coalesce($3,completed_version) WHERE operation=$1",
    )
    .bind(operation)
    .bind(may)
    .bind(version)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn store_reply(
    db: &mut PgConnection,
    operation: &str,
    reply: Option<&CompletedFile>,
) -> Result<(), Error> {
    let body = reply.and_then(|r| serde_json::to_string(r).ok());
    sqlx::query("UPDATE drive_pushes SET phase='completed', reply=$2 WHERE operation=$1")
        .bind(operation)
        .bind(body)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) async fn end_push(db: &mut PgConnection, operation: &str) -> Result<(), Error> {
    sqlx::query("UPDATE drive_pushes SET phase='ended' WHERE operation=$1")
        .bind(operation)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) async fn count_snapshot(db: &mut PgConnection, operation: &str) -> Result<i32, Error> {
    Ok(sqlx::query_scalar(
        "UPDATE drive_pushes SET snapshot_attempts=snapshot_attempts+1 WHERE operation=$1
         RETURNING snapshot_attempts",
    )
    .bind(operation)
    .fetch_one(db)
    .await?)
}
