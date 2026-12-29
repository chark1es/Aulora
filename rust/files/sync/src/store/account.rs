//! What accounts for every revision a link has seen (R12). One function keeps
//! it, in every transaction that adds a sighting, moves the pair, or ends an
//! attempt at a capture, so that no commit leaves a revision unexplained and
//! unrecorded.

use crate::{
    Error,
    rules::{
        GRACE_MS,
        account::{self, Base, Item, Standing, Unheld, Window},
    },
    store::{
        self, LinkState,
        ledger::{bytes_read, carried, may_be_ours},
    },
};
use sqlx::{PgConnection, Row, postgres::PgRow};

/// The halt while a revision left behind may be newer than the pair.
pub(crate) const DOUBT: &str = "Drive lists a revision that may be newer than the common pair";
/// The halt while a push's interval is not inspected.
pub(crate) const INTERVAL: &str = "interval P–U not inspected";
/// The halt until an inspection has read the file again (R20).
pub(crate) const CONTRADICTION: &str = "G7: a revision ID returned other bytes";

/// The evidence `account` decides from. The caller holds the link's lock.
struct Facts {
    unheld: Vec<Unheld>,
    base: Base,
    /// Each push that may have written: its operation and its window.
    writes: Vec<(String, Window)>,
    /// The newest head seen: version and revision.
    newest: Option<(i64, String)>,
}

impl Facts {
    fn explained(&self, revision: &Unheld) -> bool {
        let windows: Vec<Window> = self.writes.iter().map(|w| w.1).collect();
        account::older(revision, &self.base, &windows)
    }

    /// Seen as head after the push whose candidate it was: no part of its
    /// interval (R14).
    fn later(&self, revision: &Unheld) -> bool {
        let push = revision.candidate_of.as_ref();
        let window = self.writes.iter().find(|w| Some(&w.0) == push);
        let to = window.and_then(|w| w.1.to);
        to.is_some_and(|to| revision.versions.iter().any(|v| *v > to))
    }

    fn doubtful(&self, revision: &Unheld) -> bool {
        let newest = self.newest.as_ref().map(|(v, r)| (*v, r.as_str()));
        account::doubtful(revision, &self.base, newest)
    }

    fn is_head(&self, revision: &Unheld) -> bool {
        self.newest
            .as_ref()
            .is_some_and(|(_, head)| *head == revision.id)
    }
}

const UNHELD: &str = concat!(
    "SELECT r.revision_id,
      ARRAY(SELECT DISTINCT o.version FROM drive_observations o WHERE o.link_id=$1
        AND o.revision_id=r.revision_id AND o.version IS NOT NULL) AS versions,
      r.modified_time, w.settled, r.candidate_of, r.lost, ",
    may_be_ours!(),
    " AS matched,
      EXISTS (SELECT FROM drive_owed i WHERE i.link_id=$1 AND i.kind='interval'
        AND i.subject=r.candidate_of AND i.closed_at IS NULL) AS in_interval
    FROM drive_revisions r LEFT JOIN drive_owed w ON w.link_id=$1 AND w.kind='revision'
      AND w.subject=r.revision_id AND w.closed_at IS NULL
    WHERE r.link_id=$1 AND r.imported IS NULL AND r.held IS NULL AND r.attributed_to IS NULL
      AND NOT r.linked ORDER BY r.first_seq"
);

fn unheld_of(row: &PgRow) -> Result<Unheld, sqlx::Error> {
    let settled: Option<bool> = row.try_get("settled")?;
    Ok(Unheld {
        id: row.try_get("revision_id")?,
        versions: row.try_get("versions")?,
        modified: row.try_get("modified_time")?,
        item: settled.map(|settled| Item { settled }),
        candidate_of: row.try_get("candidate_of")?,
        in_interval: row.try_get("in_interval")?,
        lost: row.try_get("lost")?,
        matched: row.try_get("matched")?,
    })
}

async fn facts(db: &mut PgConnection, link: &str) -> Result<Facts, Error> {
    let unheld = sqlx::query(UNHELD).bind(link).fetch_all(&mut *db).await?;
    let base = sqlx::query_as::<_, (i64, Option<String>)>(
        "SELECT coalesce(d.delivered_version, d.version, l.pair_version), r.modified_time
         FROM drive_links l LEFT JOIN drive_divergences d ON d.link_id=l.id AND d.closed_at IS NULL
         LEFT JOIN drive_revisions r ON r.link_id=l.id AND r.revision_id=
           coalesce(d.delivered_drive, d.drive_revision, l.pair_drive_revision) WHERE l.id=$1",
    )
    .bind(link)
    .fetch_one(&mut *db)
    .await?;
    let writes = sqlx::query_as::<_, (String, i64, Option<i64>)>(
        "SELECT operation,base_version,completed_version FROM drive_pushes
         WHERE link_id=$1 AND may_have_written ORDER BY operation",
    )
    .bind(link)
    .fetch_all(&mut *db)
    .await?;
    let newest = store::newest_head(db, link, i64::MAX).await?;
    Ok(Facts {
        unheld: unheld.iter().map(unheld_of).collect::<Result<_, _>>()?,
        base: Base {
            version: base.0,
            modified: base.1,
        },
        writes: writes
            .into_iter()
            .map(|(operation, from, to)| (operation, Window { from, to }))
            .collect(),
        newest: newest.map(|seen| (seen.version, seen.revision)),
    })
}

