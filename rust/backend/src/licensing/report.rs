//! The monthly number of active people, sent every hour and once more after the
//! month has ended. The licensing server gets a number, never who they were.
use super::refresh::{report_context, server};
use crate::{Answer, Job, Request, Result, Run, State, View, access, administration, trouble};
use aulora_api::licensing::{GetUsage, Month};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

const BATCH: i64 = 5_000;
/// The last command of a month may still be committing when the month is over.
const GRACE_MS: i64 = 5 * 60 * 1000;
/// Two years, for a few licenses. The rest has its turn an hour later.
const MOST: i64 = 100;

/// The count of a month `m`: what the rows say, or what was stored once they
/// are gone.
macro_rules! active {
    () => {
        "greatest(m.active_users, (SELECT count(*) FROM license_activity a
            WHERE a.license_id = m.license_id AND a.month = m.month))"
    };
}

/// A month begins with its first active person, also while the licensing server
/// is away. Those who are counted don't write this, so they needn't wait for
/// each other.
async fn open_months(state: &State) -> Result<()> {
    sqlx::query(
        "INSERT INTO license_months (id, license_id, month, created_at)
         SELECT replace(gen_random_uuid()::text, '-', ''), license_id, month, $1
         FROM (SELECT DISTINCT license_id, month FROM license_activity) counted
         ON CONFLICT DO NOTHING",
    )
    .bind(state.now())
    .execute(state.pool())
    .await?;
    Ok(())
}

struct Due {
    license: String,
    instance: String,
    key: String,
    month: String,
    users: i64,
    last: bool,
}

/// Months that the licensing server hasn't closed: first those that were never tried,
/// then those that have waited longest. A key that can't be opened leaves its months
/// for later.
async fn due(state: &State) -> Result<Vec<Due>> {
    let current = super::month(state.now() - GRACE_MS);
    let rows = sqlx::query_as::<_, (String, String, String, String, i64)>(concat!(
        "SELECT m.license_id, k.instance_id, k.sealed, m.month, ",
        active!(),
        " FROM license_months m JOIN license_report_keys k ON k.license_id = m.license_id
         WHERE NOT m.final_reported
         ORDER BY m.tried_at NULLS FIRST, m.month, m.license_id LIMIT $1"
    ))
    .bind(MOST)
    .fetch_all(state.pool())
    .await?;
    let mut due = Vec::with_capacity(rows.len());
    for (license, instance, sealed, month, users) in rows {
        let key = state.keys().open_string(&report_context(&license), &sealed);
        let Some(key) = trouble::opened(&format!("the report key of license {license}"), key)
        else {
            tried(state, &license, &month).await?;
            continue;
        };
        due.push(Due {
            last: month < current,
            license,
            instance,
            key,
            month,
            users,
        });
    }
    Ok(due)
}

/// Puts a month behind all others that wait.
async fn tried(state: &State, license: &str, month: &str) -> Result<()> {
    sqlx::query("UPDATE license_months SET tried_at = $3 WHERE license_id = $1 AND month = $2")
        .bind(license)
        .bind(month)
        .bind(state.now())
        .execute(state.pool())
        .await?;
    Ok(())
}

enum Sent {
    Accepted,
    /// About this license only.
    Refused,
    /// Nobody is there, so the others can wait too.
    Offline,
}

/// The request is that of 1.x.
async fn send(state: &State, server: &str, due: &Due) -> Sent {
    let body = json!({
        "instanceId": due.instance, "licenseId": due.license, "month": due.month,
        "activeUsers": due.users, "final": due.last,
    });
    let mut request = Request::post(
        format!("{server}/api/v1/licenses/usage"),
        "application/json",
        body.to_string(),
    )
    .header("authorization", format!("Bearer {}", due.key));
    request.timeout = Duration::from_secs(10);
    request.max_reply = 64 * 1024;
    match state.outbound().send(request).await {
        Err(_) => Sent::Offline,
        Ok(reply) if reply.ok() => {
            let answer = serde_json::from_slice::<Value>(&reply.body);
            if answer.is_ok_and(|answer| answer["accepted"] == true) {
                Sent::Accepted
            } else {
                Sent::Refused
            }
        }
        Ok(_) => Sent::Refused,
    }
}

/// Notes that a report arrived. If someone became active in the meantime, it
/// was about another number, and the next one counts.
async fn accepted(run: &Run, due: &Due) -> Result<()> {
    let mut ctx = run.begin().await?;
    let now = ctx.now;
    sqlx::query(concat!(
        "UPDATE license_months m SET reported_at = $4, reported_users = $3, active_users = $3,
            final_reported = $5
         WHERE m.license_id = $1 AND m.month = $2 AND NOT m.final_reported AND $3 = ",
        active!()
    ))
    .bind(&due.license)
    .bind(&due.month)
    .bind(due.users)
    .bind(now)
    .bind(due.last)
    .execute(ctx.db())
    .await?;
    administration::changed(&mut ctx, "license");
    ctx.commit().await
}

/// Forgets who was active in months that are closed. It looks at all of them,
/// so it also finishes what a stopped server left.
async fn forget(state: &State) -> Result<()> {
    loop {
        let done = sqlx::query(
            "DELETE FROM license_activity WHERE ctid = ANY(ARRAY(
                SELECT a.ctid FROM license_months m JOIN license_activity a
                    ON a.license_id = m.license_id AND a.month = m.month
                WHERE m.final_reported LIMIT $1))",
        )
        .bind(BATCH)
        .execute(state.pool())
        .await?;
        if done.rows_affected() < BATCH as u64 {
            return Ok(());
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Report {}
impl Job for Report {
    const KIND: &'static str = "licensing.report";
    const LANE: crate::Lane = crate::Lane::Outside;
    const EVERY: Option<Duration> = Some(Duration::from_secs(60 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    /// What isn't delivered stays and is sent again. It depends on neither the
    /// key that is saved now nor on a license that is still valid.
    async fn run(self, run: &Run) -> Result<()> {
        open_months(&run.state).await?;
        // A wrong address is shown with the license itself.
        if let Ok(server) = server(run.state.env()) {
            for due in due(&run.state).await? {
                tried(&run.state, &due.license, &due.month).await?;
                match send(&run.state, &server, &due).await {
                    Sent::Accepted => accepted(run, &due).await?,
                    Sent::Refused => {}
                    Sent::Offline => break,
                }
            }
        }
        forget(&run.state).await
    }
}

type Row = (String, String, i64, Option<i64>, Option<i64>, bool);

impl Answer for GetUsage {
    async fn run(self, view: &mut View) -> Result<Vec<Month>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        access::require_owner(view.db(), &user, now).await?;
        let rows = sqlx::query_as::<_, Row>(concat!(
            "SELECT m.license_id, m.month, ",
            active!(),
            ", m.reported_at, m.reported_users, m.final_reported FROM license_months m
             ORDER BY m.month DESC, m.license_id LIMIT 13"
        ))
        .fetch_all(view.db())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| Month {
                license_id: row.0,
                month: row.1,
                active_users: row.2,
                reported_at: row.3,
                reported_users: row.4,
                final_reported: row.5,
            })
            .collect())
    }
}
