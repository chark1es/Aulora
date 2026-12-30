//! One screen that says how the server is doing. It reads single rows, short
//! indexes and at most a few thousand rows, however large the workspace is.
use super::{backups, checkup, counts, jobs, limits};
use crate::{
    Answer, Result, State, View, access, licensing,
    operations::{self, Queue},
    reseal::{self, Older, Progress},
};
use aulora_api::{
    administration::{
        Check, Counts, EncryptionKey, GetOverview, Jobs, KeyHealth, KeyUse, Level, Overview,
        Resealing, Storage,
    },
    licensing::{License, LicenseState},
};
use aulora_crypto::KeyState;

/// The checkup runs every half an hour. After this it isn't running at all.
const STALE_MS: i64 = 2 * 60 * 60 * 1000;

fn keys(state: &State, older: &[Older]) -> Vec<EncryptionKey> {
    let active = state.keys().active_version();
    let list = state.keys().readiness();
    list.into_iter()
        .map(|key| {
            let known = older.iter().find(|one| one.version == key.version);
            let uses = known.map_or(&[][..], |one| one.used_by.as_slice());
            EncryptionKey {
                active: active.as_ref() == Some(&key.version),
                provider: key.provider.as_str().into(),
                health: match key.state {
                    KeyState::Ready => KeyHealth::Ready,
                    KeyState::Unproven => KeyHealth::Unproven,
                    KeyState::Blocked(_) => KeyHealth::Blocked,
                },
                unused_since: known.and_then(|one| one.unused_since),
                used_by: uses
                    .iter()
                    .map(|one| KeyUse {
                        place: one.place.clone(),
                        values: one.values,
                        ends: one.ends,
                    })
                    .collect(),
                version: key.version,
            }
        })
        .collect()
}

/// How far the way to a new key is, and what the operator does at its end.
fn older_keys(older: &[Older], progress: Option<&Progress>) -> Vec<Check> {
    let what = "older encryption key";
    let mut checks = Vec::new();
    for key in older {
        let version = &key.version;
        let detail = match (key.unused_since, progress) {
            (Some(since), _) => {
                let since = reseal::day(since);
                format!(
                    "Nothing on this server needs version {version} any more. Backups from \
                     before {since} still do, and so can a database that a restore put aside. \
                     `auloractl key remove {version}` takes it out of the settings and keeps a \
                     copy for them."
                )
            }
            (None, Some(now)) if now.finished < now.places => format!(
                "Version {version} is still needed while everything is sealed again with version \
                 {}: {} of {} places are done.",
                now.version, now.finished, now.places
            ),
            _ if key.used_by.is_empty() => {
                format!("Version {version} is still needed until the server has looked for uses.")
            }
            _ => format!(
                "Version {version} is still needed for {}.",
                reseal::told(&key.used_by)
            ),
        };
        checks.push(check(what, Level::Ok, detail));
    }
    if let Some(now) = progress.filter(|now| now.failed > 0) {
        checks.push(check(
            what,
            Level::Warning,
            format!(
                "{} values can't be opened, so they can't be sealed again, and their key stays \
                 in use. The server's log names the places.",
                now.failed
            ),
        ));
    }
    checks
}

fn check(what: &str, level: Level, detail: impl Into<String>) -> Check {
    Check {
        what: what.into(),
        level,
        detail: detail.into(),
    }
}

/// A license that ended is worth a warning. It never stops anything.
fn license_check(license: &License) -> Check {
    let level = match license.state {
        LicenseState::Active if license.problem.is_none() => Level::Ok,
        LicenseState::Unlicensed => Level::Off,
        _ => Level::Warning,
    };
    let detail = match (&license.problem, license.state) {
        (Some(problem), LicenseState::Active) => problem,
        _ => &license.note,
    };
    check("license", level, detail.as_str())
}

fn rank(level: Level) -> u8 {
    match level {
        Level::Broken => 0,
        Level::Warning => 1,
        Level::Ok => 2,
        Level::Off => 3,
    }
}

impl Answer for GetOverview {
    async fn run(self, view: &mut View) -> Result<Overview> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        access::require_owner(db, &user, now).await?;
        let (database_version, schema) = sqlx::query_as::<_, (String, i64)>(
            "SELECT current_setting('server_version'),
                (SELECT coalesce(max(version), 0) FROM _sqlx_migrations)",
        )
        .fetch_one(&mut *db)
        .await?;
        let last = checkup::last(db).await?;
        let facts = backups::read(state.env(), db).await?;
        let queue = Queue::read(&state, db).await?;
        let license = licensing::status(&state, db, now).await?;
        let limits = limits(&state, db).await?;
        let old_database = operations::replaced_since(&mut *db).await?;
        let members = counts::read(db, "members").await?;
        let channels = counts::read(db, "channels").await?;
        let devices = counts::read(db, "devices").await?;
        let files = counts::read(db, "files").await?;
        let used = counts::read(db, "used").await?;
        let deleted = counts::read(db, "deleted").await?;
        let older = reseal::older(db).await?;
        let progress = reseal::progress(&state, db).await?;
        let missing = || anyhow::anyhow!("a table is missing from the counted ones");

        let mut checks = backups::judge(&facts, last.first_at.unwrap_or(now), now);
        checks.extend(jobs::judge(&queue, now));
        checks.push(license_check(&license));
        checks.extend(operations::encryption(&state).into_iter().map(Check::from));
        checks.extend(older_keys(&older, progress.as_ref()));
        checks.push(match state.held() {
            None => check("server", Level::Ok, "It runs."),
            Some(reason) => {
                let next = if state.is_rehearsal() {
                    "It can never become the real server."
                } else {
                    "Check it, then run `aulora go-live` and restart it."
                };
                let why = format!("It sends nothing to the outside, because {reason}. {next}");
                check("server", Level::Warning, why)
            }
        });
        if last.at.is_some_and(|at| now - at >= STALE_MS) {
            checks.push(check(
                "checkup",
                Level::Warning,
                "Mail, storage, calls and push weren't tried for hours, so what is said about \
                 them here may be old.",
            ));
        }
        if let Some(since) = old_database {
            checks.push(checkup::old_database(since, now));
        }
        checks.extend(last.findings);
        checks.sort_by_key(|check| rank(check.level));

        let settings = state.settings();
        Ok(Overview {
            version: settings.version.clone(),
            api_version: aulora_api::API_VERSION,
            min_client_version: settings.min_client_version.clone(),
            recommended_client_version: settings.recommended_client_version.clone(),
            database_version,
            schema,
            counts: Counts {
                members: members.ok_or_else(missing)?.0,
                channels: channels.ok_or_else(missing)?.0,
                devices: devices.map(|(count, _)| count),
                files: files.map(|(count, _)| count),
            },
            storage: Storage {
                used_bytes: used.map(|(_, bytes)| bytes),
                deleted_bytes: deleted.map(|(_, bytes)| bytes),
                quota_bytes: limits.quota_bytes,
                max_upload_bytes: limits.max_upload_bytes,
            },
            backups: backups::summary(&facts),
            jobs: Jobs {
                queued: queue.queued,
                running: queue.running,
                dead: queue.dead,
            },
            license,
            keys: keys(&state, &older),
            resealing: progress.map(|now| Resealing {
                version: now.version,
                places: now.places,
                finished: now.finished,
                moved: now.moved,
                failed: now.failed,
            }),
            checks,
            checked_at: last.at,
        })
    }
}
