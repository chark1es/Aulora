//! Pre-check windows, post-commit traversals, gaps and what is owed.

use crate::{Error, drive::RevisionMeta};
use sqlx::PgConnection;

pub(crate) async fn record_precheck(
    db: &mut PgConnection,
    operation: &str,
    seq: i64,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_windows(operation,precheck_seq,checked_at) VALUES ($1,$2,$3)
         ON CONFLICT DO NOTHING",
    )
    .bind(operation)
    .bind(seq)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn record_sent(
    db: &mut PgConnection,
    operation: &str,
    seq: i64,
    at: i64,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_windows SET sent_at=$3 WHERE operation=$1 AND precheck_seq=$2")
        .bind(operation)
        .bind(seq)
        .bind(at)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) async fn record_answered(
    db: &mut PgConnection,
    operation: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_windows SET answered_at=$2 WHERE operation=$1 AND precheck_seq=
         (SELECT max(precheck_seq) FROM drive_windows WHERE operation=$1 AND sent_at IS NOT NULL)",
    )
    .bind(operation)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// Keep a complete traversal, in the transaction of its last page and so under
/// the link's lock. It is evidence whether or not its bracket holds.
pub(crate) async fn store_traversal(
    db: &mut PgConnection,
    operation: &str,
    listing: &[RevisionMeta],
) -> Result<i64, Error> {
    let listing = serde_json::to_string(listing).map_err(|_| Error::Invalid("listing"))?;
    Ok(sqlx::query_scalar(
        "INSERT INTO drive_traversals(operation,listing) VALUES ($1,$2) RETURNING id",
    )
    .bind(operation)
    .bind(listing)
    .fetch_one(db)
    .await?)
}

/// Both head reads around this traversal showed one version.
pub(crate) async fn mark_stable(db: &mut PgConnection, traversal: i64) -> Result<(), Error> {
    sqlx::query("UPDATE drive_traversals SET stable=true WHERE id=$1")
        .bind(traversal)
        .execute(db)
        .await?;
    Ok(())
}

/// Every complete traversal taken for this push, and whether one was stable.
pub(crate) async fn traversals(
    db: &mut PgConnection,
    operation: &str,
) -> Result<(Vec<Vec<RevisionMeta>>, bool), Error> {
    let rows = sqlx::query_as::<_, (bool, String)>(
        "SELECT stable,listing FROM drive_traversals WHERE operation=$1 ORDER BY id",
    )
    .bind(operation)
    .fetch_all(db)
    .await?;
    let stable = rows.iter().any(|r| r.0);
    let listings = rows
        .iter()
        .map(|r| serde_json::from_str(&r.1).map_err(|_| Error::Invalid("listing")))
        .collect::<Result<_, _>>()?;
    Ok((listings, stable))
}

pub(crate) struct Gap<'a> {
    pub link: &'a str,
    pub operation: Option<&'a str>,
    /// `G7` or `G8`.
    pub reason: &'a str,
    pub detail: &'a str,
}

/// A durable gap, with the link, target, base and every observation behind it.
pub(crate) async fn record_gap(db: &mut PgConnection, gap: Gap<'_>, at: i64) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_gaps(link_id,operation,reason,detail,at,evidence)
         SELECT $1,$2,$3,$4,$5, json_build_object('target', l.drive_file_id,
           'base', json_build_object('revision', l.pair_revision, 'drive', l.pair_drive_revision),
           'observations', (SELECT json_agg(json_build_object('seq', o.seq, 'source', o.source,
              'revision', o.revision_id, 'md5', o.md5, 'version', o.version, 'at', o.at,
              'modifiedTime', o.modified_time) ORDER BY o.seq)
            FROM drive_observations o WHERE o.link_id=$1 AND o.seq>=(SELECT first_seq
              FROM drive_revisions WHERE link_id=$1 AND revision_id=l.pair_drive_revision)))::text
         FROM drive_links l WHERE l.id=$1",
    )
    .bind(gap.link)
    .bind(gap.operation)
    .bind(gap.reason)
    .bind(gap.detail)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn has_gap(
    db: &mut PgConnection,
    link: &str,
    detail: &str,
) -> Result<bool, Error> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM drive_gaps WHERE link_id=$1 AND detail=$2)")
            .bind(link)
            .bind(detail)
            .fetch_one(db)
            .await?,
    )
}

/// Whether a push waits for the review of a G8, which needs its bytes.
pub(crate) async fn under_review(db: &mut PgConnection, operation: &str) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_gaps WHERE operation=$1 AND reason='G8')",
    )
    .bind(operation)
    .fetch_one(db)
    .await?)
}

/// Record what a later slice must do for this link.
pub(crate) async fn owe(
    db: &mut PgConnection,
    link: &str,
    kind: &str,
    subject: &str,
    detail: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_owed(link_id,kind,subject,detail,at) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT DO NOTHING",
    )
    .bind(link)
    .bind(kind)
    .bind(subject)
    .bind(detail)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}
