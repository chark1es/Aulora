//! The observation ledger. Rows are only added.

use crate::{
    Error,
    drive::{Head, RevisionMeta},
    rules::{proof::Sighting, pull::Seen},
};
use sqlx::{AssertSqlSafe, PgConnection};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Source {
    Link,
    Precheck,
    Snapshot,
    HeadRead,
    InWindow,
    UploadResponse,
    StatusQuery,
    Changes,
    /// `revisions.get`, or the reply to a pin.
    Revision,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Self::Link => "link",
            Self::Precheck => "precheck",
            Self::Snapshot => "snapshot",
            Self::HeadRead => "head",
            Self::InWindow => "in_window",
            Self::UploadResponse => "upload_response",
            Self::StatusQuery => "status_query",
            Self::Changes => "changes",
            Self::Revision => "revision",
        }
    }
}

/// One thing Drive said about one revision.
#[derive(Clone, Debug)]
pub(crate) struct Obs {
    pub revision: String,
    pub md5: Option<String>,
    pub size: Option<u64>,
    pub version: Option<i64>,
    pub modified_time: Option<String>,
    pub keep_forever: Option<bool>,
    pub last_user: Option<String>,
}

impl Obs {
    pub fn head(head: &Head) -> Self {
        Self {
            revision: head.revision.clone(),
            md5: Some(head.md5.clone()),
            size: Some(head.size),
            version: Some(head.version),
            modified_time: None,
            keep_forever: None,
            last_user: None,
        }
    }

    pub fn listed(entry: &RevisionMeta) -> Self {
        Self {
            revision: entry.id.clone(),
            md5: Some(entry.md5.clone()),
            size: Some(entry.size),
            version: None,
            modified_time: Some(entry.modified_time.clone()),
            keep_forever: Some(entry.keep_forever),
            last_user: entry.last_user.clone(),
        }
    }
}

/// The bytes of revision `r`, as Drive stated them where it was read itself: by
/// `revisions.get` if it was asked, or else in the last listing or head read. The reply to an
/// upload is left out. It says which revision the upload became, and if it names another one, it
/// gives that one the upload's bytes.
macro_rules! bytes_read {
    () => {
        "SELECT o.md5, o.size FROM drive_observations o WHERE o.link_id=$1
           AND o.revision_id=r.revision_id AND o.md5 IS NOT NULL
           AND o.source NOT IN ('upload_response','status_query')
         ORDER BY o.source='revision' DESC, o.seq DESC LIMIT 1"
    };
}

/// The sessions `s` that carried what was read of revision `r`, with their pushes `p`. Both whether
/// the log has its bytes and whether to leave it alone go by these, and not by any other session
/// that a reply matched it to. One whose save has lost its bytes to retention, `k`, has none to give.
macro_rules! carried {
    () => {
        concat!(
            "(",
            bytes_read!(),
            ") b JOIN drive_sessions s ON s.link_id=$1 AND s.md5=b.md5
               AND s.size=coalesce(b.size,s.size) JOIN drive_pushes p ON p.operation=s.operation
               JOIN file_object_refs k ON k.revision_id=p.queued_revision"
        )
    };
}

/// Whether revision `r` may be one of our own uploads: it was matched to a session, and what was
/// read of it bears that out. A match may rest on a wrong reply, and then `r` is somebody else's
/// version that our write displaced.
macro_rules! may_be_ours {
    () => {
        concat!(
            "(r.annotation IS NOT NULL AND EXISTS (SELECT FROM ",
            carried!(),
            "))"
        )
    };
}

pub(super) use {bytes_read, carried, may_be_ours};

/// Where an observation belongs.
#[derive(Clone, Copy)]
pub(crate) struct Entry<'a> {
    pub link: &'a str,
    pub source: Source,
    pub operation: Option<&'a str>,
    pub at: i64,
    /// False only for a planted bug.
    pub ordered: bool,
    /// True only for a planted bug.
    pub by_seq: bool,
    /// True only for a planted bug.
    pub still_gone: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Recorded {
    pub seq: i64,
    /// When Drive's answer was in hand.
    pub at: i64,
    /// The ID was seen before with another MD5 or size (R20).
    pub contradicts: bool,
}

/// Lock a link's ledger until the transaction ends (position 5 of the lock
/// order). Every observation is inserted under it, so that within a link `seq`
/// order is commit order: a row that cannot yet be seen has a higher `seq` than
/// every row that can. A transaction writing for several links locks them by ID.
pub(crate) async fn lock_ledger(db: &mut PgConnection, link: &str) -> Result<(), Error> {
    sqlx::query("SELECT 1 FROM drive_links WHERE id=$1 FOR NO KEY UPDATE")
        .bind(link)
        .execute(db)
        .await?;
    Ok(())
}

