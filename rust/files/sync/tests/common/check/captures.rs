//! Step 4, judged: what was recovered is what Drive had, hangs where the evidence
//! puts it, cost no pin that was not needed, and every gap is true.

use super::{Check, Records, ids, keyed, state};
use crate::common::{World, Writer};
use std::collections::HashMap;

/// A capture as the engine recorded it.
struct Row {
    revision: String,
    branch: String,
    base: i64,
    after: Option<i64>,
    captured: i64,
    place: String,
}

type Columns = (String, String, i64, Option<i64>, i64, String);

async fn rows(world: &World) -> Vec<Row> {
    let rows: Vec<Columns> = sqlx::query_as(
        "SELECT revision_id,branch,base_revision,after_revision,captured,
           placement::json->>'place' FROM drive_captures WHERE link_id=$1 ORDER BY captured",
    )
    .bind(&world.link)
    .fetch_all(&world.base.pool)
    .await
    .unwrap();
    let row = |(revision, branch, base, after, captured, place)| Row {
        revision,
        branch,
        base,
        after,
        captured,
        place,
    };
    rows.into_iter().map(row).collect()
}

/// The versions at which the ledger has each revision as head.
async fn versions(world: &World) -> HashMap<String, Vec<i64>> {
    let rows: Vec<(String, Vec<i64>)> = sqlx::query_as(
        "SELECT revision_id, array_agg(version) FROM drive_observations
         WHERE link_id=$1 AND version IS NOT NULL GROUP BY 1",
    )
    .bind(&world.link)
    .fetch_all(&world.base.pool)
    .await
    .unwrap();
    rows.into_iter().collect()
}

/// Where in the file's true history each revision was written.
fn written(world: &World) -> HashMap<String, usize> {
    let state = world.fake.state();
    let own = state.history.iter().filter(|w| w.file == world.drive_file);
    own.enumerate()
        .map(|(at, w)| (w.revision.clone(), at))
        .collect()
}

pub(super) async fn judged(world: &World, records: &Records) -> Check {
    let rows = rows(world).await;
    let versions = versions(world).await;
    let written = written(world);
    for row in &rows {
        bytes_are_drives(world, records, row)?;
        hangs_right(world, row, &rows, &written).await?;
        if let Some(after) = row.after {
            let earlier = rows.iter().find(|r| r.captured == after);
            let Some(earlier) = earlier else {
                return Err(format!("{} follows what is no capture", row.revision));
            };
            let last = |r: &Row| versions.get(&r.revision).and_then(|v| v.iter().max());
            let first = versions.get(&row.revision).and_then(|v| v.iter().min());
            ensure!(
                matches!((last(earlier), first), (Some(a), Some(b)) if a < b),
                "{} hangs after {} with no proof of their order",
                row.revision,
                earlier.revision
            );
        }
    }
    for (revision, aulora) in &records.held {
        let digest = &records.revisions[aulora].0;
        let bytes = world.fake.bytes_of(&world.drive_file, revision);
        ensure!(
            keyed(world, &bytes) == *digest,
            "{revision} is said to be revision {aulora}"
        );
    }
    pins_were_needed(world).await?;
    gaps_are_true(world).await?;
    blocks_name_something(world).await
}

fn bytes_are_drives(world: &World, records: &Records, row: &Row) -> Check {
    let bytes = world.fake.bytes_of(&world.drive_file, &row.revision);
    let kept = &records.revisions[&row.captured].0;
    ensure!(
        keyed(world, &bytes) == *kept,
        "the capture of {} has other bytes than Drive",
        row.revision
    );
    Ok(())
}