/// Give every unexplained revision an owed item of its own, close the items
/// that something accounts for by now, and block pushes while one that a pull
/// left behind may be newer than the pair.
pub(crate) async fn account(db: &mut PgConnection, link: &str, at: i64) -> Result<(), Error> {
    store::hold_matches(db, link).await?;
    close_held(db, link, at).await?;
    let doubt = loop {
        let mut facts = facts(db, link).await?;
        release_candidates(db, link, &mut facts).await?;
        let doubt = items(db, link, &facts, at).await?;
        // What an interval named needs an item of its own once that is over.
        if !close_groups(db, link, &facts, at).await? {
            break doubt;
        }
    };
    if doubt {
        store::halt(db, link, LinkState::Blocked, DOUBT, at).await
    } else {
        store::lift(db, link, DOUBT, at).await.map(drop)
    }
}

/// Open or close each revision's own item. Says whether one that was left behind may be newer than
/// the pair.
async fn items(db: &mut PgConnection, link: &str, facts: &Facts, at: i64) -> Result<bool, Error> {
    let mut doubt = false;
    for revision in &facts.unheld {
        let doubtful = facts.doubtful(revision);
        let lost = revision.lost.as_deref();
        let standing = account::standing(facts.explained(revision), lost, doubtful);
        if revision.in_interval {
            // The interval names it. That it could not be captured does not make
            // it safe to go over.
            doubt |= standing == Standing::Doubted;
            continue;
        }
        match (standing, revision.item) {
            (Standing::Closed, Some(_)) => close_item(db, link, &revision.id, at).await?,
            (Standing::Closed, None) => {}
            (_, None) => {
                // A candidate that could not be captured blocks pushes as before, and no pull has
                // to run first for that.
                let settled = standing == Standing::Doubted && revision.candidate_of.is_some();
                open_item(db, link, revision, settled, at).await?;
                doubt |= settled;
            }
            (_, Some(item)) => doubt |= item.settled && doubtful,
        }
    }
    Ok(doubt)
}

/// E2 has since shown a candidate to be older than the pair, or later than the
/// push's own revision. From here on it is judged like any other.
async fn release_candidates(
    db: &mut PgConnection,
    link: &str,
    facts: &mut Facts,
) -> Result<(), Error> {
    let out = |r: &&Unheld| r.candidate_of.is_some() && (facts.explained(r) || facts.later(r));
    let out: Vec<String> = facts
        .unheld
        .iter()
        .filter(out)
        .map(|r| r.id.clone())
        .collect();
    if out.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE drive_revisions SET candidate_of=NULL WHERE link_id=$1 AND revision_id=ANY($2)",
    )
    .bind(link)
    .bind(&out)
    .execute(db)
    .await?;
    for revision in facts.unheld.iter_mut().filter(|r| out.contains(&r.id)) {
        (revision.candidate_of, revision.in_interval) = (None, false);
    }
    Ok(())
}

/// A pull has run and leaves these behind. Says whether one of them may be
/// newer than the pair. A capture of them waits a little: Drive may only be slow
/// to show one as its head, and a pin is for good.
pub(crate) async fn settle(db: &mut PgConnection, link: &str, at: i64) -> Result<bool, Error> {
    sqlx::query(
        "WITH left_behind AS (UPDATE drive_owed SET settled=true
           WHERE link_id=$1 AND kind='revision' AND closed_at IS NULL AND NOT settled
           RETURNING subject)
         UPDATE drive_revisions r SET look_at=greatest(r.look_at,$2) FROM left_behind
         WHERE r.link_id=$1 AND r.revision_id=left_behind.subject",
    )
    .bind(link)
    .bind(at + GRACE_MS)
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

/// Since when this reason keeps a link from going on, if it does.
pub(crate) async fn halted_since(
    db: &mut PgConnection,
    link: &str,
    reason: &str,
) -> Result<Option<i64>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT at FROM drive_halts WHERE link_id=$1 AND reason=$2 AND closed_at IS NULL",
    )
    .bind(link)
    .bind(reason)
    .fetch_optional(db)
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
        "SELECT revision_id FROM drive_revisions WHERE link_id=$1 AND first_seq>$2
         ORDER BY first_seq",
    )
    .bind(link)
    .bind(floor)
    .fetch_all(&mut *db)
    .await?;
    let facts = facts(db, link).await?;
    let open = |r: &&Unheld| r.candidate_of.is_none() && r.lost.is_none() && !facts.explained(r);
    let found = facts.unheld.iter().filter(open);
    Ok(found.filter(|r| late.contains(&r.id)).cloned().collect())
}

