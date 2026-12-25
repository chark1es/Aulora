//! What accounts for every revision a link has seen (R12). One function keeps
//! it, in every transaction that adds a sighting or moves the pair, so that no
//! commit leaves a revision unexplained and unrecorded.

use crate::{
    Error,
    rules::account::{self, Base, Item, Unheld, Window},
    store::{self, LinkState},
};
use sqlx::PgConnection;

/// The halt while a revision left behind may be newer than the pair.
pub(crate) const DOUBT: &str = "Drive lists a revision that may be newer than the common pair";
/// The halt while a push's interval is not inspected.
pub(crate) const INTERVAL: &str = "interval P–U not inspected";

/// The evidence `account` decides from. The caller holds the link's lock.
struct Facts {
    unheld: Vec<Unheld>,
    base: Base,
    windows: Vec<Window>,
    /// The newest head seen: version and revision.
    newest: Option<(i64, String)>,
}

impl Facts {
    fn explained(&self, revision: &Unheld) -> bool {
        account::older(revision, &self.base, &self.windows)
    }
}

type UnheldRow = (String, Vec<i64>, Option<String>, Option<i64>, Option<bool>);

async fn facts(db: &mut PgConnection, link: &str) -> Result<Facts, Error> {
    let unheld = sqlx::query_as::<_, UnheldRow>(
        "SELECT r.revision_id,
           ARRAY(SELECT DISTINCT o.version FROM drive_observations o WHERE o.link_id=$1
             AND o.revision_id=r.revision_id AND o.version IS NOT NULL),
           r.modified_time, w.since_version, w.settled
         FROM drive_revisions r LEFT JOIN drive_owed w ON w.link_id=$1 AND w.kind='revision'
           AND w.subject=r.revision_id AND w.closed_at IS NULL
         WHERE r.link_id=$1 AND r.imported IS NULL AND r.attributed_to IS NULL
           AND r.candidate_of IS NULL AND NOT r.linked ORDER BY r.first_seq",
    )
    .bind(link)
    .fetch_all(&mut *db)
    .await?;
    let base = sqlx::query_as::<_, (i64, Option<String>)>(
        "SELECT l.pair_version, r.modified_time FROM drive_links l LEFT JOIN drive_revisions r
         ON r.link_id=l.id AND r.revision_id=l.pair_drive_revision WHERE l.id=$1",
    )
    .bind(link)
    .fetch_one(&mut *db)
    .await?;
    let windows = sqlx::query_as::<_, (i64, Option<i64>)>(
        "SELECT base_version,completed_version FROM drive_pushes
         WHERE link_id=$1 AND may_have_written",
    )
    .bind(link)
    .fetch_all(&mut *db)
    .await?;
    let newest = store::newest_head(db, link, i64::MAX).await?;
    Ok(Facts {
        unheld: unheld.into_iter().map(unheld_of).collect(),
        base: Base {
            version: base.0,
            modified: base.1,
        },
        windows: windows
            .into_iter()
            .map(|(from, to)| Window { from, to })
            .collect(),
        newest: newest.map(|seen| (seen.version, seen.revision)),
    })
}

fn unheld_of((id, versions, modified, since, settled): UnheldRow) -> Unheld {
    let item = since.zip(settled);
    Unheld {
        id,
        versions,
        modified,
        item: item.map(|(since, settled)| Item { since, settled }),
    }
}

/// Give every unexplained revision an owed item of its own, close the items
/// that something accounts for by now, and block pushes while one that a pull
/// left behind may be newer than the pair.
pub(crate) async fn account(db: &mut PgConnection, link: &str, at: i64) -> Result<(), Error> {
    close_held(db, link, at).await?;
    let facts = facts(db, link).await?;
    let newest = facts.newest.as_ref().map(|(v, r)| (*v, r.as_str()));
    let mut doubt = false;
    for revision in &facts.unheld {
        match (facts.explained(revision), revision.item) {
            (true, Some(_)) => close_item(db, link, &revision.id, at).await?,
            (false, None) => {
                let since = newest.map_or(facts.base.version, |(version, _)| version);
                open_item(db, link, revision, since, at).await?;
            }
            (false, Some(item)) if item.settled => {
                doubt |= account::doubtful(revision, item, &facts.base, newest);
            }
            _ => {}
        }
    }
    if doubt {
        store::halt(db, link, LinkState::Blocked, DOUBT, at).await
    } else {
        store::lift(db, link, DOUBT, at).await.map(drop)
    }
}

/// A pull has run and leaves these behind. Says whether one of them may be
/// newer than the pair.
pub(crate) async fn settle(db: &mut PgConnection, link: &str, at: i64) -> Result<bool, Error> {
    sqlx::query(
        "UPDATE drive_owed SET settled=true
         WHERE link_id=$1 AND kind='revision' AND closed_at IS NULL AND NOT settled",
    )
    .bind(link)
    .execute(&mut *db)
    .await?;
    account(db, link, at).await?;
    has_halt(db, link, DOUBT).await
}

