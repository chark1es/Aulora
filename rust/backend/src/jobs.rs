//! Durable background work with leases, retries and a visible end.
use crate::{Ctx, Error, Job, Lane, Result, State, module::JobEntry, new_id};
use serde_json::Value;
use sqlx::PgConnection;
use std::time::Duration;

const LEASE_MS: i64 = 60_000;
const RENEW: Duration = Duration::from_secs(20);
const MAX_BACKOFF_MS: i64 = 60 * 60 * 1000;
const PERIODIC: &str = "periodic";

/// One try of one job.
pub struct Run {
    pub state: State,
    pub attempt: i32,
    id: String,
    lease: String,
}

impl Run {
    /// Opens a transaction that only the current holder of the job can commit.
    /// Finish it with `Ctx::commit`.
    pub async fn begin(&self) -> Result<Ctx> {
        let mut ctx = Ctx::begin(&self.state, None).await?;
        // The lock also keeps other workers from taking the job over meanwhile.
        sqlx::query("SELECT 1 FROM jobs WHERE id = $1 AND lease = $2 FOR UPDATE")
            .bind(&self.id)
            .bind(&self.lease)
            .fetch_optional(ctx.db())
            .await?
            .ok_or_else(|| Error::Internal(anyhow::anyhow!("the job belongs to another worker")))?;
        Ok(ctx)
    }

    /// Returns once the lease is lost.
    async fn renew(&self) {
        loop {
            tokio::time::sleep(RENEW).await;
            let renewed =
                sqlx::query("UPDATE jobs SET lease_until = $3 WHERE id = $1 AND lease = $2")
                    .bind(&self.id)
                    .bind(&self.lease)
                    .bind(self.state.now() + LEASE_MS)
                    .execute(self.state.pool())
                    .await;
            // A failed request may be a passing fault. There is time for two more.
            if renewed.is_ok_and(|done| done.rows_affected() == 0) {
                return;
            }
        }
    }
}

pub async fn enqueue<J: Job>(
    db: &mut PgConnection,
    now: i64,
    job: &J,
    key: Option<&str>,
    run_at: i64,
) -> Result<()> {
    if key == Some(PERIODIC) {
        return Err(anyhow::anyhow!("the key {PERIODIC} is reserved").into());
    }
    insert(db, now, J::KIND, key, &serde_json::to_value(job)?, run_at).await
}

