//! The invariants, judged from the fake's true history against what the engine
//! recorded. The engine never reads that history.

// Before the modules, which use it too.
macro_rules! ensure {
    ($holds:expr, $($why:tt)*) => {
        if !$holds {
            return Err(format!($($why)*));
        }
    };
}

mod access;
mod captures;
mod dump;

#[allow(unused_imports)]
pub use captures::recovered;
pub use dump::dump;

use super::{World, Writer, fake::Write};
use access::nobody_sees_more;
use sqlx::AssertSqlSafe;
use std::collections::{BTreeSet, HashMap, HashSet};

type Check = Result<(), String>;

/// What the engine recorded for one link.
struct Records {
    state: String,
    reasons: Vec<String>,
    /// As an editor sees them.
    notices: Vec<String>,
    pair_revision: i64,
    pair_drive: String,
    /// Drive revision to the Aulora revision holding its bytes.
    imports: HashMap<String, i64>,
    attributed: HashMap<String, String>,
    /// The details of everything still owed.
    owed: Vec<String>,
    /// Drive revision to the Aulora revision with its recovered bytes.
    held: HashMap<String, i64>,
    /// The gaps that name a revision whose bytes are not coming, but for those that say it is gone.
    lost: HashSet<String>,
    /// When the bytes of a revision were captured. From then on it may be gone over.
    captured: HashMap<String, i64>,
    /// The row in which a revision was first asked for by its ID, which comes before its capture.
    asked: HashMap<String, i64>,
    /// Each time that Drive had said often enough that it does not have a revision (G2), with the
    /// ledger's newest row then, if that was written down.
    gone: Vec<(String, i64, Option<i64>)>,
    /// When one of those was read all the same: its row and the time.
    read: Vec<(String, i64, i64)>,
    /// The operations that a G8 names.
    doubted: HashSet<String>,
    /// The saves carried by a push whose G8 a person has reviewed.
    reviewed: HashSet<String>,
    annotated: HashSet<String>,
    /// In the ledger, and not yet matched against the sessions' digests.
    unmatched: HashSet<String>,
    /// When each revision was first written down: row and time.
    first_seen: HashMap<String, (i64, i64)>,
    sessions: HashMap<String, Session>,
    /// Each last chunk that left: its push, when that was recorded, and the ledger's newest row.
    sends: Vec<(String, i64, i64)>,
    /// Aulora revision to (digest, whether its bytes are kept).
    revisions: HashMap<i64, (Vec<u8>, bool)>,
}

struct Session {
    operation: String,
    /// The newest ledger row when its final chunk was first recorded.
    floor_seq: i64,
    /// When its last payload was recorded.
    sent_at: i64,
    /// When its watch could end.
    watched_until: i64,
}

async fn records(world: &World) -> Records {
    let status = world.status().await;
    Records {
        state: state(world).await,
        reasons: status.reasons,
        notices: status.notices,
        pair_revision: status.revision,
        pair_drive: status.drive_revision,
        imports: pairs(
            world,
            "SELECT remote_revision_id,revision_id FROM drive_imports WHERE link_id=$1",
        )
        .await,
        attributed: pairs(
            world,
            "SELECT revision_id,attributed_to FROM drive_revisions
             WHERE link_id=$1 AND attributed_to IS NOT NULL",
        )
        .await,
        owed: world
            .texts("SELECT detail FROM drive_owed WHERE link_id=$1 AND closed_at IS NULL")
            .await,
        held: pairs(
            world,
            "SELECT revision_id,held FROM drive_revisions WHERE link_id=$1 AND held IS NOT NULL",
        )
        .await,
        lost: ids(
            world,
            "SELECT revision_id FROM drive_gaps WHERE link_id=$1 AND revision_id IS NOT NULL
             AND reason IN ('G3','G4','G5','G6')",
        )
        .await,
        captured: pairs(
            world,
            "SELECT revision_id,min(at) FROM drive_captures WHERE link_id=$1 GROUP BY 1",
        )
        .await,
        asked: pairs(
            world,
            "SELECT revision_id,min(seq) FROM drive_observations
             WHERE link_id=$1 AND source='revision' GROUP BY 1",
        )
        .await,
        gone: gone(world).await,
        read: read(world).await,
        doubted: ids(
            world,
            "SELECT operation FROM drive_gaps
             WHERE link_id=$1 AND reason='G8' AND operation IS NOT NULL",
        )
        .await,
        reviewed: ids(
            world,
            "SELECT p.queued_revision::text FROM drive_gaps g JOIN drive_reviews r ON r.gap_id=g.id
             JOIN drive_pushes p ON p.operation=g.operation WHERE g.link_id=$1",
        )
        .await,
        annotated: ids(
            world,
            "SELECT revision_id FROM drive_revisions
             WHERE link_id=$1 AND annotation IS NOT NULL",
        )
        .await,
        unmatched: ids(world, UNMATCHED).await,
        first_seen: first_seen(world).await,
        sessions: sessions(world).await,
        sends: sends(world).await,
        revisions: kept(world).await,
    }
}