/// The revisions that may be newer than the pair.
pub(crate) async fn doubted(db: &mut PgConnection, link: &str) -> Result<Vec<String>, Error> {
    let facts = facts(db, link).await?;
    let found = facts.unheld.iter().filter(|r| facts.doubtful(r));
    Ok(found.map(|r| r.id.clone()).collect())
}

/// The planted rule's retirement: only what was first seen since the session.
pub(crate) async fn owe_since(
    db: &mut PgConnection,
    link: &str,
    floor: i64,
    at: i64,
) -> Result<(), Error> {
    for revision in unexplained(db, link, floor).await? {
        open_item(db, link, &revision, false, at).await?;
    }
    // No pull settles them under that rule.
    sqlx::query("UPDATE drive_owed SET settled=true WHERE link_id=$1 AND kind='revision'")
        .bind(link)
        .execute(db)
        .await?;
    Ok(())
}

/// These belong to a push's interval, which the interval's own item names. One
/// that was never seen as head may be Drive's next head, slow to show: it waits.
pub(crate) async fn mark_candidates(
    db: &mut PgConnection,
    link: &str,
    operation: &str,
    revisions: &[String],
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_revisions r SET candidate_of=$2, look_at=CASE WHEN EXISTS
           (SELECT FROM drive_observations o WHERE o.link_id=$1 AND o.revision_id=r.revision_id
            AND o.version IS NOT NULL) THEN $4 ELSE $4+$5 END
         WHERE link_id=$1 AND revision_id=ANY($3)",
    )
    .bind(link)
    .bind(operation)
    .bind(revisions)
    .bind(at)
    .bind(GRACE_MS)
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

/// Items of revisions held since, and of candidates that an open interval names.
async fn close_held(db: &mut PgConnection, link: &str, at: i64) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_owed o SET closed_at=$2 WHERE link_id=$1 AND kind='revision'
         AND closed_at IS NULL AND EXISTS (SELECT FROM drive_revisions r WHERE r.link_id=$1
           AND r.revision_id=o.subject AND (r.imported IS NOT NULL OR r.held IS NOT NULL
             OR r.attributed_to IS NOT NULL OR r.linked OR EXISTS (SELECT FROM drive_owed i
               WHERE i.link_id=$1 AND i.kind='interval' AND i.subject=r.candidate_of
               AND i.closed_at IS NULL)))",
    )
    .bind(link)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// An inspection is over once it has listed the file and each revision it is
/// about has its bytes in the log or a gap that says why not. What it leaves is
/// evidence, and stops nothing (G1 to G7). For a late completion that is every
/// revision nothing accounts for, but the matching one itself and the head,
/// which is a pull's. Says whether an interval was closed.
async fn close_groups(
    db: &mut PgConnection,
    link: &str,
    facts: &Facts,
    at: i64,
) -> Result<bool, Error> {
    let open = sqlx::query_as::<_, (i64, String, String)>(
        "SELECT id,kind,subject FROM drive_owed WHERE link_id=$1 AND closed_at IS NULL
         AND inspected AND kind NOT IN ('revision','delivery') ORDER BY id",
    )
    .bind(link)
    .fetch_all(&mut *db)
    .await?;
    if open.is_empty() {
        return Ok(false);
    }
    let mut ended = false;
    let wanted: Vec<&Unheld> = facts.unheld.iter().filter(|r| r.lost.is_none()).collect();
    for (id, kind, subject) in open {
        let waits = wanted.iter().any(|r| match kind.as_str() {
            "interval" => r.candidate_of.as_ref() == Some(&subject),
            "contradiction" => false,
            _ => !r.matched && !facts.is_head(r) && !facts.explained(r),
        });
        if !waits {
            ended |= kind == "interval";
            sqlx::query("UPDATE drive_owed SET closed_at=$2 WHERE id=$1")
                .bind(id)
                .bind(at)
                .execute(&mut *db)
                .await?;
        }
    }
    for (kind, reason) in [("interval", INTERVAL), ("contradiction", CONTRADICTION)] {
        let open: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM drive_owed
             WHERE link_id=$1 AND kind=$2 AND closed_at IS NULL)",
        )
        .bind(link)
        .bind(kind)
        .fetch_one(&mut *db)
        .await?;
        if !open {
            store::lift(db, link, reason, at).await?;
        }
    }
    Ok(ended)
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
    settled: bool,
    at: i64,
) -> Result<(), Error> {
    let detail = serde_json::json!({
        "revision": revision.id, "versions": revision.versions, "modified": revision.modified,
    });
    sqlx::query(
        "INSERT INTO drive_owed(link_id,kind,subject,detail,at,settled)
         VALUES ($1,'revision',$2,$3,$4,$5) ON CONFLICT (link_id,kind,subject)
         DO UPDATE SET closed_at=NULL, settled=excluded.settled",
    )
    .bind(link)
    .bind(&revision.id)
    .bind(detail.to_string())
    .bind(at)
    .bind(settled)
    .execute(db)
    .await?;
    Ok(())
}
