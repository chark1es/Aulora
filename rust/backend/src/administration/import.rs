//! Moves what an owner of 1.x changed in the server's settings and what isn't
//! about signing in.
use super::settings::{context, known, normalized};
use crate::{
    Module, Result, identity,
    import::{Import, Ms, Old, Reference, Target, oldest},
};
use serde::Deserialize;

const FEATURE: &str = "admin";

/// What an owner could change in 1.x and can still change here. 1.x ignored a
/// saved value for any other variable, so none of those may come alive now.
const MOVED: [&str; 4] = [
    "TURN_URLS",
    "TURN_TTL_SECONDS",
    "AULORA_CALL_ALONE_TIMEOUT_SECONDS",
    "AUTH_RATE_LIMIT_MAX",
];

const RELAY: &str = "the push relay in the panel stays behind: 1.x only showed it, and here it \
                     could stop push that works. PUSH_RELAY_URL and PUSH_RELAY_TOKEN count";
const NIGHTS: &str = "an owner had turned the nightly backups off, and they stay off. An owner can \
                      turn them on in the app";
/// Until its last versions, 1.x showed the switch and made the backup all the same.
const NIGHTS_ON: &str = "the switch for nightly backups was off, but 1.x hadn't followed it. Here \
                         they are on, and an owner can turn them off in the app";

pub(super) fn importers(module: Module) -> Module {
    module.import::<Overrides>().import::<Limits>()
}

/// The rest of the owner's values. Identity takes those about signing in.
struct Overrides;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverrideRow {
    key: String,
    value_ciphertext: String,
    updated_at: Ms,
    updated_by: String,
}

impl Import for Overrides {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "envOverrides";
    const REFERENCES: &'static [Reference] = &[Reference::person("updatedBy")];
    type Row = OverrideRow;

    async fn store(to: &mut Target, rows: Vec<Old<OverrideRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            if identity::can_be_saved(&row.key) {
                to.pass(&id);
                continue;
            }
            if row.key == "AULORA_ICE_SERVERS" {
                to.leave(
                    &id,
                    "2.0 has no such setting. LiveKit tells apps which servers to use, and \
                     TURN_URLS adds relays",
                );
                continue;
            }
            if !MOVED.contains(&row.key.as_str()) {
                to.leave(
                    &id,
                    "1.x ignored it, because an owner can't change this variable",
                );
                continue;
            }
            let value = to
                .keys()
                .open_string(&context(&row.key), &row.value_ciphertext);
            let Some(value) = value.ok().filter(|value| !value.trim().is_empty()) else {
                to.leave(
                    &id,
                    "1.x ignored it, because it is empty or can't be opened",
                );
                continue;
            };
            if normalized(known(&row.key)?, &value).is_err() {
                to.reject(
                    &id,
                    format!("2.0 can't use the value of {}. Enter it again", row.key),
                );
                continue;
            }
            let done = sqlx::query(
                "INSERT INTO instance_overrides (key, sealed, updated_at, updated_by)
                 VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
            )
            .bind(&row.key)
            .bind(&row.value_ciphertext)
            .bind(row.updated_at.0)
            .bind(&row.updated_by)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.reject(&id, format!("{} was saved twice", row.key));
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<OverrideRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<(String, i64, String)> = sqlx::query_as(
                "SELECT sealed, updated_at, updated_by FROM instance_overrides WHERE key = $1",
            )
            .bind(&row.key)
            .fetch_optional(to.db())
            .await?;
            if stored != Some((row.value_ciphertext, row.updated_at.0, row.updated_by)) {
                to.differs(&id, "the saved setting isn't the same");
            }
        }
        Ok(())
    }
}

/// How much can be stored. From the first save on, 1.x didn't ask the
/// environment any more, and neither does this server.
struct Limits;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LimitsRow {
    storage_quota_bytes: f64,
    max_upload_bytes: f64,
    #[serde(default)]
    push_relay_enabled: bool,
    push_relay_url: Option<String>,
    server_id: Option<String>,
    #[serde(default = "yes")]
    backups_enabled: bool,
    /// Since when 1.x really followed the switch.
    backups_changed_at: Option<Ms>,
}

fn yes() -> bool {
    true
}

impl LimitsRow {
    /// Since when an owner wants no nightly backups.
    fn nights_off(&self) -> Option<i64> {
        let since = self.backups_changed_at.as_ref().map(|at| at.0);
        since.filter(|_| !self.backups_enabled)
    }

    /// `None` if they aren't whole numbers that a float can hold.
    fn limits(&self) -> Option<(i64, i64)> {
        let whole = |bytes: f64| {
            let fits = bytes.fract() == 0.0 && bytes.abs() <= 9_007_199_254_740_991.0;
            fits.then_some(bytes as i64)
        };
        Some((
            whole(self.storage_quota_bytes)?,
            whole(self.max_upload_bytes)?,
        ))
    }
}

impl Import for Limits {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "instanceSettings";
    type Row = LimitsRow;

    async fn store(to: &mut Target, rows: Vec<Old<LimitsRow>>) -> Result<()> {
        let Some(Old { id, row, .. }) = oldest(to, rows) else {
            return Ok(());
        };
        let Some((quota, upload)) = row.limits() else {
            to.reject(&id, "the storage limits aren't whole numbers");
            return Ok(());
        };
        sqlx::query("UPDATE storage_limits SET quota_bytes = $1, max_upload_bytes = $2")
            .bind(quota)
            .bind(upload)
            .execute(to.db())
            .await?;
        if row.push_relay_enabled || row.push_relay_url.is_some() || row.server_id.is_some() {
            to.noted(&id, RELAY);
        }
        let off = row.nights_off();
        sqlx::query("UPDATE installation SET nights_off_since = $1")
            .bind(off)
            .execute(to.db())
            .await?;
        if !row.backups_enabled {
            to.noted(&id, if off.is_some() { NIGHTS } else { NIGHTS_ON });
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<LimitsRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let (quota, upload) = sqlx::query_as::<_, (Option<i64>, Option<i64>)>(
                "SELECT quota_bytes, max_upload_bytes FROM storage_limits",
            )
            .fetch_one(to.db())
            .await?;
            if quota.zip(upload) != row.limits() {
                to.differs(&id, "the storage limits aren't the same");
            }
            let off: Option<i64> = sqlx::query_scalar("SELECT nights_off_since FROM installation")
                .fetch_one(to.db())
                .await?;
            if off != row.nights_off() {
                to.differs(&id, "the switch for nightly backups isn't the same");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_moves_is_mine_and_can_be_changed_here() {
        for key in MOVED {
            assert!(known(key).is_ok() && !identity::can_be_saved(key), "{key}");
        }
    }
}