/// The gap is written once for a revision. If it was seen after that and then gone again, what
/// stands in its row says so: three answers, the last at least eleven minutes after the first.
async fn gone(world: &World) -> Vec<(String, i64, Option<i64>)> {
    sqlx::query_as(
        "SELECT revision_id,at,(evidence::json->>'last')::bigint FROM drive_gaps
         WHERE link_id=$1 AND reason='G2'
           AND revision_id IS NOT NULL
         UNION ALL SELECT revision_id,missed_from+660000,NULL FROM drive_revisions
         WHERE link_id=$1 AND lost='G2' AND missed_from IS NOT NULL",
    )
    .bind(&world.link)
    .fetch_all(&world.base.pool)
    .await
    .unwrap()
}

/// What the answer to an upload names was not read.
async fn read(world: &World) -> Vec<(String, i64, i64)> {
    sqlx::query_as(
        "SELECT revision_id,seq,at FROM drive_observations o WHERE link_id=$1
         AND source NOT IN ('upload_response','status_query') AND EXISTS (SELECT FROM drive_gaps g
           WHERE g.link_id=$1 AND g.reason='G2' AND g.revision_id=o.revision_id)",
    )
    .bind(&world.link)
    .fetch_all(&world.base.pool)
    .await
    .unwrap()
}

async fn state(world: &World) -> String {
    let query = "SELECT drive_state(id) FROM drive_links WHERE id=$1";
    world.texts(query).await.remove(0)
}

async fn first_seen(world: &World) -> HashMap<String, (i64, i64)> {
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT r.revision_id, o.seq, o.at FROM drive_revisions r
         JOIN drive_observations o ON o.seq=r.first_seq WHERE r.link_id=$1",
    )
    .bind(&world.link)
    .fetch_all(&world.base.pool)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(r, seq, at)| (r, (seq, at)))
        .collect()
}

async fn sessions(world: &World) -> HashMap<String, Session> {
    let rows: Vec<(String, String, i64, i64, i64)> = sqlx::query_as(
        "SELECT id, operation, floor_seq, coalesce(payload_at,0),
           greatest(created_at,payload_at,status_at)
         FROM drive_sessions WHERE link_id=$1",
    )
    .bind(&world.link)
    .fetch_all(&world.base.pool)
    .await
    .unwrap();
    let session = |(id, operation, floor_seq, sent_at, last)| {
        let watched_until = last + aulora_drive_sync::rules::WATCH_MS;
        let session = Session {
            operation,
            floor_seq,
            sent_at,
            watched_until,
        };
        (id, session)
    };
    rows.into_iter().map(session).collect()
}

async fn sends(world: &World) -> Vec<(String, i64, i64)> {
    sqlx::query_as(
        "SELECT w.operation,w.sent_at,w.sent_seq FROM drive_windows w
         JOIN drive_pushes p ON p.operation=w.operation
         WHERE p.link_id=$1 AND w.sent_at IS NOT NULL AND w.sent_seq IS NOT NULL",
    )
    .bind(&world.link)
    .fetch_all(&world.base.pool)
    .await
    .unwrap()
}

const UNMATCHED: &str = "SELECT revision_id FROM drive_revisions WHERE link_id=$1 AND NOT checked";

/// Every Aulora revision of the file, with whether its bytes are kept.
async fn kept(world: &World) -> HashMap<i64, (Vec<u8>, bool)> {
    let rows: Vec<(i64, Vec<u8>, bool)> = sqlx::query_as(
        "SELECT v.id, v.digest, EXISTS (SELECT FROM file_object_refs r WHERE r.revision_id=v.id)
         FROM file_revisions v WHERE v.file_id=$1",
    )
    .bind(&world.file)
    .fetch_all(&world.base.pool)
    .await
    .unwrap();
    rows.into_iter().map(|(i, d, k)| (i, (d, k))).collect()
}

async fn ids(world: &World, query: &str) -> HashSet<String> {
    world.texts(query).await.into_iter().collect()
}