/// Off its push's P, or a late completion's boundary, on that push's own branch,
/// and never on the way to the head.
async fn hangs_right(
    world: &World,
    row: &Row,
    rows: &[Row],
    written: &HashMap<String, usize>,
) -> Check {
    let pool = &world.base.pool;
    let id = &row.revision;
    let parents: Vec<i64> =
        sqlx::query_scalar("SELECT parent_id FROM file_parents WHERE revision_id=$1")
            .bind(row.captured)
            .fetch_all(pool)
            .await
            .unwrap();
    ensure!(
        parents == [row.after.unwrap_or(row.base)],
        "{id} hangs off {parents:?}"
    );
    if let Some(after) = row.after {
        let with = rows.iter().find(|r| r.captured == after);
        ensure!(
            with.is_some_and(|w| (&w.branch, w.base) == (&row.branch, row.base)),
            "{id} extends another push's branch"
        );
    }
    let open: i64 =
        sqlx::query_scalar("SELECT count(*) FROM file_conflicts WHERE branch=$1 AND base=$2")
            .bind(&row.branch)
            .bind(row.base)
            .fetch_one(pool)
            .await
            .unwrap();
    ensure!(open > 0, "{id} is on no branch");
    let push: Option<(i64, String, Option<i64>)> = sqlx::query_as(
        "SELECT p.base_revision, p.base_drive_revision, s.boundary_revision FROM drive_pushes p
         LEFT JOIN drive_sessions s USING (operation) WHERE p.operation=$1",
    )
    .bind(&row.branch)
    .fetch_optional(pool)
    .await
    .unwrap();
    let Some((base, base_drive, boundary)) = push else {
        ensure!(
            row.branch == format!("link:{}", world.link),
            "{id} is on a branch of nobody's"
        );
        return Ok(());
    };
    ensure!(
        row.base == base || Some(row.base) == boundary,
        "{id} hangs off {}, not off what {} was made over",
        row.base,
        row.branch
    );
    // Said to be proven inside the interval, it was.
    if row.place == "Member" {
        let query = format!(
            "SELECT revision_id FROM drive_revisions WHERE link_id=$1 AND attributed_to='{}'",
            row.branch
        );
        let us = world.texts(&query).await;
        let (x, p) = (written[id], written.get(&base_drive));
        ensure!(p.is_some_and(|p| *p < x), "{id} was not after {base_drive}");
        for u in us {
            ensure!(x < written[&u], "{id} was not before {u}");
        }
    } else {
        let said = world
            .texts(&format!(
                "SELECT detail FROM drive_gaps WHERE link_id=$1 AND reason='G7' AND revision_id='{id}'"
            ))
            .await;
        ensure!(
            said.iter().any(|d| d != "order unproven"),
            "{id} hangs where nothing proves it does, and no gap says so"
        );
    }
    Ok(())
}

/// A pin is for good. None went to a revision that Aulora had been shown as the
/// head it then was, nor to one of Aulora's own, and each was journalled first.
async fn pins_were_needed(world: &World) -> Check {
    let (requests, own) = {
        let state = world.fake.state();
        let of = |r: &&crate::common::PinRequest| r.file == world.drive_file;
        let requests: Vec<_> = state.pin_requests.iter().filter(of).cloned().collect();
        let own = |w: &&super::Write| matches!(w.writer, Writer::Aulora(_));
        let own: Vec<_> = state.history.iter().filter(own).cloned().collect();
        (requests, own)
    };
    let journal: HashMap<String, i64> = {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT revision_id, asked::bigint FROM drive_pins WHERE drive_file_id=$1",
        )
        .bind(&world.drive_file)
        .fetch_all(&world.base.pool)
        .await
        .unwrap();
        rows.into_iter().collect()
    };
    let mut asked: HashMap<&str, i64> = HashMap::new();
    for request in &requests {
        let id = request.revision.as_str();
        ensure!(
            !(request.was_head && request.shown_as_head),
            "the head {id} was pinned, though Drive had shown it as the head"
        );
        ensure!(
            !own.iter().any(|w| w.revision == id),
            "Aulora's own {id} was pinned"
        );
        *asked.entry(id).or_default() += 1;
        let journalled = journal.get(id).copied().unwrap_or(0);
        ensure!(
            asked[id] <= journalled,
            "{id} was asked to be pinned with no intent on record"
        );
    }
    let wrong = "SELECT p.revision_id FROM drive_pins p JOIN drive_links l
                 ON l.drive_file_id=p.drive_file_id WHERE l.id=$1 AND (p.counted>=180
                 OR (p.state='external' AND p.asked>0))";
    let wrong = world.texts(wrong).await;
    ensure!(
        wrong.is_empty(),
        "pinned with no room, or misattributed: {wrong:?}"
    );
    Ok(())
}

/// What each gap says happened did.
async fn gaps_are_true(world: &World) -> Check {
    let gaps: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT g.reason,g.detail,g.revision_id,p.base_drive_revision FROM drive_gaps g
         LEFT JOIN drive_pushes p USING (operation) WHERE g.link_id=$1",
    )
    .bind(&world.link)
    .fetch_all(&world.base.pool)
    .await
    .unwrap();
    let state = world.fake.state();
    let file = &state.files[&world.drive_file];
    for (reason, detail, revision, base) in gaps {
        let id = revision.as_deref().unwrap_or_default();
        let is = |what: &str| state.was_wrong(what, id);
        let gone = |id: &str| file.revisions.iter().any(|r| r.id == id && r.gone);
        let pins = file.revisions.iter().filter(|r| r.pinned).count();
        let true_ = match (reason.as_str(), detail.as_str()) {
            ("G1", _) => is("left out"),
            ("G2", _) => gone(id) || is("denied"),
            // At Drive's limit only if a listing hid that from the count (RT5e).
            ("G3", "pin denied or failed") => {
                let hidden =
                    |r: &crate::common::fake::Rev| r.pinned && state.was_wrong("left out", &r.id);
                is("not pinned") && (pins < 200 || file.revisions.iter().any(hidden))
            }
            ("G3", "Drive gave no clear answer about it") => gone(id) || is("denied"),
            ("G4", "download denied or failed") => is("not served"),
            ("G5", "pin-headroom") => pins >= 180,
            ("G5", "pin-reserve") => pins >= 120,
            ("G5", "pin-limit") => pins >= 200 && is("not pinned"),
            ("G6", "byte verification failed") => is("served wrong"),
            ("G7", "missing boundary") => {
                let base = base.as_deref().unwrap_or_default();
                state.was_wrong("left out", base) || gone(base)
            }
            _ => true,
        };
        ensure!(true_, "{reason} {detail} is not true of {id}");
    }
    Ok(())
}

