//! Looking at background work from the machine itself. Payloads are never
//! shown, because they can hold private data.
use crate::State;
use anyhow::ensure;
use sqlx::{PgConnection, PgExecutor, PgPool};

/// Nobody needs a larger number, and counting stops here.
const MOST: i64 = 10_000;

/// The state of background work, for `doctor` and the owners' overview.
pub(crate) struct Queue {
    /// Of kinds that this version runs. Each number stops at 10,000.
    pub queued: i64,
    pub running: i64,
    pub dead: i64,
    /// When the job that has waited longest was due, or will be.
    pub oldest: Option<i64>,
    /// Kinds that are due and that this version doesn't know, with their number.
    /// They were left by a newer version that was rolled back.
    pub unknown: Vec<(String, i64)>,
}

impl Queue {
    /// Every part uses an index and reads a bounded number of rows, or stops at
    /// the first job that this version knows.
    pub async fn read(state: &State, db: &mut PgConnection) -> sqlx::Result<Self> {
        let known: Vec<&str> = state.registry().jobs.keys().copied().collect();
        let (queued, running, dead, oldest) = sqlx::query_as::<_, (i64, i64, i64, Option<i64>)>(
            "SELECT (SELECT count(*) FROM (SELECT 1 FROM jobs
                    WHERE state = 'queued' AND kind = ANY($2) LIMIT $1) q),
                (SELECT count(*) FROM (SELECT 1 FROM jobs
                    WHERE state = 'running' AND kind = ANY($2) LIMIT $1) r),
                (SELECT count(*) FROM (SELECT 1 FROM jobs WHERE state = 'dead' LIMIT $1) d),
                (SELECT run_at FROM jobs WHERE state = 'queued' AND kind = ANY($2)
                    ORDER BY run_at LIMIT 1)",
        )
        .bind(MOST)
        .bind(&known)
        .fetch_one(&mut *db)
        .await?;
        let unknown = sqlx::query_as(
            "SELECT kind, count(*) FROM (
                (SELECT kind FROM jobs WHERE state = 'queued' AND run_at <= $3
                    ORDER BY run_at LIMIT $1)
                UNION ALL
                (SELECT kind FROM jobs WHERE state = 'running' AND lease_until <= $3
                    ORDER BY lease_until LIMIT $1)
             ) due WHERE kind <> ALL($2) GROUP BY kind ORDER BY kind",
        )
        .bind(MOST)
        .bind(&known)
        .bind(state.now())
        .fetch_all(db)
        .await?;
        Ok(Self {
            queued,
            running,
            dead,
            oldest,
            unknown,
        })
    }

    /// Why jobs lie there that nobody runs. They aren't late.
    pub fn about_unknown(&self) -> Option<String> {
        let kinds: Vec<&str> = self.unknown.iter().map(|(kind, _)| kind.as_str()).collect();
        let count: i64 = self.unknown.iter().map(|(_, count)| count).sum();
        (count > 0).then(|| {
            format!(
                "{count} waiting for a newer version, which this server ran before it was rolled \
                 back: {}. They do no harm, and the next update runs them",
                kinds.join(", ")
            )
        })
    }
}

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
