//! What people picked in Google's own picker. Only they learn of it, and only for a day:
//! whoever comes back later picks the file again. The files feature reads this.
use crate::{Error, Result, stored_id};
use aulora_api::Id;
use sqlx::PgConnection;

/// How long a pick can be used.
pub(crate) const PICKED_MS: i64 = 24 * 60 * 60 * 1000;

pub(crate) struct Pick {
    pub connection: Id,
    /// Google's ID of the file.
    pub file: String,
    pub at: i64,
}

/// What this person can still use, latest first. Nothing of a connection that is lost.
pub(crate) async fn picks(db: &mut PgConnection, user: &Id, now: i64) -> Result<Vec<Pick>> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT p.connection_id, p.file_id, p.picked_at
         FROM connection_picks p JOIN connections c ON c.id = p.connection_id
         WHERE c.user_id = $1 AND c.service = 'google_drive' AND c.lost IS NULL
            AND p.picked_at > $2
         ORDER BY p.picked_at DESC, p.file_id LIMIT 100",
    )
    .bind(user.as_str())
    .bind(now - PICKED_MS)
    .fetch_all(db)
    .await?;
    let pick = |(connection, file, at)| {
        Ok(Pick {
            connection: stored_id(connection)?,
            file,
            at,
        })
    };
    rows.into_iter().map(pick).collect()
}

/// Refuses unless this person picked the file with this connection, not long ago.
pub(crate) async fn require_pick(
    db: &mut PgConnection,
    user: &Id,
    connection: &Id,
    file: &str,
    now: i64,
) -> Result<()> {
    let picked: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM connection_picks p JOIN connections c ON c.id = p.connection_id
         WHERE c.user_id = $1 AND c.id = $2 AND c.service = 'google_drive' AND c.lost IS NULL
            AND p.file_id = $3 AND p.picked_at > $4)",
    )
    .bind(user.as_str())
    .bind(connection.as_str())
    .bind(file)
    .bind(now - PICKED_MS)
    .fetch_one(db)
    .await?;
    if picked {
        return Ok(());
    }
    Err(Error::invalid(
        "Pick this file in Google Drive again. A pick can be used for a day.",
    ))
}

/// Forgets what nobody can use any more.
pub(super) async fn forget(db: &mut PgConnection, now: i64) -> Result<()> {
    sqlx::query("DELETE FROM connection_picks WHERE picked_at <= $1")
        .bind(now - PICKED_MS)
        .execute(db)
        .await?;
    Ok(())
}
