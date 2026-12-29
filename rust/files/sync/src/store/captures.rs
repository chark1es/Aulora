//! What step 4 has left to do: the revisions whose bytes it still wants, the
//! listings it still owes, and what became of each attempt.

use crate::{
    Error,
    rules::{
        account::{Item, Unheld},
        capture::{self, Loss, again_after, near_a_write},
        place::precedes,
    },
    store::{
        self,
        ledger::{bytes_read, carried, may_be_ours},
    },
};
use sqlx::{AssertSqlSafe, PgConnection, Row, postgres::PgRow};

/// A revision step 4 has to do with, whose bytes are not in the log.
#[derive(Clone, Debug)]
pub(crate) struct Wanted {
    pub about: Unheld,
    pub md5: Option<String>,
    pub size: Option<u64>,
    pub first_seq: i64,
    /// Matched against every session's digest (R7).
    pub checked: bool,
    pub look_at: i64,
    /// The common Aulora revision when it was first seen.
    pub seen_over: Option<i64>,
    /// Its bytes are being fetched.
    pub fetching: bool,
    /// The link moves for no pull, so none will settle its item.
    stopped: bool,
}

impl Wanted {
    pub fn id(&self) -> &str {
        &self.about.id
    }

    /// Whether step 4 may take it up at all: it is no late completion of ours,
    /// and a pull has had its chance to import it.
    fn open(&self) -> bool {
        let settled = |item: Item| item.settled || self.stopped;
        !self.about.matched && (self.about.in_interval || self.about.item.is_some_and(settled))
    }

    /// Whether another one of the same push must have its turn first, so that
    /// the branch grows oldest first (R15).
    fn follows(&self, other: &Self) -> bool {
        self.about.candidate_of == other.about.candidate_of
            && precedes(&other.about.versions, &self.about.versions)
    }
}