async fn insert(
    db: &mut PgConnection,
    now: i64,
    kind: &str,
    key: Option<&str>,
    payload: &Value,
    run_at: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO jobs AS j (id, kind, key, payload, run_at, created_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (kind, key) WHERE key IS NOT NULL DO UPDATE SET
            payload = excluded.payload,
            again = j.state = 'running',
            run_at = CASE WHEN j.state = 'queued' OR j.again
                     THEN least(j.run_at, excluded.run_at) ELSE excluded.run_at END,
            attempts = CASE WHEN j.state = 'dead' THEN 0 ELSE j.attempts END,
            state = CASE WHEN j.state = 'dead' THEN 'queued' ELSE j.state END",
    )
    .bind(new_id(now).as_str())
    .bind(kind)
    .bind(key)
    .bind(payload)
    .bind(run_at)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// Makes sure that every periodic job is waiting for its turn.
pub(crate) async fn schedule(state: &State) -> Result<()> {
    let now = state.now();
    for (kind, entry) in &state.registry().jobs {
        let Some((_, payload)) = &entry.every else {
            continue;
        };
        // Older versions let one die. It comes back with the next start of the server.
        sqlx::query(
            "INSERT INTO jobs AS j (id, kind, key, payload, run_at, created_at)
             VALUES ($1, $2, $3, $4, $5, $5)
             ON CONFLICT (kind, key) WHERE key IS NOT NULL DO UPDATE SET
                state = 'queued', attempts = 0, run_at = excluded.run_at
             WHERE j.state = 'dead'",
        )
        .bind(new_id(now).as_str())
        .bind(*kind)
        .bind(PERIODIC)
        .bind(payload)
        .bind(now)
        .execute(state.pool())
        .await?;
    }
    Ok(())
}

/// Runs jobs until the process ends. Each [`Lane`] has workers of its own.
pub fn spawn_workers(state: &State) {
    let lanes = Lane::ALL
        .into_iter()
        .flat_map(|lane| std::iter::repeat_n(lane, lane.workers()));
    for lane in lanes {
        let state = state.clone();
        tokio::spawn(async move {
            loop {
                match run_one(&state, Some(lane)).await {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(e) => drop(e.into_failure()),
                }
                if state.pool().is_closed() {
                    return;
                }
                let pause = rand::random_range(750..1250);
                tokio::time::sleep(Duration::from_millis(pause)).await;
            }
        });
    }
}

struct Claimed {
    run: Run,
    kind: String,
    payload: Value,
}

async fn claim(state: &State, lane: Option<Lane>) -> Result<Option<Claimed>> {
    let now = state.now();
    let kinds: Vec<String> = state
        .registry()
        .jobs
        .iter()
        .filter(|(_, entry)| lane.is_none_or(|lane| lane == entry.lane))
        .map(|(kind, _)| kind.to_string())
        .collect();
    let lease = new_id(now).to_string();
    let claimed = sqlx::query_as::<_, (String, String, Value, i32)>(
        "UPDATE jobs SET state = 'running', attempts = attempts + 1, lease = $2, lease_until = $3
         WHERE id = (
            SELECT id FROM jobs WHERE kind = ANY($4)
            AND ((state = 'queued' AND run_at <= $1) OR (state = 'running' AND lease_until <= $1))
            ORDER BY run_at LIMIT 1 FOR UPDATE SKIP LOCKED
         ) RETURNING id, kind, payload, attempts",
    )
    .bind(now)
    .bind(&lease)
    .bind(now + LEASE_MS)
    .bind(kinds)
    .fetch_optional(state.pool())
    .await?;
    Ok(claimed.map(|(id, kind, payload, attempt)| Claimed {
        run: Run {
            state: state.clone(),
            attempt,
            id,
            lease,
        },
        kind,
        payload,
    }))
}

/// Runs the next job that is due, of any lane, if there is one. For tests.
pub async fn run_next(state: &State) -> Result<bool> {
    run_one(state, None).await
}

async fn run_one(state: &State, lane: Option<Lane>) -> Result<bool> {
    let Some(Claimed { run, kind, payload }) = claim(state, lane).await? else {
        return Ok(false);
    };
    let entry = state.registry().jobs[kind.as_str()].clone();
    if run.attempt > entry.attempts {
        // Every earlier try ended without an answer, so the job may be what
        // stops the server.
        give_up(state, &run, &entry, "The job never finished.").await?;
        return Ok(true);
    }
    let (start, every) = (entry.run, entry.every.as_ref().map(|(every, _)| *every));
    let run = std::sync::Arc::new(run);
    // A task of its own, so that a panic ends the try and not the worker.
    let mut task = tokio::spawn({
        let run = run.clone();
        async move { start(&run, payload).await }
    });
    let result = tokio::select! {
        result = &mut task => result.unwrap_or_else(|_| {
            Err(Error::Internal(anyhow::anyhow!("a {kind} job panicked")))
        }),
        () = run.renew() => {
            task.abort();
            return Ok(true);
        }
    };
    match result.map_err(Error::into_failure) {
        Ok(()) => finish(state, &run, every).await?,
        Err(failure) if run.attempt >= entry.attempts => {
            give_up(state, &run, &entry, &failure.message).await?;
        }
        Err(failure) => {
            let after = failure.retry_after_ms.unwrap_or(0);
            retry(
                state,
                &run,
                &failure.message,
                after.try_into().unwrap_or(i64::MAX),
            )
            .await?;
        }
    }
    Ok(true)
}

async fn finish(state: &State, run: &Run, every: Option<Duration>) -> Result<()> {
    if let Some(every) = every {
        sqlx::query(
            "UPDATE jobs SET state = 'queued', lease = NULL, lease_until = NULL, attempts = 0,
                error = NULL, run_at = $3 WHERE id = $1 AND lease = $2",
        )
        .bind(&run.id)
        .bind(&run.lease)
        .bind(state.now() + every.as_millis() as i64)
        .execute(state.pool())
        .await?;
        return Ok(());
    }
    let done = sqlx::query("DELETE FROM jobs WHERE id = $1 AND lease = $2 AND NOT again")
        .bind(&run.id)
        .bind(&run.lease)
        .execute(state.pool())
        .await?;
    if done.rows_affected() == 0 {
        sqlx::query(
            "UPDATE jobs SET state = 'queued', lease = NULL, lease_until = NULL, attempts = 0,
                error = NULL, again = false WHERE id = $1 AND lease = $2",
        )
        .bind(&run.id)
        .bind(&run.lease)
        .execute(state.pool())
        .await?;
    }
    Ok(())
}

/// Two seconds, then twice as long each time, up to an hour, and up to half
/// as much again so that jobs that failed together don't return together.
fn backoff(attempt: i32) -> i64 {
    let base = (1000_i64 << attempt.clamp(1, 20)).min(MAX_BACKOFF_MS);
    base + rand::random_range(0..=base / 2)
}

async fn retry(state: &State, run: &Run, error: &str, at_least: i64) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET state = 'queued', lease = NULL, lease_until = NULL, again = false,
            error = $3, run_at = $4 WHERE id = $1 AND lease = $2",
    )
    .bind(&run.id)
    .bind(&run.lease)
    .bind(error)
    .bind(
        state
            .now()
            .saturating_add(backoff(run.attempt).max(at_least)),
    )
    .execute(state.pool())
    .await?;
    Ok(())
}

