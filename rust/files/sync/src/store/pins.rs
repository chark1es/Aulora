//! The journal of pins (D17). A row belongs to a revision of a Drive file. What
//! it says of who pinned it never improves.

use crate::{Error, rules::capture::Answer};
use sqlx::PgConnection;

#[derive(Clone, Debug)]
pub(crate) struct Pin {
    pub state: String,
    pub answer: Option<String>,
}

impl Pin {
    /// A request was journalled, and nothing has shown the flag since.
    pub fn intended(&self) -> bool {
        self.state == "intended"
    }
}

pub(crate) async fn find_pin(
    db: &mut PgConnection,
    file: &str,
    revision: &str,
) -> Result<Option<Pin>, Error> {
    let row = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT state,answer FROM drive_pins WHERE drive_file_id=$1 AND revision_id=$2",
    )
    .bind(file)
    .bind(revision)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(state, answer)| Pin { state, answer }))
}

/// Pinned before any intent of Aulora's: reused, and never Aulora's own.
pub(crate) async fn insert_external(
    db: &mut PgConnection,
    file: &str,
    revision: &str,
    link: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_pins(drive_file_id,revision_id,state,link_id,prior,at,settled_at)
         VALUES ($1,$2,'external',$3,true,$4,$4) ON CONFLICT DO NOTHING",
    )
    .bind(file)
    .bind(revision)
    .bind(link)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// What is journalled before Drive is asked to pin.
pub(crate) struct Intent<'a> {
    pub file: &'a str,
    pub revision: &'a str,
    pub link: &'a str,
    pub operation: Option<&'a str>,
    /// The claim it is asked under.
    pub writer: &'a str,
    pub counted: usize,
}

pub(crate) async fn intend(
    db: &mut PgConnection,
    intent: Intent<'_>,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_pins AS p (drive_file_id,revision_id,state,link_id,operation,writer,
           prior,counted,asked,at) VALUES ($1,$2,'intended',$3,$4,$5,false,$6,1,$7)
         ON CONFLICT (drive_file_id,revision_id) DO UPDATE SET asked=p.asked+1,
           writer=excluded.writer, counted=excluded.counted, answer=NULL WHERE p.state='intended'",
    )
    .bind(intent.file)
    .bind(intent.revision)
    .bind(intent.link)
    .bind(intent.operation)
    .bind(intent.writer)
    .bind(i32::try_from(intent.counted).unwrap_or(i32::MAX))
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn record_answer(
    db: &mut PgConnection,
    file: &str,
    revision: &str,
    answer: Answer,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_pins SET answer=$3
         WHERE drive_file_id=$1 AND revision_id=$2 AND state='intended'",
    )
    .bind(file)
    .bind(revision)
    .bind(answer.as_str())
    .execute(db)
    .await?;
    Ok(())
}

/// The flag is set after an intent. Nothing says by whom.
pub(crate) async fn settle_pin(
    db: &mut PgConnection,
    file: &str,
    revision: &str,
    reason: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_pins SET state='unattributed', reason=$3, settled_at=$4
         WHERE drive_file_id=$1 AND revision_id=$2 AND state='intended'",
    )
    .bind(file)
    .bind(revision)
    .bind(reason)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// The revisions of a file that were seen pinned, and not found gone since.
pub(crate) async fn known_pins(db: &mut PgConnection, file: &str) -> Result<Vec<String>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT revision_id FROM drive_pins WHERE drive_file_id=$1 AND state<>'intended'
         AND gone_at IS NULL ORDER BY revision_id",
    )
    .bind(file)
    .fetch_all(db)
    .await?)
}

/// Only deleting a revision ends its pin (fact E).
pub(crate) async fn mark_pin_gone(
    db: &mut PgConnection,
    file: &str,
    revision: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_pins SET gone_at=coalesce(gone_at,$3)
         WHERE drive_file_id=$1 AND revision_id=$2",
    )
    .bind(file)
    .bind(revision)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// Note what a cleanup decided, once for each decision.
pub(crate) async fn audit_pin(
    db: &mut PgConnection,
    file: &str,
    revision: &str,
    what: &str,
    at: i64,
) -> Result<bool, Error> {
    let added = sqlx::query(
        "INSERT INTO drive_pin_audit(drive_file_id,revision_id,what,at) VALUES ($1,$2,$3,$4)
         ON CONFLICT DO NOTHING",
    )
    .bind(file)
    .bind(revision)
    .bind(what)
    .bind(at)
    .execute(db)
    .await?;
    Ok(added.rows_affected() == 1)
}
