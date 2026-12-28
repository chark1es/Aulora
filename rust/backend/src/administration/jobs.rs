//! Background work: how much waits, and what gave up.
use super::changed;
use crate::{
    Answer, Ctx, Error, Handle, Result, View, access,
    operations::{self, Queue},
};
use aulora_api::administration::{Check, DeadJobs, GetDeadJobs, Level, RetryJobs};
use serde_json::json;

const LATE_MS: i64 = 10 * 60 * 1000;

/// How background work is doing, and on a line of its own what a newer version
/// left behind.
pub(super) fn judge(queue: &Queue, now: i64) -> Vec<Check> {
    let check = |level, detail: String| Check {
        what: "jobs".into(),
        level,
        detail,
    };
    let late = queue.oldest.map_or(0, |at| now - at);
    let mut checks = vec![if late >= LATE_MS {
        let minutes = late / 60_000;
        check(
            Level::Broken,
            format!(
                "Background work is behind: the oldest job has waited for {minutes} minutes. \
                 Restart the server if this doesn't pass."
            ),
        )
    } else {
        match queue.dead {
            0 => check(Level::Ok, format!("{} waiting.", queue.queued)),
            1 => check(
                Level::Warning,
                "1 job gave up. See why, then retry it.".into(),
            ),
            dead => check(
                Level::Warning,
                format!("{dead} jobs gave up. See why, then retry them."),
            ),
        }
    }];
    let unknown = queue.about_unknown();
    checks.extend(unknown.map(|detail| check(Level::Warning, detail)));
    checks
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
        let queue = |dead, oldest| Queue {
            queued: 3,
            running: 0,
            dead,
            oldest,
            unknown: vec![],
        };
        let level = |dead, oldest| judge(&queue(dead, oldest), LATE_MS)[0].level;
        assert_eq!(level(0, None), Level::Ok);
        // Planned for later.
        assert_eq!(level(0, Some(2 * LATE_MS)), Level::Ok);
        assert_eq!(level(0, Some(1)), Level::Ok);
        assert_eq!(level(1, Some(1)), Level::Warning);
        assert_eq!(level(1, Some(0)), Level::Broken);
    }
}