/// A block says what it waits for, and there is such a thing.
async fn blocks_name_something(world: &World) -> Check {
    let empty = world
        .texts(
            "SELECT h.reason FROM drive_halts h WHERE h.link_id=$1 AND h.closed_at IS NULL
             AND ((h.reason LIKE 'interval%' AND NOT EXISTS (SELECT FROM drive_owed o
                 WHERE o.link_id=$1 AND o.kind='interval' AND o.closed_at IS NULL))
               OR (h.reason LIKE 'Drive lists%' AND NOT EXISTS (SELECT FROM drive_owed o
                 WHERE o.link_id=$1 AND o.kind IN ('revision','interval')
                 AND o.closed_at IS NULL)))",
        )
        .await;
    ensure!(
        empty.is_empty(),
        "blocked for nothing that is owed: {empty:?}"
    );
    Ok(())
}

/// Stops that keep an inspection from Drive altogether.
const OUT_OF_REACH: [&str; 7] = [
    "grant",
    "access",
    "audience",
    "trash",
    "moved",
    "no longer shared",
    "Google document",
];

/// At the end of a history, with time and rereads behind it: whatever Drive showed
/// is in the log, or a gap says why it is not. Only the head may wait, for a pull,
/// and a late completion of Aulora's own, for its review. A listing that gives a revision other
/// bytes than any session had says that it is no such completion, and with no review left to wait
/// for there is none.
pub async fn recovered(world: &World) -> Check {
    let judged = match nothing_left(world).await {
        Ok(()) => super::nobody_sees_more(world, true).await,
        left => left,
    };
    super::shown(world, judged).await
}

async fn nothing_left(world: &World) -> Check {
    let status = world.status().await;
    let barred = |r: &String| OUT_OF_REACH.iter().any(|why| r.contains(why));
    if status.reasons.iter().any(barred) {
        return Ok(());
    }
    // Nothing of Aulora's displaced anything here, so no pin was spent on it.
    let wrote = "SELECT count(*) FROM drive_pushes WHERE link_id=$1 AND may_have_written";
    if world.count(wrote).await == 0 && state(world).await != "blocked" {
        return Ok(());
    }
    let left = ids(
        world,
        "SELECT r.revision_id FROM drive_revisions r WHERE r.link_id=$1 AND r.imported IS NULL
           AND r.held IS NULL AND r.lost IS NULL AND r.attributed_to IS NULL AND NOT r.linked
           AND (r.annotation IS NULL OR EXISTS (SELECT FROM drive_observations b
             WHERE b.link_id=$1 AND b.revision_id=r.revision_id AND b.source='snapshot'
             AND b.version IS NULL AND NOT EXISTS (SELECT FROM drive_sessions s
               WHERE s.link_id=$1 AND s.md5=b.md5 AND s.size=b.size))
             OR NOT EXISTS (SELECT FROM drive_gaps g WHERE g.link_id=$1 AND g.reason='G8'
               AND NOT EXISTS (SELECT FROM drive_reviews v WHERE v.gap_id=g.id)))
           AND EXISTS (SELECT FROM drive_owed o WHERE o.link_id=$1
             AND o.closed_at IS NULL AND (o.subject=r.revision_id OR o.subject=r.candidate_of))
           AND r.revision_id<>(SELECT revision_id FROM drive_observations WHERE link_id=$1
             AND version IS NOT NULL ORDER BY version DESC,
             source IN ('upload_response','status_query'), seq LIMIT 1)",
    )
    .await;
    ensure!(left.is_empty(), "never recovered nor given up: {left:?}");
    let blocked = state(world).await == "blocked";
    // A person's to end: a conflict, or a revision nobody could fetch.
    let waits = ["Drive lists a revision", "diverged"];
    let doubt = |r: &String| waits.iter().any(|w| r.starts_with(w));
    ensure!(
        !blocked || status.reasons.iter().all(doubt),
        "still blocked with nothing left to do: {:?}",
        status.reasons
    );
    Ok(())
}
