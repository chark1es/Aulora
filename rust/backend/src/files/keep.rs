//! What time does to files: retention, deletion, and what goes with an account.
use super::{change::KEPT_MS, from_log, log};
use crate::{Cleanup, Ctx, Job, Result, Run, attachments::NoBackup};
use aulora_api::Id;
use serde::{Deserialize, Serialize};
use sqlx::AssertSqlSafe;
use std::time::Duration;

const BATCH: i64 = 100;
const EDITS_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// The latest notices of a person that are kept.
const NOTICES_MS: i64 = 90 * 24 * 60 * 60 * 1000;

#[derive(Serialize, Deserialize)]
pub(super) struct Keep {}

impl Job for Keep {
    const KIND: &'static str = "files.keep";
    const LANE: crate::Lane = crate::Lane::Outside;
    const EVERY: Option<Duration> = Some(Duration::from_secs(60 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        if state.env().get("S3_ENDPOINT_URL").is_none() {
            return Ok(());
        }
        let log = log(state).await?;
        purge(run).await?;
        log.expire().await.map_err(from_log)?;
        sqlx::query("DELETE FROM file_notices WHERE at < $1")
            .bind(state.now() - NOTICES_MS)
            .execute(state.pool())
            .await?;
        // Twice as long as an edit could be sent again under its name.
        sqlx::query("DELETE FROM google_edits WHERE sent_at < $1")
            .bind(state.now() - EDITS_MS)
            .execute(state.pool())
            .await?;
        // Objects go only while no backup copies the bucket.
        let Some(lock) = NoBackup::hold(state).await? else {
            return Ok(());
        };
        let done = async {
            while log.collect().await?.claimed > 0 {}
            let swept = log.sweep().await?;
            if !swept.unknown.is_empty() {
                eprintln!(
                    "the bucket has {} file objects that the database doesn't know",
                    swept.unknown.len()
                );
            }
            Ok::<_, aulora_files::Error>(())
        };
        let done = done.await;
        lock.release().await;
        done.map_err(from_log)
    }
}

/// Lets go of the content of files that were deleted a month ago, and of their names.
async fn purge(run: &Run) -> Result<()> {
    let state = &run.state;
    loop {
        let due: Vec<String> = sqlx::query_scalar(
            "SELECT file_id FROM file_details WHERE deleted_at <= $1 AND purged_at IS NULL
             ORDER BY deleted_at LIMIT $2",
        )
        .bind(state.now() - KEPT_MS)
        .bind(BATCH)
        .fetch_all(state.pool())
        .await?;
        for file in &due {
            // Hidden for good first. If this stops half way, the next run goes on.
            log(state).await?.purge(file).await.map_err(from_log)?;
            let mut ctx = run.begin().await?;
            let now = ctx.now;
            sqlx::query("UPDATE files SET name = '' WHERE id = $1")
                .bind(file)
                .execute(ctx.db())
                .await?;
            sqlx::query("UPDATE file_details SET purged_at = $2 WHERE file_id = $1")
                .bind(file)
                .bind(now)
                .execute(ctx.db())
                .await?;
            sqlx::query("DELETE FROM file_people WHERE file_id = $1")
                .bind(file)
                .execute(ctx.db())
                .await?;
            for table in ["file_edits", "file_asked", "google_copies"] {
                // One of these three names.
                sqlx::query(AssertSqlSafe(format!(
                    "DELETE FROM {table} WHERE file_id = $1"
                )))
                .bind(file)
                .execute(ctx.db())
                .await?;
            }
            ctx.commit().await?;
        }
        if (due.len() as i64) < BATCH {
            return Ok(());
        }
    }
}

/// With an account go its private files. One that other people may edit becomes the first
/// one's among them, and what is in a channel stays, as shared history does. A bot inherits
/// nothing: what it owns goes on to whoever holds it next, and nobody shared it with them.
pub(super) struct Personal;

impl Cleanup for Personal {
    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        super::grants::ended(ctx, user).await?;
        super::native::ended(ctx, user).await?;
        let user = user.as_str();
        sqlx::query("DELETE FROM file_people WHERE user_id = $1")
            .bind(user)
            .execute(ctx.db())
            .await?;
        sqlx::query(
            "UPDATE file_details d SET owner = heir.user_id, generation = generation + 1
             FROM (SELECT DISTINCT ON (p.file_id) p.file_id, p.user_id FROM file_people p
                JOIN members m ON m.user_id = p.user_id
                WHERE p.editor AND m.bot_grants IS NULL
                ORDER BY p.file_id, p.user_id) heir
             WHERE d.owner = $1 AND d.channel_id IS NULL AND heir.file_id = d.file_id",
        )
        .bind(user)
        .execute(ctx.db())
        .await?;
        // Nobody can bring these back, so nothing waits a month.
        sqlx::query(
            "UPDATE file_details SET deleted_at = 0, generation = generation + 1
             WHERE owner = $1 AND channel_id IS NULL AND purged_at IS NULL",
        )
        .bind(user)
        .execute(ctx.db())
        .await?;
        sqlx::query("DELETE FROM file_notices WHERE member = $1")
            .bind(user)
            .execute(ctx.db())
            .await?;
        Ok(())
    }
}
