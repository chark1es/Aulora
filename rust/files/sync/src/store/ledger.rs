//! The observation ledger. Rows are only added.

use crate::{
    Error,
    drive::{Head, RevisionMeta},
    rules::{proof::Sighting, pull::Seen},
};
use sqlx::PgConnection;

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

/// The newest row of a link's ledger. Under its lock, every row there is.
pub(crate) async fn last_seq(db: &mut PgConnection, link: &str) -> Result<i64, Error> {
    Ok(
        sqlx::query_scalar("SELECT coalesce(max(seq),0) FROM drive_observations WHERE link_id=$1")
            .bind(link)
            .fetch_one(db)
            .await?,
    )
}

/// Whether any observation says the head at `version` or later is not this one.
pub(crate) async fn head_moved(
    db: &mut PgConnection,
    link: &str,
    version: i64,
    revision: &str,
    md5: &str,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_observations WHERE link_id=$1 AND version>=$2
         AND (revision_id<>$3 OR md5 IS DISTINCT FROM $4))",
    )
    .bind(link)
    .bind(version)
    .bind(revision)
    .bind(md5)
    .fetch_one(db)
    .await?)
}

/// Add one row. Only `observe::take` calls this: it also accounts for the revision.
pub(crate) async fn observe(
    db: &mut PgConnection,
    entry: Entry<'_>,
    obs: &Obs,
) -> Result<Recorded, Error> {
    let size = obs.size.map(|s| s as i64);
    if entry.ordered {
        lock_ledger(db, entry.link).await?;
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
    let contradicts = sqlx::query_scalar::<_, bool>(
        "INSERT INTO drive_revisions(link_id,revision_id,first_seq,md5,size,modified_time)
         VALUES ($1,$2,$3,$4,$5,$6)
         ON CONFLICT (link_id,revision_id) DO UPDATE SET
         md5=coalesce(drive_revisions.md5, excluded.md5),
         size=coalesce(drive_revisions.size, excluded.size),
         modified_time=coalesce(drive_revisions.modified_time, excluded.modified_time)
         RETURNING coalesce(md5<>$4, false) OR coalesce(size<>$5, false)",
    )
    .bind(entry.link)
    .bind(&obs.revision)
    .bind(seq)
    .bind(&obs.md5)
    .bind(size)
    .bind(&obs.modified_time)
    .fetch_one(db)
    .await?;
    Ok(Recorded {
        seq,
        at: entry.at,
        contradicts,
    })
}

pub(crate) async fn sightings(db: &mut PgConnection, link: &str) -> Result<Vec<Sighting>, Error> {
    let rows = sqlx::query_as::<_, (i64, String, Option<String>, Option<i64>)>(
        "SELECT seq,revision_id,md5,size FROM drive_observations WHERE link_id=$1 ORDER BY seq",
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

/// The head observation with the highest version, of those before `before`.
pub(crate) async fn newest_head(
    db: &mut PgConnection,
    link: &str,
    before: i64,
) -> Result<Option<Seen>, Error> {
    let row = sqlx::query_as::<_, (i64, String, Option<String>)>(
        "SELECT version,revision_id,md5 FROM drive_observations
         WHERE link_id=$1 AND version IS NOT NULL AND seq<$2 ORDER BY version DESC, seq LIMIT 1",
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
    pub md5: Option<String>,
    pub size: Option<u64>,
    pub attributed_to: Option<String>,
    pub imported: Option<i64>,
}

type RevisionRow = (
    String,
    i64,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<i64>,
);
const REVISION: &str = "SELECT revision_id,first_seq,md5,size,attributed_to,imported
    FROM drive_revisions WHERE link_id=$1";

fn revision((id, first_seq, md5, size, attributed_to, imported): RevisionRow) -> Revision {
    Revision {
        id,
        first_seq,
        md5,
        size: size.map(|s| s as u64),
        attributed_to,
        imported,
    }
}

pub(crate) async fn known_revision(
    db: &mut PgConnection,
    link: &str,
    id: &str,
) -> Result<Option<Revision>, Error> {
    let row = sqlx::query_as::<_, RevisionRow>(&format!("{REVISION} AND revision_id=$2"))
        .bind(link)
        .bind(id)
        .fetch_optional(db)
        .await?;
    Ok(row.map(revision))
}

/// Revisions not yet matched against every digest.
pub(crate) async fn unchecked(db: &mut PgConnection, link: &str) -> Result<Vec<Revision>, Error> {
    let rows =
        sqlx::query_as::<_, RevisionRow>(&format!("{REVISION} AND NOT checked ORDER BY first_seq"))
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
