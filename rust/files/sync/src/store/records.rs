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

/// The last chunk leaves on the pre-check in row `seq`, and `last` is the ledger's newest row.
pub(crate) async fn record_sent(
    db: &mut PgConnection,
    operation: &str,
    seq: i64,
    at: i64,
    last: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_windows SET sent_at=$3, sent_seq=$4 WHERE operation=$1 AND precheck_seq=$2",
    )
    .bind(operation)
    .bind(seq)
    .bind(at)
    .bind(last)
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

/// Both head reads around this traversal showed one version, and the later one
/// named `head`.
pub(crate) async fn mark_stable(
    db: &mut PgConnection,
    traversal: i64,
    head: &str,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_traversals SET stable=true, head=$2 WHERE id=$1")
        .bind(traversal)
        .bind(head)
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
    /// `G1` to `G8`.
    pub reason: &'a str,
    pub detail: &'a str,
    /// The revision it is about, if it is about one.
    pub revision: Option<&'a str>,
    /// What the step itself saw, besides the ledger.
    pub seen: serde_json::Value,
}

impl<'a> Gap<'a> {
    /// About a link or one of its pushes as a whole.
    pub fn of(link: &'a str, operation: Option<&'a str>, reason: &'a str, detail: &'a str) -> Self {
        Self {
            link,
            operation,
            reason,
            detail,
            revision: None,
            seen: serde_json::Value::Null,
        }
    }
}

/// A durable gap, with the target, the base it was judged against, the window of
/// its push and every observation since that base. Each is recorded once.
pub(crate) async fn record_gap(db: &mut PgConnection, gap: Gap<'_>, at: i64) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_gaps(link_id,operation,reason,detail,at,revision_id,evidence)
         SELECT $1,$2,$3,$4,$5,$6, json_build_object('target', l.drive_file_id,
           'base', json_build_object('revision', coalesce(p.base_revision, l.pair_revision),
             'drive', coalesce(p.base_drive_revision, l.pair_drive_revision)),
           'window', (SELECT json_build_object('checked', min(w.checked_at),
             'answered', max(w.answered_at)) FROM drive_windows w WHERE w.operation=$2),
           'seen', $7::json,
           'last', (SELECT max(seq) FROM drive_observations WHERE link_id=$1),
           'observations', (SELECT json_agg(json_build_object('seq', o.seq, 'source', o.source,
              'revision', o.revision_id, 'md5', o.md5, 'version', o.version, 'at', o.at,
              'modifiedTime', o.modified_time) ORDER BY o.seq)
            FROM (SELECT DISTINCT ON (s.source, s.revision_id, s.md5, s.version, s.modified_time) s.*
              FROM drive_observations s WHERE s.link_id=$1 AND s.seq>=(SELECT first_seq
                FROM drive_revisions WHERE link_id=$1 AND revision_id=coalesce(
                  p.base_drive_revision, l.pair_drive_revision))
              ORDER BY s.source, s.revision_id, s.md5, s.version, s.modified_time, s.seq) o))::text
         FROM drive_links l LEFT JOIN drive_pushes p ON p.operation=$2 WHERE l.id=$1
         ON CONFLICT DO NOTHING",
    )
    .bind(gap.link)
    .bind(gap.operation)
    .bind(gap.reason)
    .bind(gap.detail)
    .bind(at)
    .bind(gap.revision)
    .bind(gap.seen.to_string())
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
        "SELECT EXISTS (SELECT FROM drive_gaps g WHERE g.operation=$1 AND g.reason='G8'
           AND NOT EXISTS (SELECT FROM drive_reviews r WHERE r.gap_id=g.id))",
    )
    .bind(operation)
    .fetch_one(db)
    .await?)
}

/// Record what has to be looked at, or is left to a later slice.
pub(crate) async fn owe(
    db: &mut PgConnection,
    link: &str,
    kind: &str,
    subject: &str,
    detail: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_owed AS o (link_id,kind,subject,detail,at) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (link_id,kind,subject) DO UPDATE SET closed_at=NULL, inspected=false,
           tries=0, look_at=0, detail=excluded.detail, at=excluded.at
         WHERE o.closed_at IS NOT NULL",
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