/// A periodic job is needed as long as the server runs, so it gets its next turn whatever
/// went wrong, and keeps the reason until it works again.
async fn give_up(state: &State, run: &Run, entry: &JobEntry, error: &str) -> Result<()> {
    let Some((every, _)) = &entry.every else {
        return bury(state, run, error).await;
    };
    sqlx::query(
        "UPDATE jobs SET state = 'queued', lease = NULL, lease_until = NULL, attempts = 0,
            again = false, error = $3, run_at = $4 WHERE id = $1 AND lease = $2",
    )
    .bind(&run.id)
    .bind(&run.lease)
    .bind(error)
    .bind(state.now() + every.as_millis() as i64)
    .execute(state.pool())
    .await?;
    Ok(())
}

/// Keeps a job that gave up, for an operator to see. If it was asked for again
/// while it ran, that request is newer than the failure and still gets its turn.
async fn bury(state: &State, run: &Run, error: &str) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET state = CASE WHEN again THEN 'queued' ELSE 'dead' END,
            attempts = CASE WHEN again THEN 0 ELSE attempts END, again = false,
            lease = NULL, lease_until = NULL, error = $3 WHERE id = $1 AND lease = $2",
    )
    .bind(&run.id)
    .bind(&run.lease)
    .bind(error)
    .execute(state.pool())
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Env, module::Registry, modules};

    #[test]
    fn what_people_wait_for_shares_no_worker_with_what_is_slow() {
        let registry = Registry::new(&mut modules(), &Env::default());
        for (kind, lane) in [
            ("calls.room", Lane::Calls),
            ("calls.deadline", Lane::Calls),
            ("mail.send", Lane::Letters),
            ("identity.forgotten", Lane::Letters),
            ("notifications.ring", Lane::Rings),
            ("notifications.deliver", Lane::Push),
            ("calendar.sync", Lane::Outside),
            ("files.drive", Lane::Outside),
            ("transcripts.summarize", Lane::Models),
            ("people.settle", Lane::Usual),
        ] {
            assert_eq!(registry.jobs[kind].lane, lane, "{kind}");
        }
        assert!(Lane::ALL.into_iter().all(|lane| lane.workers() > 0));
    }
}
