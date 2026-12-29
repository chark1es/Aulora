//! Both sides changed: Drive's branch and the receipt of the resolution
//! (`Diverged{aulora_branch, drive_branch, copy_id}`).

use crate::{
    Error,
    rules::pull::{Content, Pair},
    store::{self, DOUBT, LinkState},
};
use sqlx::{PgConnection, Row, postgres::PgRow};

/// The halt of a link whose sides differ. Pulls go on, along Drive's branch.
pub(crate) const DIVERGED: &str = "diverged: the Drive edit is kept beside the Aulora head";
/// The same for a conflicted copy.
pub(crate) const COPY_EDITED: &str = "the conflicted copy was edited in Drive: review it";
/// A copy whose conflict is over takes no more pushes and pulls. Who may see it is
/// looked after all the same.
pub(crate) const COPY_DONE: &str = "the conflict this copy was made for is resolved";
/// Nobody but the holder is to have more access than on the original.
pub(crate) const COPY_ACCESS: &str = "access to the conflicted copy does not match the original";

/// How often an unresolved conflict is brought up again.
const REMIND_MS: i64 = 24 * 60 * 60_000;

#[derive(Clone, Debug)]
pub(crate) struct Divergence {
    pub id: i64,
    /// Drive's side as it was last imported.
    pub side: Pair,
    pub version: i64,
    /// The resolution that Drive has, once it does.
    pub delivered: Option<(Pair, i64)>,
    /// The resolved conflict's revision, if a person has decided.
    pub resolved_by: Option<i64>,
}

fn divergence_of(row: &PgRow) -> Result<Divergence, sqlx::Error> {
    let delivered: Option<i64> = row.try_get("delivered")?;
    let receipt = match delivered {
        None => None,
        Some(revision) => {
            let pair = Pair {
                revision,
                drive_revision: row.try_get("delivered_drive")?,
                content: Content {
                    sha: row.try_get("delivered_sha")?,
                    md5: row.try_get("delivered_md5")?,
                    size: row.try_get::<i64, _>("delivered_size")? as u64,
                },
            };
            Some((pair, row.try_get("delivered_version")?))
        }
    };
    Ok(Divergence {
        id: row.try_get("id")?,
        side: Pair {
            revision: row.try_get("tip")?,
            drive_revision: row.try_get("drive_revision")?,
            content: Content {
                sha: row.try_get("sha")?,
                md5: row.try_get("md5")?,
                size: row.try_get::<i64, _>("size")? as u64,
            },
        },
        version: row.try_get("version")?,
        delivered: receipt,
        resolved_by: row.try_get("resolved_by")?,
    })
}

/// The open divergence of a link, if its sides differ.
pub(crate) async fn divergence(
    db: &mut PgConnection,
    link: &str,
) -> Result<Option<Divergence>, Error> {
    let row = sqlx::query(
        "SELECT d.*, c.resolved_by FROM drive_divergences d JOIN file_conflicts c ON c.id=d.conflict_id
         WHERE d.link_id=$1 AND d.closed_at IS NULL",
    )
    .bind(link)
    .fetch_optional(db)
    .await?;
    Ok(row.as_ref().map(divergence_of).transpose()?)
}

/// Drive's side moved to `side`, on the branch that `conflict` waits for. The pair
/// stays. The caller holds the link's lock.
pub(crate) async fn diverge(
    db: &mut PgConnection,
    link: &store::Link,
    conflict: i64,
    side: &Pair,
    version: i64,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_divergences AS d (link_id,conflict_id,tip,drive_revision,md5,size,sha,
           version,at,remind_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$9+$10)
         ON CONFLICT (link_id) WHERE closed_at IS NULL DO UPDATE SET conflict_id=$2, tip=$3,
           drive_revision=$4, md5=$5, size=$6, sha=$7, version=$8,
           remind_at=greatest(d.remind_at,$9)",
    )
    .bind(&link.id)
    .bind(conflict)
    .bind(side.revision)
    .bind(&side.drive_revision)
    .bind(&side.content.md5)
    .bind(side.content.size as i64)
    .bind(&side.content.sha)
    .bind(version)
    .bind(at)
    .bind(REMIND_MS)
    .execute(&mut *db)
    .await?;
    let why = halt_of(link);
    store::halt(db, &link.id, LinkState::Blocked, why, at).await?;
    let detail = serde_json::json!({
        "aulora_base": link.pair.revision, "drive_branch": side.revision,
        "drive_revision": side.drive_revision,
    })
    .to_string();
    store::owe(db, &link.id, "delivery", &link.id, &detail, at).await
}

/// Drive wrote the same bytes again: only the name of its side changes.
pub(crate) async fn rename_side(
    db: &mut PgConnection,
    id: i64,
    drive_revision: &str,
    version: i64,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_divergences SET drive_revision=$2, version=$3 WHERE id=$1")
        .bind(id)
        .bind(drive_revision)
        .bind(version)
        .execute(db)
        .await?;
    Ok(())
}

/// The halt that a link's own divergence opens.
pub(crate) fn halt_of(link: &store::Link) -> &'static str {
    match link.copy_of {
        Some(_) => COPY_EDITED,
        None => DIVERGED,
    }
}

