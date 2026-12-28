//! Background work: how much waits, and what gave up.
use super::changed;
use crate::{Answer, Ctx, Error, Handle, Result, View, access, operations};
use aulora_api::administration::{Check, DeadJobs, GetDeadJobs, Jobs, Level, RetryJobs};
use serde_json::json;
use sqlx::PgConnection;

/// Nobody needs a larger number, and counting stops here.
const MOST: i64 = 10_000;
const LATE_MS: i64 = 10 * 60 * 1000;

/// Each part uses an index and stops at [`MOST`]. The time is that of the job
/// that has waited longest.
pub(super) async fn read(db: &mut PgConnection) -> Result<(Jobs, Option<i64>)> {
    let (queued, running, dead, oldest) = sqlx::query_as::<_, (i64, i64, i64, Option<i64>)>(
        "SELECT (SELECT count(*) FROM (SELECT 1 FROM jobs WHERE state = 'queued' LIMIT $1) q),
            (SELECT count(*) FROM (SELECT 1 FROM jobs WHERE state = 'running' LIMIT $1) r),
            (SELECT count(*) FROM (SELECT 1 FROM jobs WHERE state = 'dead' LIMIT $1) d),
            (SELECT min(run_at) FROM jobs WHERE state = 'queued')",
    )
    .bind(MOST)
    .fetch_one(db)
    .await?;
    let jobs = Jobs {
        queued,
        running,
        dead,
    };
    Ok((jobs, oldest))
}

pub(super) fn judge(jobs: &Jobs, oldest: Option<i64>, now: i64) -> Check {
    let check = |level, detail: String| Check {
        what: "jobs".into(),
        level,
        detail,
    };
    let late = oldest.map_or(0, |at| now - at);
    if late >= LATE_MS {
        let minutes = late / 60_000;
        return check(
            Level::Broken,
            format!(
                "Background work is behind: the oldest job has waited for {minutes} minutes. \
                 Restart the server if this doesn't pass."
            ),
        );
    }
    match jobs.dead {
        0 => check(Level::Ok, format!("{} waiting.", jobs.queued)),
        1 => check(
            Level::Warning,
            "1 job gave up. See why, then retry it.".into(),
        ),
        dead => check(
            Level::Warning,
            format!("{dead} jobs gave up. See why, then retry them."),
        ),
    }
}

impl Answer for GetDeadJobs {
    async fn run(self, view: &mut View) -> Result<Vec<DeadJobs>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        access::require_owner(view.db(), &user, now).await?;
        // Never the payload, which can hold private data.
        let rows = sqlx::query_as::<_, (String, i64, Option<String>, i64)>(
            "SELECT k.kind, k.count, newest.error, newest.created_at
             FROM (SELECT kind, count(*) FROM jobs WHERE state = 'dead' GROUP BY kind) k
             CROSS JOIN LATERAL (SELECT error, created_at FROM jobs j
                WHERE j.state = 'dead' AND j.kind = k.kind ORDER BY created_at DESC LIMIT 1) newest
             ORDER BY k.count DESC, k.kind",
        )
        .fetch_all(view.db())
        .await?;
        Ok(rows
            .into_iter()
            .map(|(kind, count, error, newest_at)| DeadJobs {
                kind,
                count,
                error,
                newest_at,
            })
            .collect())
    }
}

impl Handle for RetryJobs {
    async fn run(self, ctx: &mut Ctx) -> Result<u64> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::require_owner(ctx.db(), &user, now).await?;
        let count = operations::requeue(ctx.db(), &self.kind, now).await?;
        if count == 0 {
            return Err(Error::conflict("Nothing of that kind has given up."));
        }
        changed(ctx, "overview");
        let details = json!({"kind": self.kind, "count": count});
        access::audit(ctx, "instance.jobs.retry", None, details).await?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_work_is_worse_than_dead_work() {
        let jobs = |dead| Jobs {
            queued: 3,
            running: 0,
            dead,
        };
        let level = |dead, oldest| judge(&jobs(dead), oldest, LATE_MS).level;
        assert_eq!(level(0, None), Level::Ok);
        // Planned for later.
        assert_eq!(level(0, Some(2 * LATE_MS)), Level::Ok);
        assert_eq!(level(0, Some(1)), Level::Ok);
        assert_eq!(level(1, Some(1)), Level::Warning);
        assert_eq!(level(1, Some(0)), Level::Broken);
    }
}
