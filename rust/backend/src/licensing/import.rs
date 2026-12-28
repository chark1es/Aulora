//! Moves the commercial license from 1.x: the key, the last answer about it, and
//! what was counted and not yet reported. Nothing here asks the licensing server.
use super::{BILLED, Verdict, hash, is_key, key_context, refresh::report_context};
use crate::{
    Module, Result, State,
    import::{Check, Import, Ms, Old, Target, Whole, oldest},
};
use aulora_api::licensing::LicenseState;
use serde::Deserialize;
use serde_json::Value;
use sqlx::AssertSqlSafe;

const FEATURE: &str = "admin";
const MONTHS: &str = "licenseUsageMonths";

pub(super) fn importers(module: Module) -> Module {
    module
        .import::<Key>()
        .import::<ReportKeys>()
        .import::<Months>()
        .import::<Activity>()
        .import_check::<NothingElse>()
}

/// The key and the last answer, which 1.x kept with the workspace.
struct Key;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerRow {
    license_key: Option<String>,
    license_validation: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldVerdict {
    key_hash: String,
    state: LicenseState,
    license_id: Option<String>,
    billing_model: Option<String>,
    tier: Option<String>,
    licensee: Option<String>,
    issued_at: Option<Ms>,
    expires_at: Option<Ms>,
    checked_at: Ms,
    valid_until: Ms,
    note: String,
    tags: Vec<String>,
    seats: Whole,
}

impl ServerRow {
    fn key(&self) -> Option<&str> {
        let key = self.license_key.as_deref()?.trim();
        (!key.is_empty()).then_some(key)
    }

    /// `None` without an answer, and an error if it can't be used.
    fn verdict(&self, key: &str) -> Option<std::result::Result<Verdict, &'static str>> {
        let old = self.license_validation.clone()?;
        let Ok(old) = serde_json::from_value::<OldVerdict>(old) else {
            return Some(Err("it is malformed"));
        };
        if old.key_hash != hash(key) {
            return Some(Err("it is about another key"));
        }
        if old
            .billing_model
            .as_deref()
            .is_some_and(|model| model != BILLED)
        {
            return Some(Err("its billing model is unknown"));
        }
        Some(Ok(Verdict {
            state: old.state,
            license_id: old.license_id,
            billing_model: old.billing_model,
            tier: old.tier,
            licensee: old.licensee,
            issued_at: old.issued_at.map(|at| at.0),
            expires_at: old.expires_at.map(|at| at.0),
            checked_at: old.checked_at.0,
            valid_until: old.valid_until.0,
            note: old.note,
            tags: old.tags,
            seats: old.seats.0.into(),
        }))
    }
}

impl Import for Key {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "server";
    type Row = ServerRow;

    async fn store(to: &mut Target, rows: Vec<Old<ServerRow>>) -> Result<()> {
        let Some(Old { id, row, .. }) = oldest(to, rows) else {
            return Ok(());
        };
        let Some(key) = row.key() else {
            // The rest of the row belongs to others.
            to.pass(&id);
            return Ok(());
        };
        if !is_key(key) {
            to.noted(
                &id,
                "the license key has an old format, which 1.x refused too",
            );
        }
        let verdict = match row.verdict(key) {
            None => None,
            Some(Ok(verdict)) => Some(serde_json::to_value(verdict)?),
            Some(Err(why)) => {
                to.noted(
                    &id,
                    format!(
                        "the last answer about the license stays behind, because {why}. The \
                         server asks again when it starts"
                    ),
                );
                None
            }
        };
        let sealed = to.keys().seal_string(&key_context(), key);
        sqlx::query("UPDATE license SET key_sealed = $1, key_hash = $2, verdict = $3")
            .bind(sealed.map_err(anyhow::Error::from)?)
            .bind(hash(key))
            .bind(verdict)
            .execute(to.db())
            .await?;
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ServerRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let (sealed, digest, verdict) =
                sqlx::query_as::<_, (Option<String>, Option<String>, Option<Value>)>(
                    "SELECT key_sealed, key_hash, verdict FROM license",
                )
                .fetch_one(to.db())
                .await?;
            let opened = sealed.and_then(|sealed| {
                let opened = to.keys().open_string(&key_context(), &sealed);
                opened.ok()
            });
            let key = row.key();
            if opened.as_deref() != key || digest != key.map(hash) {
                to.differs(&id, "the license key isn't the same");
            }
            let old = key.and_then(|key| row.verdict(key)?.ok());
            let new = verdict.map(serde_json::from_value).transpose()?;
            if old != new {
                to.differs(&id, "the last answer about the license isn't the same");
            }
        }
        Ok(())
    }
}

/// The key that each license's reports are sent with. It can be an older one
/// than the key above.
struct ReportKeys;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportKeyRow {
    license_id: String,
    key_hash: String,
    ciphertext: String,
    instance_id: String,
}

impl Import for ReportKeys {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "licenseReportKeys";
    type Row = ReportKeyRow;

    async fn store(to: &mut Target, rows: Vec<Old<ReportKeyRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let context = report_context(&row.license_id);
            let sealed = to.sealed(&id, "the key for the reports", &context, row.ciphertext)?;
            let done = sqlx::query(
                "INSERT INTO license_report_keys (id, license_id, key_hash, sealed, instance_id,
                    created_at) VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (license_id) DO NOTHING",
            )
            .bind(&id)
            .bind(&row.license_id)
            .bind(&row.key_hash)
            .bind(sealed)
            .bind(&row.instance_id)
            .bind(created_at)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.reject(&id, "this license has another key for its reports already");
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ReportKeyRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let stored = sqlx::query_as::<_, (String, String, String, String, i64)>(
                "SELECT license_id, key_hash, instance_id, sealed, created_at
                 FROM license_report_keys WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let context = report_context(&row.license_id);
            let same = stored.is_some_and(|(license, digest, instance, sealed, at)| {
                (license, digest, instance, at)
                    == (row.license_id, row.key_hash, row.instance_id, created_at)
                    && to.same_sealed(&context, Some(&row.ciphertext), Some(&sealed))
            });
            if !same {
                to.differs(&id, "the key for the reports isn't the same");
            }
        }
        Ok(())
    }
}

