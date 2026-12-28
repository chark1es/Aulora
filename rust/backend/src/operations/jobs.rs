//! Looking at background work from the machine itself. Payloads are never
//! shown, because they can hold private data.
use anyhow::ensure;
use sqlx::{PgExecutor, PgPool};

pub(super) async fn summary(pool: &PgPool, now: i64) -> anyhow::Result<Vec<String>> {
    let kinds: Vec<(String, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT kind, count(*) FILTER (WHERE state = 'queued') AS queued,
            count(*) FILTER (WHERE state = 'queued' AND run_at <= $1) AS due,
            count(*) FILTER (WHERE state = 'running') AS running,
            count(*) FILTER (WHERE state = 'dead') AS dead
         FROM jobs GROUP BY kind ORDER BY kind",
    )
    .bind(now)
    .fetch_all(pool)
    .await?;
    let mut lines = vec![format!(
        "{:<32} {:>8} {:>8} {:>8} {:>8}",
        "KIND", "QUEUED", "DUE", "RUNNING", "DEAD"
    )];
    lines.extend(kinds.into_iter().map(|(kind, queued, due, running, dead)| {
        format!("{kind:<32} {queued:>8} {due:>8} {running:>8} {dead:>8}")
    }));
    Ok(lines)
}

/// The newest hundred that gave up, with the reason.
pub(super) async fn dead(pool: &PgPool) -> anyhow::Result<Vec<String>> {
    let rows: Vec<(String, String, i32, Option<String>)> = sqlx::query_as(
        "SELECT id, kind, attempts, error FROM jobs WHERE state = 'dead'
         ORDER BY created_at DESC LIMIT 100",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, kind, attempts, error)| {
            let error = error.unwrap_or_default();
            format!("{id}  {kind}  after {attempts} tries: {error}")
        })
        .collect())
}

/// Queues dead jobs again: one by its ID, or all of one kind.
pub(super) async fn retry(pool: &PgPool, which: &str, now: i64) -> anyhow::Result<u64> {
    let count = requeue(pool, which, now).await?;
    ensure!(count > 0, "no dead job has the ID or kind {which}");
    Ok(count)
}

/// The same inside a transaction. Answers how many there were.
pub(crate) async fn requeue(db: impl PgExecutor<'_>, which: &str, now: i64) -> sqlx::Result<u64> {
    let done = sqlx::query(
        "UPDATE jobs SET state = 'queued', attempts = 0, error = NULL, run_at = $2
         WHERE state = 'dead' AND (id = $1 OR kind = $1)",
    )
    .bind(which)
    .bind(now)
    .execute(db)
    .await?;
    Ok(done.rows_affected())
}

/// Removes dead jobs for good.
pub(super) async fn discard(pool: &PgPool, which: &str) -> anyhow::Result<u64> {
    let done = sqlx::query("DELETE FROM jobs WHERE state = 'dead' AND (id = $1 OR kind = $1)")
        .bind(which)
        .execute(pool)
        .await?;
    ensure!(
        done.rows_affected() > 0,
        "no dead job has the ID or kind {which}"
    );
    Ok(done.rows_affected())
}