/// Lock a link's row and its copy's, in the order of their IDs.
pub(crate) async fn lock_links(
    db: &mut PgConnection,
    link: &str,
    copy: Option<&str>,
) -> Result<(), Error> {
    let mut ids = vec![link];
    ids.extend(copy);
    ids.sort_unstable();
    for id in ids {
        lock_ledger(db, id).await?;
    }
    Ok(())
}

/// Note that this transaction adds observations. The log's own commits judge by a
/// snapshot older than their lock on the link; changing the row makes one that
/// missed this start again, so that it never judges by less than there is.
pub(crate) async fn note_observing(db: &mut PgConnection, link: &str) -> Result<(), Error> {
    sqlx::query("UPDATE drive_links SET observed=observed+1 WHERE id=$1")
        .bind(link)
        .execute(db)
        .await?;
    Ok(())
}

/// What a complete listing held: how many revisions, and which of them pinned.
pub(crate) async fn note_history(
    db: &mut PgConnection,
    link: &str,
    listing: &[RevisionMeta],
    at: i64,
) -> Result<(), Error> {
    let pinned = listing.iter().filter(|r| r.keep_forever).map(|r| &r.id);
    let pinned: serde_json::Value = pinned.cloned().collect();
    sqlx::query("UPDATE drive_links SET listed=$2, listed_pinned=$3, listed_at=$4 WHERE id=$1")
        .bind(link)
        .bind(i32::try_from(listing.len()).unwrap_or(i32::MAX))
        .bind(pinned.to_string())
        .bind(at)
        .execute(db)
        .await?;
    Ok(())
}

/// The newest row of a link's ledger. Under its lock, every row there is.
pub(crate) async fn last_seq(db: &mut PgConnection, link: &str) -> Result<i64, Error> {
    Ok(
        sqlx::query_scalar("SELECT coalesce(max(seq),0) FROM drive_observations WHERE link_id=$1")
            .bind(link)
            .fetch_one(db)
            .await?,
    )
}

/// Whether any observation says the head at `version` or later is not this one. The caller has
/// read this one at that version, so a reply to an upload that names another there is wrong.
pub(crate) async fn head_moved(
    db: &mut PgConnection,
    link: &str,
    version: i64,
    revision: &str,
    md5: &str,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_observations WHERE link_id=$1 AND version>=$2
         AND (revision_id<>$3 OR md5 IS DISTINCT FROM $4)
         AND (version>$2 OR source NOT IN ('upload_response','status_query')))",
    )
    .bind(link)
    .bind(version)
    .bind(revision)
    .bind(md5)
    .fetch_one(db)
    .await?)
}

/// The row that says just what this listing says of a revision, if that is still the last word: no
/// listing after it said anything else, and nothing gave the revision other bytes. One that Drive
/// had denied is news, however often it was listed before.
///
/// Every hour a link's history is listed, up to a thousand revisions, and it hardly ever changes.
/// What the proofs ask is when something was first seen, and which bytes came last.
async fn listed_before(db: &mut PgConnection, link: &str, obs: &Obs) -> Result<Option<i64>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT o.seq FROM drive_observations o
           JOIN drive_revisions r ON r.link_id=o.link_id AND r.revision_id=o.revision_id
         WHERE o.link_id=$1 AND o.revision_id=$2 AND o.source='snapshot' AND o.version IS NULL
         AND o.md5 IS NOT DISTINCT FROM $3 AND o.size IS NOT DISTINCT FROM $4
         AND o.modified_time IS NOT DISTINCT FROM $5 AND o.keep_forever IS NOT DISTINCT FROM $6
         AND o.last_user IS NOT DISTINCT FROM $7
         AND r.missed=0 AND r.lost IS NULL
         AND NOT EXISTS (SELECT FROM drive_observations n WHERE n.link_id=$1
           AND n.revision_id=$2 AND n.seq>o.seq
           AND ((n.source='snapshot' AND n.version IS NULL)
             OR n.md5 IS DISTINCT FROM $3 OR n.size IS DISTINCT FROM $4))",
    )
    .bind(link)
    .bind(&obs.revision)
    .bind(&obs.md5)
    .bind(obs.size.map(|s| s as i64))
    .bind(&obs.modified_time)
    .bind(obs.keep_forever)
    .bind(&obs.last_user)
    .fetch_optional(db)
    .await?)
}