/// How many were active in each month, and what of it was reported.
struct Months;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MonthRow {
    license_id: String,
    month: String,
    active_users: Whole,
    reported_at: Option<Ms>,
    reported_users: Option<Whole>,
    #[serde(default)]
    final_reported: bool,
}

type StoredMonth = (String, String, i64, Option<i64>, Option<i64>, bool, i64);

impl MonthRow {
    fn stored(self, created_at: i64) -> StoredMonth {
        (
            self.license_id,
            self.month,
            self.active_users.0.into(),
            self.reported_at.map(|at| at.0),
            self.reported_users.map(|users| users.0.into()),
            self.final_reported,
            created_at,
        )
    }
}

impl Import for Months {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = MONTHS;
    type Row = MonthRow;

    async fn store(to: &mut Target, rows: Vec<Old<MonthRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            if !is_month(&row.month) {
                to.reject(&id, "it names no month");
                continue;
            }
            let row = row.stored(created_at);
            let done = sqlx::query(
                "INSERT INTO license_months (id, license_id, month, active_users, reported_at,
                    reported_users, final_reported, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (license_id, month) DO NOTHING",
            )
            .bind(&id)
            .bind(row.0)
            .bind(row.1)
            .bind(row.2)
            .bind(row.3)
            .bind(row.4)
            .bind(row.5)
            .bind(row.6)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.reject(&id, "this license has the month already");
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<MonthRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let stored: Option<StoredMonth> = sqlx::query_as(
                "SELECT license_id, month, active_users, reported_at, reported_users,
                    final_reported, created_at FROM license_months WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            if stored != Some(row.stored(created_at)) {
                to.differs(&id, "the counted month isn't the same");
            }
        }
        Ok(())
    }
}

/// `2026-12`, as 1.x wrote it.
fn is_month(text: &str) -> bool {
    let Some((year, month)) = text.split_once('-') else {
        return false;
    };
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    year.len() == 4
        && month.len() == 2
        && digits(year)
        && digits(month)
        && ("01"..="12").contains(&month)
}

/// Who was active, for as long as the month is open. Whoever has left still
/// counts, so nobody has to exist.
struct Activity;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActivityRow {
    license_id: String,
    month: String,
    user_id: String,
}

impl Import for Activity {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "licenseActivity";
    const AFTER: &'static [(&'static str, &'static str)] = &[(FEATURE, MONTHS)];
    type Row = ActivityRow;

    async fn store(to: &mut Target, rows: Vec<Old<ActivityRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            if !is_month(&row.month) {
                to.reject(&id, "it names no month");
                continue;
            }
            let closed: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM license_months
                 WHERE license_id = $1 AND month = $2 AND final_reported)",
            )
            .bind(&row.license_id)
            .bind(&row.month)
            .fetch_one(to.db())
            .await?;
            if closed {
                to.leave(
                    &id,
                    "the month's last report was accepted, and then 1.x deleted who was active",
                );
                continue;
            }
            let done = sqlx::query(
                "INSERT INTO license_activity (license_id, month, user_id, at)
                 VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
            )
            .bind(&row.license_id)
            .bind(&row.month)
            .bind(&row.user_id)
            .bind(created_at)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.leave(&id, "this person is counted for the month already");
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ActivityRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let at: Option<i64> = sqlx::query_scalar(
                "SELECT at FROM license_activity
                 WHERE license_id = $1 AND month = $2 AND user_id = $3",
            )
            .bind(&row.license_id)
            .bind(&row.month)
            .bind(&row.user_id)
            .fetch_optional(to.db())
            .await?;
            if at != Some(created_at) {
                to.differs(&id, "the active person isn't counted the same");
            }
        }
        Ok(())
    }
}

/// Comparing the export row by row doesn't show what the database has beyond it.
struct NothingElse;

impl Check for NothingElse {
    const FEATURE: &'static str = FEATURE;

    async fn run(_: &State, to: &mut Target) -> Result<String> {
        let mut total = 0;
        for (source, table) in [
            ("licenseReportKeys", "license_report_keys"),
            (MONTHS, "license_months"),
            ("licenseActivity", "license_activity"),
            ("envOverrides", "instance_overrides"),
        ] {
            // Both names are the ones above.
            let sql = format!(
                "SELECT (SELECT count(*) FROM {table}), count(*) FROM import_rows
                 WHERE feature = $1 AND source = $2 AND outcome = 'stored'"
            );
            let (found, stored) = sqlx::query_as::<_, (i64, i64)>(AssertSqlSafe(sql))
                .bind(FEATURE)
                .bind(source)
                .fetch_one(to.db())
                .await?;
            if found != stored {
                to.differs(
                    table,
                    format!("it has {found} rows, and {stored} came from 1.x"),
                );
            }
            total += stored;
        }
        Ok(format!(
            "The license, its reports and the server's settings: {total} rows, and no others."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months() {
        for good in ["2026-01", "2026-12"] {
            assert!(is_month(good), "{good}");
        }
        for bad in [
            "",
            "2026",
            "2026-00",
            "2026-13",
            "26-12",
            "2026-1",
            "2026-12-01",
            "2026-é",
        ] {
            assert!(!is_month(bad), "{bad}");
        }
    }
}