/// Two columns of the link's rows, by the first.
async fn pairs<T>(world: &World, query: &str) -> HashMap<String, T>
where
    T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
{
    let rows: Vec<(String, T)> = sqlx::query_as(AssertSqlSafe(query))
        .bind(&world.link)
        .fetch_all(&world.base.pool)
        .await
        .unwrap();
    rows.into_iter().collect()
}

/// What could be known when one send was recorded.
#[derive(Clone, Copy)]
struct Knew {
    /// The time. The virtual clock stands still while nobody waits, so what came after can have the
    /// same.
    at: i64,
    /// The ledger's newest row. Whatever rests on a later one came after the send.
    row: i64,
    /// The same, or no limit if nobody can say which send it was.
    limit: i64,
}

impl Knew {
    const EVERYTHING: Self = Self {
        at: i64::MAX,
        row: i64::MAX,
        limit: i64::MAX,
    };
}

impl Records {
    fn operation(&self, session: &str) -> Option<&String> {
        self.sessions.get(session).map(|s| &s.operation)
    }

    /// A late completion that Aulora was shown is never silent (L1, L4): its
    /// push has a G8, or the revision its note. It may wait for the next pull,
    /// which `matched` holds it to.
    fn noticed(&self, revision: &str, session: &str) -> bool {
        self.attributed.contains_key(revision)
            || self.unmatched.contains(revision)
            || self.annotated.contains(revision)
            || self
                .operation(session)
                .is_some_and(|operation| self.doubted.contains(operation))
    }

    /// Whether another writer's revision is in the log, or something still owed or
    /// a gap that says why it is not names it. No other gap or halt is a record.
    fn says(&self, revision: &str) -> bool {
        let named = format!("\"{revision}\"");
        self.imports.contains_key(revision)
            || self.held.contains_key(revision)
            || self.lost.contains(revision)
            || self.is_gone(revision, Knew::EVERYTHING)
            || self.owed.iter().any(|d| d.contains(&named))
    }

    /// Whether the revision's bytes were in the log by then.
    fn is_captured(&self, revision: &str, knew: Knew) -> bool {
        let before = |at: &i64| match *at == knew.at {
            true => self
                .asked
                .get(revision)
                .is_some_and(|row| *row <= knew.limit),
            false => *at < knew.at,
        };
        self.captured.get(revision).is_some_and(before)
    }

    /// Whether Drive had said by then that it does not have the revision, and it was not read again
    /// after that. Seen again, it is there, whatever a gap says.
    fn is_gone(&self, revision: &str, knew: Knew) -> bool {
        let said = self.gone.iter().filter(|(of, ..)| of == revision);
        let mut said = said.filter(|(_, since, last)| {
            *since <= knew.at && last.is_none_or(|last| last <= knew.limit)
        });
        said.any(|(_, since, last)| {
            let back = |(of, row, when): &(String, i64, i64)| {
                let after = last.map_or(when > since, |last| *row > last);
                of == revision && *row <= knew.row && after
            };
            !self.read.iter().any(back)
        })
    }

    /// What could be known when the send that made this write was recorded. An upload that went on
    /// after an interruption is judged by the send that went on. If nobody can say which send it was,
    /// such as a stalled worker's, it is judged by the first.
    fn known(&self, write: &Write, session: &Session) -> Knew {
        let of = |(operation, at, _): &&(String, i64, i64)| {
            *operation == session.operation && Some(*at) == write.sent_at
        };
        // Two in one millisecond can't be told apart: then by the one that knew less.
        let rows = self.sends.iter().filter(of).map(|(_, at, row)| (*row, *at));
        match rows.min() {
            Some((row, at)) => Knew {
                at,
                row,
                limit: row,
            },
            None => Knew {
                at: session.sent_at,
                row: session.floor_seq,
                limit: i64::MAX,
            },
        }
    }

    /// When Aulora first heard of what it then went over. `row` is the newest that the send knew.
    fn heard(&self, revision: &str, session: &Session, row: i64) -> &'static str {
        match self.first_seen.get(revision) {
            None => "never written down",
            Some((seq, _)) if *seq <= row => "first seen before the send",
            Some((_, at)) if *at >= session.watched_until => "first seen after the watch",
            Some(_) => "first seen since the send",
        }
    }
}

fn keyed(world: &World, bytes: &[u8]) -> Vec<u8> {
    world.base.files.digests().content(bytes)
}

