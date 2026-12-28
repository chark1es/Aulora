//! The quota that an owner sets, for uploads and for versions of files together.
use crate::{Result, administration};
use sqlx::PgConnection;

pub(crate) const FULL: &str = "There is no room for this file: the server's storage has reached \
                               the limit that an owner set. An owner can raise it.";

/// What is stored or promised, in bytes before sealing. An open upload counts with its
/// whole size and its preview from the start, and a version from before it is stored.
/// Copies of an attachment share their bytes. What was deleted no longer counts, though
/// its bytes stay in the bucket for a few days more.
pub(crate) async fn used(db: &mut PgConnection) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT ((SELECT coalesce(sum(size), 0) FROM attachment_objects WHERE state = 'stored')
            + (SELECT coalesce(sum(size + coalesce(thumbnail_size, 0)), 0) FROM attachments
                WHERE state = 'open')
            - (SELECT coalesce(sum(o.size), 0) FROM attachments a
                JOIN attachment_parts p ON p.attachment_id = a.id
                JOIN attachment_objects o ON o.key = p.key WHERE a.state = 'open')
            + (SELECT coalesce(sum(length), 0) FROM file_objects
                WHERE state IN ('staged', 'verified', 'live')))::bigint",
    )
    .fetch_one(db)
    .await?)
}

/// Whether this many bytes more fit. Reserve them in the same transaction: until it
/// ends, everybody else who asks waits, or starts again if they run at `SERIALIZABLE`.
/// Without a quota nobody waits and nothing is added up.
pub(crate) async fn fits(db: &mut PgConnection, bytes: i64) -> Result<bool> {
    let Some(quota) = administration::hold_quota(&mut *db).await? else {
        return Ok(true);
    };
    Ok(used(db).await?.saturating_add(bytes) <= quota)
}
