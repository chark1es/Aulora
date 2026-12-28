//! What every feature relies on: accounts, receipts, streams and jobs.
use crate::{Job, Module, Result, Run};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Twice an epoch and more, so that no operation outlives its receipt.
const KEEP_MS: i64 = 31 * DAY_MS;
const BATCH: i64 = 5_000;

#[derive(Serialize, Deserialize)]
struct Prune {}

impl Job for Prune {
    const KIND: &'static str = "core.prune";
    const EVERY: Option<Duration> = Some(Duration::from_secs(60 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let now = run.state.now();
        for (sql, before) in [
            (
                "DELETE FROM receipts WHERE ctid = ANY(ARRAY(
                    SELECT ctid FROM receipts WHERE created_at < $1 LIMIT $2))",
                now - KEEP_MS,
            ),
            (
                "DELETE FROM stream_events WHERE ctid = ANY(ARRAY(
                    SELECT ctid FROM stream_events WHERE created_at < $1 LIMIT $2))",
                now - KEEP_MS,
            ),
            (
                "DELETE FROM rate_limits WHERE ctid = ANY(ARRAY(
                    SELECT ctid FROM rate_limits WHERE at < $1 LIMIT $2))",
                now - DAY_MS,
            ),
        ] {
            loop {
                let done = sqlx::query(sql)
                    .bind(before)
                    .bind(BATCH)
                    .execute(run.state.pool())
                    .await?;
                if done.rows_affected() < BATCH as u64 {
                    break;
                }
            }
        }
        Ok(())
    }
}

pub fn module() -> Module {
    Module::new()
        .migration(
            100,
            "identity",
            include_str!("../migrations/0100_identity.sql"),
        )
        .migration(
            101,
            "encryption keys",
            include_str!("../migrations/0101_encryption_keys.sql"),
        )
        .migration(
            102,
            "session details",
            include_str!("../migrations/0102_session_details.sql"),
        )
        .migration(
            113,
            "sealing again",
            include_str!("../migrations/0113_sealing_again.sql"),
        )
        .migration(
            114,
            "session reasons",
            include_str!("../migrations/0114_session_reasons.sql"),
        )
        .migration(300, "core", include_str!("../migrations/0300_core.sql"))
        .migration(
            301,
            "keyed receipts",
            include_str!("../migrations/0301_keyed_receipts.sql"),
        )
        .migration(
            1600,
            "installation",
            include_str!("../migrations/1600_installation.sql"),
        )
        .migration(1602, "trial", include_str!("../migrations/1602_trial.sql"))
        // Every command that publishes something reads it.
        .migration(
            1605,
            "streams from",
            include_str!("../migrations/1605_streams_from.sql"),
        )
        .marked("receipts", "digest")
        .marked_for_now("rate_limits", "key")
        .kept("encryption_keys")
        .kept("reseal_cursors")
        .kept("installation")
        .job::<Prune>()
}