/// 1: no Aulora revision is lost or changed, and no Drive edit goes under
/// Aulora's write without a record.
async fn revisions_kept(world: &World, records: &Records) -> Check {
    for (id, (_, kept)) in &records.revisions {
        ensure!(*kept, "revision {id} lost its bytes");
    }
    for id in records.revisions.keys() {
        let bytes = world.bytes(*id).await;
        let digest = &records.revisions[id].0;
        ensure!(keyed(world, &bytes) == *digest, "revision {id} changed");
    }
    Ok(())
}

async fn base_of(world: &World, operation: &str) -> String {
    sqlx::query_scalar("SELECT base_drive_revision FROM drive_pushes WHERE operation=$1")
        .bind(operation)
        .fetch_one(&world.base.pool)
        .await
        .unwrap()
}

/// The file's writes as they happened, and what Aulora was shown of them.
fn truth(world: &World) -> (Vec<Write>, BTreeSet<String>) {
    let state = world.fake.state();
    let own = state.history.iter().filter(|w| w.file == world.drive_file);
    (own.cloned().collect(), state.disclosed.clone())
}

/// When Drive says a revision was made. The fake writes every time in one form.
fn time_of(world: &World, revision: &str) -> String {
    let state = world.fake.state();
    let revisions = &state.files[&world.drive_file].revisions;
    let found = revisions.iter().find(|r| r.id == revision);
    found.expect("a revision of the file").made.clone()
}

async fn nothing_lost(world: &World, records: &Records) -> Check {
    let (history, disclosed) = truth(world);
    for (at, write) in history.iter().enumerate() {
        let Writer::Aulora(session) = &write.writer else {
            continue;
        };
        let Some(session) = records.sessions.get(session) else {
            return Err(format!("a write through an unknown session {session}"));
        };
        let knew = records.known(write, session);
        let base = base_of(world, &session.operation).await;
        let base_at = history.iter().position(|w| w.revision == base);
        let from = base_at.ok_or("a push whose base was never head")? + 1;
        // Everyone else's writes between P and Aulora's own.
        for other in &history[from..at.max(from)] {
            if matches!(other.writer, Writer::Aulora(_)) {
                continue;
            }
            // Never shown to Aulora at all: the disclosed residual (I19).
            if !disclosed.contains(&other.revision) {
                continue;
            }
            let said = records.says(&other.revision);
            ensure!(
                said,
                "{} was displaced by {} with no record, {}",
                other.revision,
                write.revision,
                records.heard(&other.revision, session, knew.row)
            );
            // Known before the chunk left, and not known to be older than P: only
            // its bytes in the log excuse going over it, or that Drive had said it
            // was gone.
            let known = records.first_seen.get(&other.revision);
            let excused = records.is_captured(&other.revision, knew)
                || records.is_gone(&other.revision, knew);
            if !excused && known.is_some_and(|(seq, _)| *seq <= knew.row) {
                let (p, x) = (time_of(world, &base), time_of(world, &other.revision));
                ensure!(
                    x < p,
                    "{} was known to be no older than {base}, and {} went over it",
                    other.revision,
                    write.revision
                );
            }
        }
    }
    Ok(())
}

/// 2: the pair only names bytes that were head on Drive and a revision with the
/// same digest. 4: an import happens once and holds those bytes.
fn pair_and_imports(world: &World, records: &Records) -> Check {
    let pairs = [(records.pair_drive.clone(), records.pair_revision)];
    let imports = records.imports.iter().map(|(d, a)| (d.clone(), *a));
    for (drive, aulora) in pairs.into_iter().chain(imports) {
        let was_head = world
            .fake
            .state()
            .history
            .iter()
            .any(|w| w.revision == drive);
        ensure!(was_head, "{drive} was never head on Drive");
        let bytes = world.fake.bytes_of(&world.drive_file, &drive);
        let digest = &records.revisions[&aulora].0;
        ensure!(
            keyed(world, &bytes) == *digest,
            "{drive} is not revision {aulora}"
        );
    }
    ensure!(
        records.imports.contains_key(&records.pair_drive),
        "the pair's Drive revision is not recorded as held"
    );
    Ok(())
}

