//! What a person's decision about a gap rests on and changes.

use crate::{Error, store::Session};
use sqlx::PgConnection;

/// Whether what a push may have displaced is still being looked for.
pub(crate) async fn inspecting(db: &mut PgConnection, operation: &str) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_owed o WHERE o.closed_at IS NULL
           AND ((o.kind='interval' AND o.subject=$1) OR (o.kind='inspection'
             AND split_part(o.subject,' ',1) IN
               (SELECT id FROM drive_sessions WHERE operation=$1))))",
    )
    .bind(operation)
    .fetch_one(db)
    .await?)
}

/// Whether another G8 with the same doubt still waits for its review.
pub(crate) async fn doubted_still(
    db: &mut PgConnection,
    link: &str,
    detail: &str,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_gaps g WHERE g.link_id=$1 AND g.reason='G8'
           AND g.detail=$2 AND NOT EXISTS (SELECT FROM drive_reviews r WHERE r.gap_id=g.id))",
    )
    .bind(link)
    .bind(detail)
    .fetch_one(db)
    .await?)
}

/// Whether a revision with this session's bytes is the upload that a person has
/// reviewed: its G8s all are, and no other revision was taken for it. A session
/// makes one revision, so a second one with its bytes is a new doubt. Judged under
/// the link's lock, one revision after another.
pub(crate) async fn awaited(
    db: &mut PgConnection,
    link: &str,
    session: &Session,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_gaps g JOIN drive_reviews r ON r.gap_id=g.id
             WHERE g.operation=$2 AND g.reason='G8')
           AND NOT EXISTS (SELECT FROM drive_gaps g WHERE g.operation=$2 AND g.reason='G8'
             AND NOT EXISTS (SELECT FROM drive_reviews r WHERE r.gap_id=g.id))
           AND NOT EXISTS (SELECT FROM drive_revisions v JOIN drive_observations o
             ON o.link_id=v.link_id AND o.revision_id=v.revision_id
             WHERE v.link_id=$1 AND v.annotation IS NOT NULL AND o.md5=$3 AND o.size=$4)",
    )
    .bind(link)
    .bind(&session.operation)
    .bind(&session.md5)
    .bind(session.size as i64)
    .fetch_one(db)
    .await?)
}

/// The revisions that have a session's bytes are in the log as the save it
/// carried. The head is left to the next pull, which makes both sides converge.
pub(crate) async fn hold_matches(
    db: &mut PgConnection,
    link: &str,
    session: &str,
    aulora: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_revisions r SET held=$3 FROM drive_sessions s
         WHERE r.link_id=$1 AND s.id=$2 AND r.annotation IS NOT NULL AND r.held IS NULL
         AND r.imported IS NULL AND EXISTS (SELECT FROM drive_observations o WHERE o.link_id=$1
           AND o.revision_id=r.revision_id AND o.md5=s.md5 AND o.size=s.size)",
    )
    .bind(link)
    .bind(session)
    .bind(aulora)
    .execute(db)
    .await?;
    Ok(())
}

/// A revision whose bytes a gap says are not coming.
pub(crate) struct LostRevision {
    pub md5: Option<String>,
    pub size: Option<u64>,
    /// What its capture would have hung off.
    pub base: i64,
}

pub(crate) async fn lost_revision(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
) -> Result<Option<LostRevision>, Error> {
    let row = sqlx::query_as::<_, (Option<String>, Option<i64>, i64)>(
        "SELECT r.md5, r.size, coalesce((SELECT p.base_revision FROM drive_pushes p
             WHERE p.operation=r.candidate_of), (SELECT p.base_revision FROM drive_gaps g
             JOIN drive_pushes p ON p.operation=g.operation WHERE g.link_id=$1
             AND g.revision_id=$2 ORDER BY g.id LIMIT 1), r.seen_over, l.pair_revision)
         FROM drive_revisions r JOIN drive_links l ON l.id=r.link_id
         WHERE r.link_id=$1 AND r.revision_id=$2 AND r.lost IS NOT NULL AND r.held IS NULL
         AND r.imported IS NULL",
    )
    .bind(link)
    .bind(revision)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(md5, size, base)| LostRevision {
        md5,
        size: size.map(|s| s as u64),
        base,
    }))
}