/// Add one row, unless a listing only repeats itself. Only `observe::take` calls this: it also
/// accounts for the revision.
pub(crate) async fn observe(
    db: &mut PgConnection,
    entry: Entry<'_>,
    obs: &Obs,
) -> Result<Recorded, Error> {
    let size = obs.size.map(|s| s as i64);
    if entry.ordered {
        lock_ledger(db, entry.link).await?;
    }
    if matches!(entry.source, Source::Snapshot)
        && obs.version.is_none()
        && let Some(seq) = listed_before(db, entry.link, obs).await?
    {
        return Ok(Recorded {
            seq,
            at: entry.at,
            // If it does, that was noted with the first one.
            contradicts: false,
        });
    }
    let seq = sqlx::query_scalar::<_, i64>(
        "INSERT INTO drive_observations(link_id,source,operation,at,revision_id,md5,size,version,
         modified_time,keep_forever,last_user) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
         RETURNING seq",
    )
    .bind(entry.link)
    .bind(entry.source.as_str())
    .bind(entry.operation)
    .bind(entry.at)
    .bind(&obs.revision)
    .bind(&obs.md5)
    .bind(size)
    .bind(obs.version)
    .bind(&obs.modified_time)
    .bind(obs.keep_forever)
    .bind(&obs.last_user)
    .fetch_one(&mut *db)
    .await?;
    // Seen again after Drive said it was gone, that was no proof, and neither is what Drive says
    // next on its own. Pinned by somebody after Aulora could not pin it, it can be read after all.
    let read = !matches!(entry.source, Source::UploadResponse | Source::StatusQuery);
    let contradicts = sqlx::query_scalar::<_, bool>(
        "INSERT INTO drive_revisions AS r (link_id,revision_id,first_seq,md5,size,modified_time,
           seen_over) VALUES ($1,$2,$3,$4,$5,$6,(SELECT pair_revision FROM drive_links WHERE id=$1))
         ON CONFLICT (link_id,revision_id) DO UPDATE SET
         md5=coalesce(r.md5, excluded.md5), size=coalesce(r.size, excluded.size),
         modified_time=coalesce(r.modified_time, excluded.modified_time),
         lost=CASE WHEN (r.lost='G2' AND NOT $9) OR (r.lost IN ('G3','G5') AND $7)
           OR (r.lost IS NOT NULL AND r.missed>0 AND $8 AND NOT $9) THEN NULL ELSE r.lost END,
         tries=CASE WHEN r.lost='G2' OR (r.lost IN ('G3','G5') AND $7)
           OR (r.lost IS NOT NULL AND r.missed>0 AND $8) THEN 0 ELSE r.tries END,
         missed=CASE WHEN $8 THEN 0 ELSE r.missed END
         RETURNING coalesce(md5<>$4, false) OR coalesce(size<>$5, false)",
    )
    .bind(entry.link)
    .bind(&obs.revision)
    .bind(seq)
    .bind(&obs.md5)
    .bind(size)
    .bind(&obs.modified_time)
    .bind(obs.keep_forever.unwrap_or(false))
    .bind(read)
    .bind(entry.still_gone)
    .fetch_one(db)
    .await?;
    Ok(Recorded {
        seq,
        at: entry.at,
        contradicts,
    })
}

/// Each content that was ever stated for a revision, with the first row that did. The rules ask
/// whether something was there by then, and never how often.
pub(crate) async fn sightings(db: &mut PgConnection, link: &str) -> Result<Vec<Sighting>, Error> {
    let rows = sqlx::query_as::<_, (i64, String, Option<String>, Option<i64>)>(
        "SELECT min(seq),revision_id,md5,size FROM drive_observations WHERE link_id=$1
         GROUP BY revision_id,md5,size ORDER BY 1",
    )
    .bind(link)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(seq, revision, md5, size)| Sighting {
            seq,
            revision,
            md5,
            size: size.map(|s| s as u64),
        })
        .collect())
}

/// The head observation with the highest version, of those before `before`. The reply to an upload
/// counts, or a stale read after it would pass for the newest. At one version a reading goes
/// before it: the reply may name the revision that the upload displaced.
pub(crate) async fn newest_head(
    db: &mut PgConnection,
    link: &str,
    before: i64,
) -> Result<Option<Seen>, Error> {
    let row = sqlx::query_as::<_, (i64, String, Option<String>)>(
        "SELECT version,revision_id,md5 FROM drive_observations
         WHERE link_id=$1 AND version IS NOT NULL AND seq<$2
         ORDER BY version DESC, source IN ('upload_response','status_query'), seq LIMIT 1",
    )
    .bind(link)
    .bind(before)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(version, revision, md5)| Seen {
        version,
        revision,
        md5: md5.unwrap_or_default(),
    }))
}