/// Bytes are verified against what `revisions.get` said last: an earlier reply
/// may have been wrong about the revision. See `bytes_read`.
const WANTED: &str = concat!(
    "SELECT r.revision_id, m.md5, m.size, r.first_seq, r.modified_time,
      r.candidate_of, ",
    may_be_ours!(),
    " AS matched, r.checked, r.look_at,
      r.seen_over, w.settled,
      ARRAY(SELECT DISTINCT o.version FROM drive_observations o WHERE o.link_id=$1
        AND o.revision_id=r.revision_id AND o.version IS NOT NULL ORDER BY 1) AS versions,
      EXISTS (SELECT FROM drive_owed i WHERE i.link_id=$1 AND i.kind='interval'
        AND i.subject=r.candidate_of AND i.closed_at IS NULL) AS in_interval,
      EXISTS (SELECT FROM drive_jobs j WHERE j.link_id=$1 AND j.kind='capture'
        AND j.revision_id=r.revision_id AND j.state='queued') AS fetching,
      drive_state($1)='stopped' AS stopped
    FROM drive_revisions r LEFT JOIN drive_owed w ON w.link_id=$1 AND w.kind='revision'
      AND w.subject=r.revision_id AND w.closed_at IS NULL
    LEFT JOIN LATERAL (",
    bytes_read!(),
    ") m ON true
    WHERE r.link_id=$1 AND r.imported IS NULL AND r.held IS NULL AND r.lost IS NULL
      AND r.attributed_to IS NULL AND NOT r.linked"
);

fn wanted_of(row: &PgRow) -> Result<Wanted, sqlx::Error> {
    let settled: Option<bool> = row.try_get("settled")?;
    Ok(Wanted {
        about: Unheld {
            id: row.try_get("revision_id")?,
            versions: row.try_get("versions")?,
            modified: row.try_get("modified_time")?,
            item: settled.map(|settled| Item { settled }),
            candidate_of: row.try_get("candidate_of")?,
            in_interval: row.try_get("in_interval")?,
            lost: None,
            matched: row.try_get("matched")?,
        },
        md5: row.try_get("md5")?,
        size: row.try_get::<Option<i64>, _>("size")?.map(|s| s as u64),
        first_seq: row.try_get("first_seq")?,
        checked: row.try_get("checked")?,
        look_at: row.try_get("look_at")?,
        seen_over: row.try_get("seen_over")?,
        fetching: row.try_get("fetching")?,
        stopped: row.try_get("stopped")?,
    })
}

/// Everything step 4 could still fetch, oldest sighting first.
async fn all_wanted(db: &mut PgConnection, link: &str) -> Result<Vec<Wanted>, Error> {
    let rows = sqlx::query(AssertSqlSafe(format!("{WANTED} ORDER BY r.first_seq")))
        .bind(link)
        .fetch_all(&mut *db)
        .await?;
    let rows: Vec<Wanted> = rows.iter().map(wanted_of).collect::<Result<_, _>>()?;
    needed(db, link, rows).await
}

/// Those worth a pin, which is for good. While no push of this link may have
/// written, nothing of ours can have displaced any of them, and each stays owed
/// by name. That is exact, with any number of workers: the transaction that
/// records a final chunk notes it, under the link's lock, before the chunk
/// leaves. One that may be newer than the pair keeps the first push waiting, so
/// it is wanted all the same. And while the sides differ, a write is still to
/// come: a person's decision goes over whatever Drive has. That may take them
/// longer than Drive keeps a revision, so nothing waits for it.
///
/// The head is a pull's, and never pinned. While a resolution that Drive has waits for the rest of
/// its delivery, no pull brings the head, however often it is asked for. The end of the delivery
/// queues that pull, and another head makes this one wanted.
async fn needed(
    db: &mut PgConnection,
    link: &str,
    rows: Vec<Wanted>,
) -> Result<Vec<Wanted>, Error> {
    let mut open: Vec<Wanted> = rows.into_iter().filter(Wanted::open).collect();
    if open.is_empty() {
        return Ok(open);
    }
    let divergence = store::divergence(db, link).await?;
    if divergence.as_ref().is_some_and(|d| d.delivered.is_some())
        && let Some(head) = store::newest_head(db, link, i64::MAX).await?
    {
        open.retain(|w| w.id() != head.revision);
    }
    let all = store::has_written(db, link).await? || divergence.is_some();
    if all {
        return Ok(open);
    }
    let doubted = store::doubted(db, link).await?;
    let wanted = open.into_iter().filter(|w| doubted.contains(&w.about.id));
    Ok(wanted.collect())
}

/// One revision, if step 4 still wants its bytes.
pub(crate) async fn wanted(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
) -> Result<Option<Wanted>, Error> {
    let row = sqlx::query(AssertSqlSafe(format!("{WANTED} AND r.revision_id=$2")))
        .bind(link)
        .bind(revision)
        .fetch_optional(&mut *db)
        .await?;
    let found = row.as_ref().map(wanted_of).transpose()?;
    Ok(needed(db, link, found.into_iter().collect()).await?.pop())
}

/// Whether one of the last places for pins may go to this revision: a write of ours may have
/// displaced it, or will once somebody has decided, or it holds up pushes. The caller holds the
/// link's lock.
pub(crate) async fn is_reserved(
    db: &mut PgConnection,
    link: &store::Link,
    wanted: &Wanted,
) -> Result<bool, Error> {
    let about = &wanted.about;
    if about.candidate_of.is_some()
        || link.divergence.is_some()
        || store::doubted(db, &link.id).await?.contains(&about.id)
    {
        return Ok(true);
    }
    // One that a listing showed only after the push was over is no candidate of it.
    let writes = store::written(db, &link.id).await?;
    Ok(near_a_write(about.modified.as_deref(), &writes))
}

/// An inspection that has not listed the file yet.
#[derive(Clone, Debug)]
pub(crate) struct Group {
    pub id: i64,
    pub kind: String,
    /// A push's operation, or a session's ID, alone or with a revision.
    pub subject: String,
    pub tries: i32,
}

impl Group {
    /// The session of a late completion's inspection.
    pub fn session(&self) -> Option<&str> {
        let of_session = ["inspection", "retired_inspection"].contains(&self.kind.as_str());
        of_session.then(|| self.subject.split(' ').next().unwrap_or(&self.subject))
    }
}

/// The inspections owed that nobody has listed the file for.
pub(crate) async fn uninspected(db: &mut PgConnection, link: &str) -> Result<Vec<Group>, Error> {
    let rows = sqlx::query_as::<_, (i64, String, String, i32)>(
        "SELECT id,kind,subject,tries FROM drive_owed WHERE link_id=$1 AND closed_at IS NULL
         AND NOT inspected AND kind NOT IN ('revision','delivery') ORDER BY id",
    )
    .bind(link)
    .fetch_all(db)
    .await?;
    let group = |(id, kind, subject, tries)| Group {
        id,
        kind,
        subject,
        tries,
    };
    Ok(rows.into_iter().map(group).collect())
}

/// The file was listed for these.
pub(crate) async fn mark_inspected(db: &mut PgConnection, groups: &[Group]) -> Result<(), Error> {
    let ids: Vec<i64> = groups.iter().map(|g| g.id).collect();
    sqlx::query("UPDATE drive_owed SET inspected=true WHERE id=ANY($1)")
        .bind(ids)
        .execute(db)
        .await?;
    Ok(())
}

/// Those that wait neither for another one of their push nor for their bytes.
fn in_turn(all: &[Wanted]) -> impl Iterator<Item = &Wanted> {
    let first = |w: &&Wanted| !all.iter().any(|o| o.id() != w.id() && w.follows(o));
    all.iter().filter(|w| !w.fetching).filter(first)
}

/// The revision whose turn it is, if one may be taken up now.
pub(crate) async fn next_wanted(
    db: &mut PgConnection,
    link: &str,
    now: i64,
) -> Result<Option<Wanted>, Error> {
    let all = all_wanted(db, link).await?;
    // An interval blocks pushes, so its members come first.
    let mut found: Vec<&Wanted> = in_turn(&all).filter(|w| w.look_at <= now).collect();
    found.sort_by_key(|w| (!w.about.in_interval, w.first_seq));
    Ok(found.first().map(|w| (*w).clone()))
}

/// The links with something for step 4 to do and no inspection queued, and when
/// it may start. A disconnected grant has no use to make of one. Exactly what an
/// inspection would take up counts: one that found nothing to do would be queued
/// again at once, for ever.
pub(crate) async fn to_inspect(db: &mut PgConnection) -> Result<Vec<(String, i64)>, Error> {
    let links: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT o.link_id FROM drive_owed o JOIN drive_links l ON l.id=o.link_id
           JOIN drive_grants g ON g.id=l.grant_id
         WHERE o.closed_at IS NULL AND o.kind<>'delivery' AND NOT g.revoked
         AND l.ended_at IS NULL
         AND NOT EXISTS (SELECT FROM drive_jobs j WHERE j.link_id=o.link_id AND j.kind='inspect'
           AND j.state='queued') ORDER BY 1",
    )
    .fetch_all(&mut *db)
    .await?;
    let mut due = Vec::new();
    for link in links {
        let listing: Option<i64> = sqlx::query_scalar(
            "SELECT min(look_at) FROM drive_owed WHERE link_id=$1 AND closed_at IS NULL
             AND NOT inspected AND kind NOT IN ('revision','delivery')",
        )
        .bind(&link)
        .fetch_one(&mut *db)
        .await?;
        let all = all_wanted(db, &link).await?;
        let wanted = in_turn(&all).map(|w| w.look_at).min();
        if let Some(at) = listing.into_iter().chain(wanted).min() {
            due.push((link, at));
        }
    }
    Ok(due)
}