/// Whether nothing but the divergence itself holds the link up. Once the resolution is
/// `delivered`, nothing more is sent for it, so neither a revision that may be newer nor who sees a
/// copy keeps the rest waiting. The newer one even waits for it: no pull brings anything before.
pub(crate) async fn only_diverged(
    db: &mut PgConnection,
    link: &str,
    delivered: bool,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT FROM drive_halts WHERE link_id=$1 AND closed_at IS NULL
           AND reason NOT IN ($2,$3) AND NOT ($4 AND reason IN ($5,$6)))",
    )
    .bind(link)
    .bind(DIVERGED)
    .bind(COPY_EDITED)
    .bind(delivered)
    .bind(DOUBT)
    .bind(COPY_ACCESS)
    .fetch_one(db)
    .await?)
}

/// The resolution is on Drive: the receipt, kept until the copy is dealt with.
pub(crate) async fn set_delivered(
    db: &mut PgConnection,
    id: i64,
    pair: &Pair,
    version: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_divergences SET delivered=$2, delivered_drive=$3, delivered_md5=$4,
           delivered_size=$5, delivered_sha=$6, delivered_version=$7 WHERE id=$1",
    )
    .bind(id)
    .bind(pair.revision)
    .bind(&pair.drive_revision)
    .bind(&pair.content.md5)
    .bind(pair.content.size as i64)
    .bind(&pair.content.sha)
    .bind(version)
    .execute(db)
    .await?;
    Ok(())
}

/// Over. The caller moves the pair in the same transaction.
pub(crate) async fn close_divergence(
    db: &mut PgConnection,
    link: &store::Link,
    id: i64,
    at: i64,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_divergences SET closed_at=$2 WHERE id=$1")
        .bind(id)
        .bind(at)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "UPDATE drive_owed SET closed_at=$2 WHERE link_id=$1 AND kind='delivery'
         AND closed_at IS NULL",
    )
    .bind(&link.id)
    .bind(at)
    .execute(&mut *db)
    .await?;
    store::lift(db, &link.id, halt_of(link), at).await.map(drop)
}

/// Whether somebody still has to decide about an edit of this link's conflicted copy. That edit is
/// part of what the original's resolution was to settle.
pub(crate) async fn copy_undecided(db: &mut PgConnection, link: &str) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_links k JOIN drive_divergences e ON e.link_id=k.id
           JOIN file_conflicts x ON x.id=e.conflict_id
         WHERE k.copy_of=$1 AND e.closed_at IS NULL AND x.resolved_by IS NULL)",
    )
    .bind(link)
    .fetch_one(db)
    .await?)
}

/// The links whose resolution can go to Drive now, or is there and has the rest still to come: see
/// [`only_diverged`]. An original waits until edits
/// of its copy are resolved too: they are part of what was to be decided.
pub(crate) async fn to_deliver(db: &mut PgConnection) -> Result<Vec<String>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT d.link_id FROM drive_divergences d JOIN file_conflicts c ON c.id=d.conflict_id
           JOIN drive_links l ON l.id=d.link_id JOIN drive_grants g ON g.id=l.grant_id
         WHERE d.closed_at IS NULL AND c.resolved_by IS NOT NULL AND NOT g.revoked
         AND NOT EXISTS (SELECT FROM drive_halts h WHERE h.link_id=d.link_id
           AND h.closed_at IS NULL AND h.reason NOT IN ($1,$2)
           AND NOT (d.delivered IS NOT NULL AND h.reason IN ($3,$4)))
         AND NOT EXISTS (SELECT FROM drive_links k JOIN drive_divergences e ON e.link_id=k.id
           JOIN file_conflicts x ON x.id=e.conflict_id
           WHERE k.copy_of=l.id AND e.closed_at IS NULL AND x.resolved_by IS NULL)
         AND (l.copy_of IS NULL OR EXISTS (SELECT FROM drive_divergences o
           JOIN file_conflicts y ON y.id=o.conflict_id WHERE o.link_id=l.copy_of
           AND o.closed_at IS NULL AND y.resolved_by IS NULL))
         AND NOT EXISTS (SELECT FROM drive_jobs j WHERE j.link_id=d.link_id
           AND j.kind='deliver' AND j.state<>'done') ORDER BY 1",
    )
    .bind(DIVERGED)
    .bind(COPY_EDITED)
    .bind(DOUBT)
    .bind(COPY_ACCESS)
    .fetch_all(db)
    .await?)
}

/// The links whose conflict has no copy yet, or one that is not in use, and no job
/// for it. One whose copy was withheld for good waits for its resolution.
pub(crate) async fn to_copy(db: &mut PgConnection) -> Result<Vec<String>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT d.link_id FROM drive_divergences d JOIN file_conflicts c ON c.id=d.conflict_id
           JOIN drive_links l ON l.id=d.link_id JOIN drive_grants g ON g.id=l.grant_id
         WHERE d.closed_at IS NULL AND d.delivered IS NULL AND c.resolved_by IS NULL
         AND l.copy_of IS NULL AND NOT g.revoked AND NOT EXISTS (SELECT FROM drive_halts h
           WHERE h.link_id=d.link_id AND h.closed_at IS NULL AND h.state='stopped')
         AND NOT EXISTS (SELECT FROM drive_copies k WHERE k.link_id=d.link_id
           AND (k.copy_link IS NULL AND k.withheld IS NOT NULL OR k.copy_link IS NOT NULL
             AND NOT EXISTS (SELECT FROM drive_halts x WHERE x.link_id=k.copy_link
               AND x.closed_at IS NULL AND x.reason=$1)))
         AND NOT EXISTS (SELECT FROM drive_jobs j WHERE j.link_id=d.link_id
           AND j.kind='copy' AND j.state<>'done') ORDER BY 1",
    )
    .bind(COPY_DONE)
    .fetch_all(db)
    .await?)
}