/// What the ledger holds about one revision.
#[derive(Clone, Debug)]
pub(crate) struct Revision {
    pub id: String,
    pub first_seq: i64,
    pub attributed_to: Option<String>,
    pub imported: Option<i64>,
}

type RevisionRow = (String, i64, Option<String>, Option<i64>);
const REVISION: &str = "SELECT revision_id,first_seq,attributed_to,imported
    FROM drive_revisions WHERE link_id=$1";

fn revision((id, first_seq, attributed_to, imported): RevisionRow) -> Revision {
    Revision {
        id,
        first_seq,
        attributed_to,
        imported,
    }
}

pub(crate) async fn known_revision(
    db: &mut PgConnection,
    link: &str,
    id: &str,
) -> Result<Option<Revision>, Error> {
    let row =
        sqlx::query_as::<_, RevisionRow>(AssertSqlSafe(format!("{REVISION} AND revision_id=$2")))
            .bind(link)
            .bind(id)
            .fetch_optional(db)
            .await?;
    Ok(row.map(revision))
}

/// Every content that Drive has stated for a revision: mostly one. A reply may
/// have been wrong about it, and any of them may be a session's digest (R20).
pub(crate) async fn contents(
    db: &mut PgConnection,
    link: &str,
    id: &str,
) -> Result<Vec<(Option<String>, Option<u64>)>, Error> {
    let rows = sqlx::query_as::<_, (Option<String>, Option<i64>)>(
        "SELECT DISTINCT md5,size FROM drive_observations WHERE link_id=$1 AND revision_id=$2
         ORDER BY 1,2",
    )
    .bind(link)
    .bind(id)
    .fetch_all(db)
    .await?;
    let content = |(md5, size): (_, Option<i64>)| (md5, size.map(|s| s as u64));
    Ok(rows.into_iter().map(content).collect())
}

/// A revision came back with bytes nobody had seen it with: match it again.
pub(crate) async fn uncheck_new_content(
    db: &mut PgConnection,
    link: &str,
    id: &str,
    seq: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_revisions r SET checked=false FROM drive_observations n
         WHERE r.link_id=$1 AND r.revision_id=$2 AND n.seq=$3 AND NOT EXISTS
           (SELECT FROM drive_observations o WHERE o.link_id=$1 AND o.revision_id=$2
            AND o.seq<$3 AND o.md5 IS NOT DISTINCT FROM n.md5
            AND o.size IS NOT DISTINCT FROM n.size)",
    )
    .bind(link)
    .bind(id)
    .bind(seq)
    .execute(db)
    .await?;
    Ok(())
}

/// Revisions not yet matched against every digest.
pub(crate) async fn unchecked(db: &mut PgConnection, link: &str) -> Result<Vec<Revision>, Error> {
    let rows = sqlx::query_as::<_, RevisionRow>(AssertSqlSafe(format!(
        "{REVISION} AND NOT checked ORDER BY first_seq"
    )))
    .bind(link)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(revision).collect())
}

pub(crate) async fn mark_checked(
    db: &mut PgConnection,
    link: &str,
    id: &str,
    annotation: Option<&str>,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_revisions SET checked=true, annotation=coalesce($3,annotation)
         WHERE link_id=$1 AND revision_id=$2",
    )
    .bind(link)
    .bind(id)
    .bind(annotation)
    .execute(db)
    .await?;
    Ok(())
}

/// Record that a Drive revision's bytes are in the log, and attributed to a
/// push if they are one's U. The import row is what makes it happen once.
pub(crate) async fn set_imported(
    db: &mut PgConnection,
    link: &str,
    drive_file: &str,
    revision: &str,
    aulora: i64,
    attributed_to: Option<&str>,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_revisions SET imported=coalesce(imported,$3),
         attributed_to=coalesce(attributed_to,$4) WHERE link_id=$1 AND revision_id=$2",
    )
    .bind(link)
    .bind(revision)
    .bind(aulora)
    .bind(attributed_to)
    .execute(&mut *db)
    .await?;
    sqlx::query("INSERT INTO drive_imports VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING")
        .bind(link)
        .bind(drive_file)
        .bind(revision)
        .bind(aulora)
        .execute(db)
        .await?;
    Ok(())
}
