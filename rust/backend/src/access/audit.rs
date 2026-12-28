//! Reading the audit log, and forgetting it in time.
use super::{Permission, Scope, settings, store, views};
use crate::{Answer, Error, Job, Result, Run, View, stored_id};
use aulora_api::access::{Audit, AuditEntry, Page};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const BATCH: i64 = 5_000;

type Row = (String, Option<String>, String, Option<String>, Value, i64);

impl Answer for Audit {
    async fn run(self, view: &mut View) -> Result<Page<AuditEntry>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let scope = Scope::Workspace;
        store::allowed(view.db(), &user, Permission::ViewAuditLog, &scope, now).await?;
        if self
            .action
            .as_ref()
            .is_some_and(|action| action.len() > 100)
        {
            return Err(Error::invalid("That action name is too long."));
        }
        let (at, id) = views::position(self.before);
        let rows = sqlx::query_as::<_, Row>(
            "SELECT id, actor, action, target, metadata, at FROM audit_log
             WHERE ($1::text IS NULL OR actor = $1)
             AND ($2::text IS NULL OR action = $2
                OR (right($2, 1) = '.' AND starts_with(action, $2)))
             AND ($3::bigint IS NULL OR at >= $3) AND ($4::bigint IS NULL OR at < $4)
             AND ($5::bigint IS NULL OR (at, id) < ($5, $6))
             ORDER BY at DESC, id DESC LIMIT $7",
        )
        .bind(self.actor.as_ref().map(|id| id.as_str()))
        .bind(self.action)
        .bind(self.from)
        .bind(self.until)
        .bind(at)
        .bind(id)
        .bind(views::PAGE + 1)
        .fetch_all(view.db())
        .await?;
        let entries = rows
            .into_iter()
            .map(|(id, actor, action, target, metadata, at)| {
                Ok(AuditEntry {
                    id,
                    actor: actor.map(stored_id).transpose()?,
                    action,
                    target,
                    metadata,
                    at,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(views::page(entries, |entry| (entry.at, entry.id.clone())))
    }
}

/// Deletes audit entries past their time and bans that have ended. Nothing
/// depends on when this runs: an ended ban already counts for nothing.
#[derive(Serialize, Deserialize)]
pub(super) struct Sweep {}

impl Job for Sweep {
    const KIND: &'static str = "access.sweep";
    const EVERY: Option<Duration> = Some(Duration::from_secs(60 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let now = run.state.now();
        let mut db = run.state.pool().acquire().await?;
        // What is left of a deleted account goes with its ban, whatever else is kept.
        sqlx::query(
            "DELETE FROM ban_marks m USING bans b
             WHERE b.user_id = m.user_id AND b.expires_at <= $1",
        )
        .bind(now)
        .execute(&mut *db)
        .await?;
        // Until the retention is known, an imported server keeps everything.
        let Some(days) = settings::load(&mut db).await?.audit_days else {
            return Ok(());
        };
        sqlx::query("DELETE FROM bans WHERE expires_at <= $1")
            .bind(now)
            .execute(&mut *db)
            .await?;
        if days == 0 {
            return Ok(());
        }
        loop {
            let done = sqlx::query(
                "DELETE FROM audit_log WHERE ctid = ANY(ARRAY(
                    SELECT ctid FROM audit_log WHERE at < $1 LIMIT $2))",
            )
            .bind(now - i64::from(days) * DAY_MS)
            .bind(BATCH)
            .execute(&mut *db)
            .await?;
            if done.rows_affected() < BATCH as u64 {
                return Ok(());
            }
        }
    }
}