/// Look at nothing of this link again before `at`.
pub(crate) async fn put_off_all(db: &mut PgConnection, link: &str, at: i64) -> Result<(), Error> {
    for table in ["drive_revisions", "drive_owed"] {
        // One of the two literals above.
        sqlx::query(AssertSqlSafe(format!(
            "UPDATE {table} SET look_at=greatest(look_at,$2) WHERE link_id=$1"
        )))
        .bind(link)
        .bind(at)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

/// Whatever was put off may be possible now.
pub(crate) async fn look_now(db: &mut PgConnection, link: &str, now: i64) -> Result<(), Error> {
    for table in ["drive_revisions", "drive_owed"] {
        // One of the two literals above.
        sqlx::query(AssertSqlSafe(format!(
            "UPDATE {table} SET look_at=least(look_at,$2) WHERE link_id=$1"
        )))
        .bind(link)
        .bind(now)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

pub(crate) async fn put_off(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_revisions SET look_at=$3 WHERE link_id=$1 AND revision_id=$2")
        .bind(link)
        .bind(revision)
        .bind(at)
        .execute(db)
        .await?;
    Ok(())
}

/// An attempt at a revision failed, perhaps because Drive says that it is `missing`. Says when the
/// next one starts, or that this was the last.
pub(crate) async fn failed_try(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
    now: i64,
    missing: bool,
) -> Result<Option<i64>, Error> {
    let tries: i32 = sqlx::query_scalar(
        "UPDATE drive_revisions SET tries=tries+1,
           missed_from=CASE WHEN $4 AND missed=0 THEN $3 ELSE missed_from END,
           missed=missed+CASE WHEN $4 THEN 1 ELSE 0 END
         WHERE link_id=$1 AND revision_id=$2 RETURNING tries",
    )
    .bind(link)
    .bind(revision)
    .bind(now)
    .bind(missing)
    .fetch_one(&mut *db)
    .await?;
    let next = again_after(tries).map(|wait| now + wait);
    if let Some(at) = next {
        put_off(db, link, revision, at).await?;
    }
    Ok(next)
}

/// The same for a listing that nothing but an inspection waits for.
pub(crate) async fn failed_group(
    db: &mut PgConnection,
    group: &Group,
    now: i64,
) -> Result<bool, Error> {
    let next = again_after(group.tries + 1).map(|wait| now + wait);
    sqlx::query("UPDATE drive_owed SET tries=tries+1, look_at=coalesce($2,look_at) WHERE id=$1")
        .bind(group.id)
        .bind(next)
        .execute(db)
        .await?;
    Ok(next.is_some())
}

/// Whether the attempts so far prove that Drive no longer has the revision.
pub(crate) async fn is_gone(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
    now: i64,
) -> Result<bool, Error> {
    let (missed, since) = sqlx::query_as::<_, (i32, Option<i64>)>(
        "SELECT missed, missed_from FROM drive_revisions WHERE link_id=$1 AND revision_id=$2",
    )
    .bind(link)
    .bind(revision)
    .fetch_one(db)
    .await?;
    Ok(capture::is_gone(missed, since, now))
}

/// The attempts are over: a durable gap says why the bytes are not here.
pub(crate) struct Lost<'a> {
    pub link: &'a str,
    pub revision: &'a str,
    pub loss: Loss,
    pub detail: &'a str,
    pub seen: serde_json::Value,
    /// True only for a planted bug, which takes any failure for a deletion.
    pub as_gone: bool,
}

pub(crate) async fn lose(db: &mut PgConnection, lost: Lost<'_>, at: i64) -> Result<(), Error> {
    let placed = store::placement(db, lost.link, lost.revision).await?;
    let operation = placed.as_ref().and_then(|p| p.operation.as_deref());
    let gap = store::Gap {
        link: lost.link,
        operation,
        reason: lost.loss.reason(),
        detail: lost.detail,
        revision: Some(lost.revision),
        seen: lost.seen,
    };
    store::record_gap(db, gap, at).await?;
    sqlx::query("UPDATE drive_revisions SET lost=$3 WHERE link_id=$1 AND revision_id=$2")
        .bind(lost.link)
        .bind(lost.revision)
        .bind(match lost.as_gone {
            true => Loss::Gone.reason(),
            false => lost.loss.reason(),
        })
        .execute(db)
        .await?;
    Ok(())
}

/// The log has a revision's bytes without a pull or a push of that revision.
pub(crate) async fn set_held(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
    aulora: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_revisions SET held=coalesce(held,$3) WHERE link_id=$1 AND revision_id=$2",
    )
    .bind(link)
    .bind(revision)
    .bind(aulora)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn insert_capture(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
    placed: &store::Placement,
    captured: i64,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_captures(link_id,revision_id,branch,base_revision,after_revision,
         captured,placement,last_user,at) SELECT $1,$2,$3,$4,$5,$6,$7,(SELECT last_user
           FROM drive_observations WHERE link_id=$1 AND revision_id=$2 AND last_user IS NOT NULL
           ORDER BY seq LIMIT 1),$8",
    )
    .bind(link)
    .bind(revision)
    .bind(&placed.branch)
    .bind(placed.base)
    .bind(placed.after)
    .bind(captured)
    .bind(placed.facts.to_string())
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// An editor asks for what could not be fetched to be tried again. The gaps stay.
pub(crate) async fn reopen_lost(db: &mut PgConnection, link: &str, now: i64) -> Result<u64, Error> {
    let reopened = sqlx::query(
        "UPDATE drive_revisions SET lost=NULL, tries=0, missed=0, look_at=$2
         WHERE link_id=$1 AND lost IS NOT NULL AND held IS NULL AND imported IS NULL",
    )
    .bind(link)
    .bind(now)
    .execute(db)
    .await?;
    Ok(reopened.rows_affected())
}

/// The operations whose bytes were held for an inspection or a branch that is
/// over by now, with their file.
pub(crate) async fn released(db: &mut PgConnection) -> Result<Vec<(String, String)>, Error> {
    Ok(sqlx::query_as(
        "SELECT DISTINCT v.file_id, h.holder FROM file_holds h JOIN file_revisions v ON v.id=h.revision_id
         JOIN drive_pushes p ON p.operation=h.holder
         WHERE h.reason='open_gap' AND NOT EXISTS (SELECT FROM file_conflicts c
           WHERE c.branch=h.holder AND c.resolved_by IS NULL)
         AND NOT EXISTS (SELECT FROM drive_owed o WHERE o.link_id=p.link_id
           AND o.closed_at IS NULL AND (o.subject=h.holder OR (o.kind IN
             ('inspection','retired_inspection') AND split_part(o.subject,' ',1) IN
             (SELECT id FROM drive_sessions s WHERE s.operation=h.holder)))) ORDER BY 1,2",
    )
    .fetch_all(db)
    .await?)
}