pub(crate) async fn has_halt(
    db: &mut PgConnection,
    link: &str,
    reason: &str,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_halts
         WHERE link_id=$1 AND reason=$2 AND closed_at IS NULL)",
    )
    .bind(link)
    .bind(reason)
    .fetch_one(db)
    .await?)
}

/// Whether a revision was seen that nothing accounts for, and no pull has run
/// since.
pub(crate) async fn unsettled(db: &mut PgConnection, link: &str) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_owed
         WHERE link_id=$1 AND kind='revision' AND closed_at IS NULL AND NOT settled)",
    )
    .bind(link)
    .fetch_one(db)
    .await?)
}

/// The revisions that nothing accounts for, among those first seen after
/// `floor`, with the versions at which each was head.
pub(crate) async fn unexplained(
    db: &mut PgConnection,
    link: &str,
    floor: i64,
) -> Result<Vec<Unheld>, Error> {
    let late: Vec<String> = sqlx::query_scalar(
        "SELECT revision_id FROM drive_revisions WHERE link_id=$1 AND first_seq>$2",
    )
    .bind(link)
    .bind(floor)
    .fetch_all(&mut *db)
    .await?;
    let facts = facts(db, link).await?;
    let found = facts.unheld.iter().filter(|r| !facts.explained(r));
    Ok(found.filter(|r| late.contains(&r.id)).cloned().collect())
}

/// The planted rule's retirement: only what was first seen since the session.
pub(crate) async fn owe_since(
    db: &mut PgConnection,
    link: &str,
    floor: i64,
    at: i64,
) -> Result<(), Error> {
    for revision in unexplained(db, link, floor).await? {
        open_item(db, link, &revision, 0, at).await?;
    }
    // No pull settles them under that rule.
    sqlx::query("UPDATE drive_owed SET settled=true WHERE link_id=$1 AND kind='revision'")
        .bind(link)
        .execute(db)
        .await?;
    Ok(())
}

/// These belong to a push's interval, which the interval's own item names.
pub(crate) async fn mark_candidates(
    db: &mut PgConnection,
    link: &str,
    operation: &str,
    revisions: &[String],
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_revisions SET candidate_of=$2 WHERE link_id=$1 AND revision_id=ANY($3)",
    )
    .bind(link)
    .bind(operation)
    .bind(revisions)
    .execute(db)
    .await?;
    Ok(())
}

/// The history that was there when the file was linked.
pub(crate) async fn mark_linked(
    db: &mut PgConnection,
    link: &str,
    revisions: &[String],
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_revisions SET linked=true WHERE link_id=$1 AND revision_id=ANY($2)")
        .bind(link)
        .bind(revisions)
        .execute(db)
        .await?;
    Ok(())
}

/// Items of revisions held since, and intervals with nothing left to inspect:
/// no gap, and every candidate's bytes in the log.
async fn close_held(db: &mut PgConnection, link: &str, at: i64) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_owed o SET closed_at=$2 WHERE link_id=$1 AND kind='revision'
         AND closed_at IS NULL AND EXISTS (SELECT FROM drive_revisions r WHERE r.link_id=$1
           AND r.revision_id=o.subject AND (r.imported IS NOT NULL OR r.attributed_to IS NOT NULL
             OR r.candidate_of IS NOT NULL OR r.linked))",
    )
    .bind(link)
    .bind(at)
    .execute(&mut *db)
    .await?;
    let inspected = sqlx::query(
        "UPDATE drive_owed o SET closed_at=$2 WHERE link_id=$1 AND kind='interval'
         AND closed_at IS NULL AND detail::jsonb->'gaps'='[]'::jsonb
         AND NOT EXISTS (SELECT FROM drive_revisions r WHERE r.link_id=$1
           AND r.candidate_of=o.subject AND r.imported IS NULL)",
    )
    .bind(link)
    .bind(at)
    .execute(&mut *db)
    .await?;
    if inspected.rows_affected() > 0 {
        let open: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM drive_owed
             WHERE link_id=$1 AND kind='interval' AND closed_at IS NULL)",
        )
        .bind(link)
        .fetch_one(&mut *db)
        .await?;
        if !open {
            store::lift(db, link, INTERVAL, at).await?;
        }
    }
    Ok(())
}

async fn close_item(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_owed SET closed_at=$3 WHERE link_id=$1 AND kind='revision' AND subject=$2",
    )
    .bind(link)
    .bind(revision)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

async fn open_item(
    db: &mut PgConnection,
    link: &str,
    revision: &Unheld,
    since: i64,
    at: i64,
) -> Result<(), Error> {
    let detail = serde_json::json!({
        "revision": revision.id, "versions": revision.versions, "modified": revision.modified,
    });
    sqlx::query(
        "INSERT INTO drive_owed(link_id,kind,subject,detail,at,since_version)
         VALUES ($1,'revision',$2,$3,$4,$5) ON CONFLICT (link_id,kind,subject)
         DO UPDATE SET closed_at=NULL, settled=false, since_version=excluded.since_version",
    )
    .bind(link)
    .bind(&revision.id)
    .bind(detail.to_string())
    .bind(at)
    .bind(since)
    .execute(db)
    .await?;
    Ok(())
}
