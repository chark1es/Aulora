//! Background work: how much waits, and what gave up.
use super::changed;
use crate::{
    Answer, Ctx, Error, Handle, Result, View, access,
    operations::{self, Queue},
};
use aulora_api::administration::{Check, DeadJobs, GetDeadJobs, Level, RetryJobs};
use serde_json::json;

/// How background work is doing, and on a line of its own what a newer version
/// left behind.
pub(super) fn judge(queue: &Queue, now: i64) -> Vec<Check> {
    let check = |level, detail: String| Check {
        what: "jobs".into(),
        level,
        detail,
    };
    let mut checks: Vec<Check> = queue
        .about_late(now)
        .into_iter()
        .map(|(is_broken, text)| match is_broken {
            true => check(Level::Broken, text),
            false => check(Level::Warning, text),
        })
        .collect();
    match queue.dead {
        // Those that are late say enough.
        0 if !checks.is_empty() => {}
        0 => checks.push(check(Level::Ok, format!("{} waiting.", queue.queued))),
        1 => checks.push(check(
            Level::Warning,
            "1 job gave up. See why, then retry it.".into(),
        )),
        dead => checks.push(check(
            Level::Warning,
            format!("{dead} jobs gave up. See why, then retry them."),
        )),
    }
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
    use crate::Lane;

    #[test]
    fn each_lane_that_is_behind_is_named() {
        const MINUTE: i64 = 60 * 1000;
        let judged = |dead, late: &[(Lane, i64)]| {
            let queue = Queue {
                queued: 3,
                running: 0,
                dead,
                late: late.to_vec(),
                unknown: vec![],
            };
            let checks = judge(&queue, 60 * MINUTE).into_iter();
            checks
                .map(|check| (check.level, check.detail))
                .collect::<Vec<_>>()
        };
        assert_eq!(judged(0, &[]), [(Level::Ok, "3 waiting.".to_owned())]);
        assert_eq!(judged(1, &[])[0].0, Level::Warning);
        let some = [(Lane::Letters, 40 * MINUTE), (Lane::Models, 20 * MINUTE)];
        let both = judged(0, &some);
        assert_eq!(both.len(), 2);
        assert_eq!((both[0].0, both[1].0), (Level::Broken, Level::Warning));
        assert!(both[0].1.starts_with("Mail: behind") && both[0].1.contains("20 minutes"));
        assert!(both[1].1.contains("models") && both[1].1.contains("40 minutes"));
        // Seven minutes are a sign, and not a failure yet.
        assert_eq!(
            judged(0, &[(Lane::Calls, 53 * MINUTE)])[0].0,
            Level::Warning
        );
        assert_eq!(judged(1, &some).len(), 3);
    }
}