/// 3: whatever was accepted as U was really written by that push's session.
/// 4: a push never carries an import back, and sends each save at most once.
async fn proofs_and_echoes(world: &World, records: &Records) -> Check {
    let writes = world.fake.aulora_writes(&world.drive_file);
    let (disclosed, irregular) = {
        let state = world.fake.state();
        (state.disclosed.clone(), state.irregular.clone())
    };
    let mut carried = HashSet::new();
    for write in &writes {
        let Writer::Aulora(session) = &write.writer else {
            continue;
        };
        let (queued, imported): (i64, bool) = sqlx::query_as(
            "SELECT p.queued_revision, EXISTS (SELECT FROM file_revisions v
               WHERE v.id=p.queued_revision AND v.save_id LIKE 'sync:%')
             FROM drive_pushes p JOIN drive_sessions s ON s.operation=p.operation WHERE s.id=$1",
        )
        .bind(session)
        .fetch_one(&world.base.pool)
        .await
        .unwrap();
        ensure!(!imported, "an import was pushed back as an echo");
        if !irregular.contains(&write.revision) {
            // After a review it is sent again if Drive does not show it.
            let reviewed = records.reviewed.contains(&queued.to_string());
            let first = carried.insert(queued) || reviewed;
            ensure!(first, "save {queued} was committed twice");
        } else if disclosed.contains(&write.revision) && records.state == "active" {
            let noted = records.noticed(&write.revision, session);
            ensure!(noted, "late completion {} went unnoticed", write.revision);
        }
    }
    for (revision, operation) in &records.attributed {
        let written = writes.iter().any(|w| {
            matches!(&w.writer, Writer::Aulora(s) if records.operation(s) == Some(operation))
                && w.revision == *revision
        });
        // Naming another writer's identical upload while U was never shown
        // cannot be detected (K11, I19).
        let residual = writes.iter().any(|w| {
            matches!(&w.writer, Writer::Aulora(s) if records.operation(s) == Some(operation))
                && !disclosed.contains(&w.revision)
        });
        ensure!(
            written || residual,
            "{revision} was accepted as U without being it"
        );
    }
    Ok(())
}

/// 5: sync went on or stopped visibly. 6: no call outside the plan, and no job
/// over its budget.
async fn went_on_or_said_why(world: &World, records: &Records) -> Check {
    let violations = world.fake.violations();
    ensure!(violations.is_empty(), "forbidden calls: {violations:?}");
    nobody_sees_more(world, false).await?;
    let over = world
        .count(
            "SELECT count(*) FROM drive_jobs WHERE link_id=$1
             AND (retries>5 OR post_retries>2 OR probe_retries>5 OR
                  (kind='push' AND retries+post_retries>5))",
        )
        .await;
    ensure!(over == 0, "a job drew more retries than its budget");
    if records.state != "active" {
        ensure!(!records.reasons.is_empty(), "stopped without a reason");
        return Ok(());
    }
    // Whatever is due, the scheduler has to see it.
    world.engine.schedule().await.unwrap();
    let waiting = world
        .count("SELECT count(*) FROM drive_jobs WHERE link_id=$1 AND state='queued'")
        .await;
    // A paused job counts for nothing unless an editor is told of it.
    if waiting > 0 || !records.notices.is_empty() {
        return Ok(());
    }
    let head = world
        .base
        .files
        .head(&world.mira, &world.file)
        .await
        .unwrap();
    ensure!(
        head.id == records.pair_revision,
        "idle and silent with a save that never left"
    );
    Ok(())
}

/// Whatever a living worker was told of this file is in the ledger.
fn told_is_written(world: &World, records: &Records) -> Check {
    let (history, disclosed) = truth(world);
    for write in history.iter().filter(|w| disclosed.contains(&w.revision)) {
        let written = records.first_seen.contains_key(&write.revision);
        ensure!(
            written,
            "{} was seen and never written down",
            write.revision
        );
    }
    Ok(())
}

/// What a replayed seed prints of a failure.
async fn shown(world: &World, judged: Check) -> Check {
    if judged.is_err() && std::env::var("SIM_SEED").is_ok() {
        dump(world).await;
    }
    judged
}

pub async fn invariants(world: &World) -> Check {
    let judged = judged(world).await;
    shown(world, judged).await
}

async fn judged(world: &World) -> Check {
    let records = records(world).await;
    told_is_written(world, &records)?;
    went_on_or_said_why(world, &records).await?;
    pair_and_imports(world, &records)?;
    proofs_and_echoes(world, &records).await?;
    revisions_kept(world, &records).await?;
    nothing_lost(world, &records).await?;
    captures::judged(world, &records).await
}

/// At the end of a history, with every reread behind it: an active link has
/// matched all it ever saw against its sessions (R7).
pub async fn matched(world: &World) -> Check {
    let left = ids(world, UNMATCHED).await;
    ensure!(
        state(world).await != "active" || left.is_empty(),
        "never matched against a session: {left:?}"
    );
    Ok(())
}
