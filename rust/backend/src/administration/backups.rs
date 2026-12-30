//! Whether there is a backup to go back to. In 1.x they failed for months and
//! nobody noticed, so this says it in plain words and also sends mail.
use crate::{Env, Result, operations};
use aulora_api::{
    administration::{Backups, Check, LastBackup, Level},
    operations::BackupState,
};
use sqlx::PgConnection;

const HOUR_MS: i64 = 60 * 60 * 1000;
/// One night may be missed before it counts as broken.
const OLD_MS: i64 = 48 * HOUR_MS;
/// For so long owners get mail about files that the storage lost since an earlier backup. Then
/// they know, and the overview alone goes on saying it.
const NEWS_MS: i64 = 7 * 24 * HOUR_MS;
/// The runner looks every few seconds.
const IGNORED_MS: i64 = HOUR_MS / 6;

#[derive(Clone, Debug)]
struct Run {
    state: BackupState,
    at: i64,
    bytes: Option<i64>,
    message: Option<String>,
    one_disk: bool,
    passed: Option<bool>,
    /// The key to it is in the bundled Vault, whose storage it doesn't have.
    without_vault: bool,
}

/// What the runner's history says.
#[derive(Clone, Debug, Default)]
pub(super) struct Facts {
    /// `false` if the deployment wants none. An owner can't change that.
    allowed: bool,
    /// An owner has turned them off.
    off: bool,
    /// The last one that ended, and the last one that can be restored, even if it lacks something.
    last: Option<Run>,
    good: Option<Run>,
    /// When the last one was made that lacks nothing, as far as anybody knows.
    whole_at: Option<i64>,
    /// The last trial restore that found everything.
    checked_at: Option<i64>,
    /// How many files the storage had lost at the last good one, and whether some of them, or
    /// others, were lost within [`NEWS_MS`] before.
    lost: i64,
    newly: bool,
    /// What all of them take, in words, and whether the disk is too small for that.
    space: Option<(bool, String)>,
    /// An owner asked, and no runner has answered.
    ignored_since: Option<i64>,
}

type Row = (
    String,
    i64,
    Option<i64>,
    Option<String>,
    bool,
    Option<bool>,
    bool,
);

async fn newest(db: &mut PgConnection, states: &[&str]) -> Result<Option<Run>> {
    let row = sqlx::query_as::<_, Row>(
        "SELECT state, finished_at, bytes, message, one_disk, check_passed, without_vault
         FROM backup_runs WHERE state = ANY($1) AND finished_at IS NOT NULL
         ORDER BY finished_at DESC LIMIT 1",
    )
    .bind(states)
    .fetch_optional(db)
    .await?;
    Ok(row.map(
        |(state, at, bytes, message, one_disk, passed, without_vault)| Run {
            state: match state.as_str() {
                "succeeded" => BackupState::Succeeded,
                "incomplete" => BackupState::Incomplete,
                _ => BackupState::Failed,
            },
            at,
            bytes,
            message,
            one_disk,
            passed,
            without_vault,
        },
    ))
}

pub(super) async fn read(env: &Env, db: &mut PgConnection) -> Result<Facts> {
    let good = ["succeeded", "incomplete"];
    let (checked_at, ignored_since) = sqlx::query_as::<_, (Option<i64>, Option<i64>)>(
        "SELECT max(checked_at) FILTER (WHERE check_passed AND NOT without_vault),
            CASE WHEN NOT bool_or(state = 'running')
                THEN min(requested_at) FILTER (WHERE state = 'requested') END
         FROM backup_runs",
    )
    .fetch_one(&mut *db)
    .await?;
    let off = sqlx::query_scalar("SELECT nights_off_since IS NOT NULL FROM installation")
        .fetch_one(&mut *db)
        .await?;
    let whole_at = sqlx::query_scalar(
        "SELECT max(finished_at) FROM backup_runs WHERE state = 'succeeded' AND NOT without_vault
            AND check_passed IS NOT FALSE",
    )
    .fetch_one(&mut *db)
    .await?;
    let (lost, newly) = sqlx::query_as::<_, (i64, bool)>(
        // The runner compares the files themselves, so one that is lost while another one came
        // back counts. One that an earlier backup still had is only in the number.
        "SELECT l.lost_files, EXISTS (SELECT 1 FROM backup_runs e WHERE e.state = ANY($1)
                AND e.finished_at BETWEEN l.finished_at - $2 AND l.finished_at
                AND (e.newly_lost > 0 OR e.lost_files < l.lost_files))
         FROM backup_runs l WHERE l.state = ANY($1) AND l.finished_at IS NOT NULL
         ORDER BY l.finished_at DESC LIMIT 1",
    )
    .bind(&good[..])
    .bind(NEWS_MS)
    .fetch_optional(&mut *db)
    .await?
    .unwrap_or_default();
    let space = sqlx::query_as::<_, (i64, Option<i64>, i64)>(
        "SELECT kept_bytes, free_bytes, coalesce(growing_bytes, 0) FROM backup_runs
         WHERE kept_bytes IS NOT NULL ORDER BY finished_at DESC LIMIT 1",
    )
    .fetch_optional(&mut *db)
    .await?
    .map(|(kept, free, growing)| operations::space(kept, free, growing));
    Ok(Facts {
        allowed: operations::nights_allowed(env),
        off,
        last: newest(&mut *db, &["succeeded", "incomplete", "failed"]).await?,
        good: newest(db, &good).await?,
        whole_at,
        checked_at,
        lost,
        newly,
        space,
        ignored_since,
    })
}

impl Facts {
    fn nightly(&self) -> bool {
        self.allowed && !self.off
    }
}

/// What there is to say about backups now. The command line says the same as the overview.
pub(crate) async fn checks(env: &Env, db: &mut PgConnection, now: i64) -> Result<Vec<Check>> {
    let first_at = sqlx::query_scalar::<_, Option<i64>>("SELECT first_at FROM checkup")
        .fetch_one(&mut *db)
        .await?;
    let facts = read(env, db).await?;
    Ok(judge(&facts, first_at.unwrap_or(now), now))
}

pub(super) fn ago(ms: i64) -> String {
    match ms.max(0) / (24 * HOUR_MS) {
        0 => "today".into(),
        1 => "yesterday".into(),
        days => format!("{days} days ago"),
    }
}

/// Everything that is wrong, or one line that says it's fine. `first_at` is
/// when this server began to look, so that a new one isn't alarmed at once.
pub(super) fn judge(facts: &Facts, first_at: i64, now: i64) -> Vec<Check> {
    let mut checks = Vec::new();
    // Whoever has turned the nightly ones off gets no mail about backups.
    let broken = if facts.nightly() {
        Level::Broken
    } else {
        Level::Warning
    };
    let mut say = |level, detail: String| {
        checks.push(Check {
            what: "backups".into(),
            level,
            detail,
        });
    };
    let failed = facts
        .last
        .as_ref()
        .filter(|last| last.state == BackupState::Failed);
    if let Some(last) = failed {
        let reason = last.message.as_deref().unwrap_or("It didn't say why.");
        say(
            broken,
            format!("The last backup failed ({}): {reason}", ago(now - last.at)),
        );
    }
    if facts.ignored_since.is_some_and(|at| now - at >= IGNORED_MS) {
        say(
            broken,
            "A backup was asked for and nothing makes it. Start the backup service.".into(),
        );
    }
    if !facts.nightly() {
        let why = if facts.allowed {
            "an owner has turned that off"
        } else {
            "BACKUP_ENABLED is false"
        };
        say(
            Level::Warning,
            format!("No backup is made at night, because {why}."),
        );
    }
    match &facts.good {
        None if facts.nightly() && now - first_at >= OLD_MS => say(
            Level::Broken,
            "There is no backup. If the disk fails, everything is lost. Check that the backup \
             service runs."
                .into(),
        ),
        None => say(Level::Warning, "There is no backup yet.".into()),
        Some(good) => {
            if facts.nightly() && now - good.at >= OLD_MS {
                say(
                    Level::Broken,
                    format!(
                        "Backups have stopped. The last one was made {}. Check that the backup \
                         service runs.",
                        ago(now - good.at)
                    ),
                );
            }
            if good.passed == Some(false) {
                say(
                    broken,
                    "The last backup failed its trial restore, so it may be useless. Make a new \
                     one."
                        .into(),
                );
            }
            if good.without_vault {
                say(
                    broken,
                    "The last backup doesn't have Vault's storage, which holds the key to it. If \
                     this machine is lost, nobody can read that backup. On the machine, `docker \
                     compose logs vault-copy` says why. Then make a new one."
                        .into(),
                );
            }
            if facts.lost > 0 {
                let what = if good.state == BackupState::Incomplete {
                    "and not every one of them is in a backup. Look at the disk. If they can't be \
                     had back, `auloractl restore <the last backup> --replace --force` goes on \
                     without them for good"
                } else {
                    "and the last backup still has them. Look at the disk, and restore that backup \
                     to have them back"
                };
                say(
                    if facts.newly { broken } else { Level::Warning },
                    format!("The storage has lost {} stored files, {what}.", facts.lost),
                );
            }
            if let Some((true, text)) = &facts.space {
                say(Level::Warning, text.clone());
            }
            if good.one_disk {
                let space = facts.space.as_ref().filter(|(tight, _)| !tight);
                let space = space
                    .map(|(_, text)| format!(" {text}"))
                    .unwrap_or_default();
                say(
                    Level::Warning,
                    format!(
                        "Every copy is on the disk that also holds the data. Keep one somewhere \
                         else with BACKUP_S3_ENDPOINT_URL.{space}"
                    ),
                );
            }
            if facts.checked_at.is_none() {
                say(
                    Level::Warning,
                    "No backup was ever tried. Run a trial restore.".into(),
                );
            }
        }
    }
    if checks.is_empty() {
        let at = facts.good.as_ref().map_or(now, |good| good.at);
        checks.push(Check {
            what: "backups".into(),
            level: Level::Ok,
            detail: match &facts.space {
                Some((_, text)) => format!("The last one was made {}. {text}", ago(now - at)),
                None => format!("The last one was made {}.", ago(now - at)),
            },
        });
    }
    checks
}

pub(super) fn summary(facts: &Facts) -> Backups {
    Backups {
        nightly: facts.nightly(),
        can_switch: facts.allowed,
        last: facts.last.as_ref().map(|last| LastBackup {
            state: last.state,
            at: last.at,
            bytes: last.bytes,
            message: last.message.clone(),
        }),
        last_good_at: facts.whole_at,
        last_checked_at: facts.checked_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000 * HOUR_MS;

    fn run(state: BackupState, at: i64) -> Run {
        Run {
            state,
            at,
            bytes: Some(1),
            message: None,
            one_disk: false,
            passed: None,
            without_vault: false,
        }
    }

    fn healthy() -> Facts {
        let good = run(BackupState::Succeeded, NOW - HOUR_MS);
        Facts {
            allowed: true,
            off: false,
            last: Some(good.clone()),
            whole_at: Some(good.at),
            good: Some(good),
            checked_at: Some(1),
            lost: 0,
            newly: false,
            space: None,
            ignored_since: None,
        }
    }

    fn levels(facts: &Facts, first_at: i64) -> Vec<Level> {
        let checks = judge(facts, first_at, NOW);
        checks.iter().map(|check| check.level).collect()
    }

    #[test]
    fn a_recent_and_tried_backup_is_fine() {
        assert_eq!(levels(&healthy(), 0), [Level::Ok]);
    }

    #[test]
    fn a_failure_is_broken_even_after_a_good_one() {
        let facts = Facts {
            last: Some(Run {
                message: Some("the disk is full".into()),
                ..run(BackupState::Failed, NOW)
            }),
            ..healthy()
        };
        let checks = judge(&facts, 0, NOW);
        assert_eq!(checks[0].level, Level::Broken);
        assert!(checks[0].detail.contains("the disk is full"));
    }

    #[test]
    fn backups_that_stopped_are_broken_after_two_days() {
        let old = |age| Facts {
            good: Some(run(BackupState::Succeeded, NOW - age)),
            ..healthy()
        };
        assert_eq!(levels(&old(OLD_MS - 1), 0), [Level::Ok]);
        assert_eq!(levels(&old(OLD_MS), 0), [Level::Broken]);
    }

    #[test]
    fn a_new_server_has_two_days_for_its_first_backup() {
        let none = Facts {
            allowed: true,
            ..Facts::default()
        };
        assert_eq!(levels(&none, NOW - OLD_MS + 1), [Level::Warning]);
        assert_eq!(levels(&none, NOW - OLD_MS), [Level::Broken]);
    }

    #[test]
    fn whoever_switched_them_off_is_reminded_and_not_alarmed() {
        let old = Facts {
            good: Some(run(BackupState::Succeeded, 0)),
            ..healthy()
        };
        for (allowed, off, who) in [
            (false, false, "BACKUP_ENABLED"),
            (false, true, "BACKUP_ENABLED"),
            (true, true, "an owner"),
        ] {
            let facts = Facts {
                allowed,
                off,
                ..old.clone()
            };
            let checks = judge(&facts, 0, NOW);
            assert_eq!(checks.len(), 1, "{checks:?}");
            assert_eq!(checks[0].level, Level::Warning);
            assert!(checks[0].detail.contains(who), "{checks:?}");
            assert!(!summary(&facts).nightly);
            assert_eq!(summary(&facts).can_switch, allowed);
        }
        let none = Facts::default();
        assert_eq!(levels(&none, 0), [Level::Warning, Level::Warning]);
    }

    #[test]
    fn weak_backups_are_named() {
        let with = |change: fn(&mut Run)| {
            let mut good = run(BackupState::Succeeded, NOW);
            change(&mut good);
            Facts {
                good: Some(good),
                ..healthy()
            }
        };
        assert_eq!(
            levels(&with(|r| r.passed = Some(false)), 0),
            [Level::Broken]
        );
        assert_eq!(levels(&with(|r| r.one_disk = true), 0), [Level::Warning]);
        let closed = with(|r| r.without_vault = true);
        assert_eq!(levels(&closed, 0), [Level::Broken]);
        // Whoever has turned the nightly ones off only reads it.
        let off = Facts {
            off: true,
            ..closed
        };
        assert_eq!(levels(&off, 0), [Level::Warning, Level::Warning]);
        for (newly, level) in [(true, Level::Broken), (false, Level::Warning)] {
            for state in [BackupState::Incomplete, BackupState::Succeeded] {
                let facts = Facts {
                    good: Some(run(state, NOW)),
                    lost: 2,
                    newly,
                    ..healthy()
                };
                let checks = judge(&facts, 0, NOW);
                assert_eq!(checks.len(), 1);
                assert_eq!(checks[0].level, level);
                assert!(checks[0].detail.contains("lost 2 stored files"));
                // Like every other fault, it is no mail for whoever has turned them off.
                let off = Facts { off: true, ..facts };
                assert_eq!(levels(&off, 0), [Level::Warning, Level::Warning]);
            }
        }
        for tight in [true, false] {
            let facts = Facts {
                space: Some((tight, "They take 3 GB.".into())),
                ..healthy()
            };
            let checks = judge(&facts, 0, NOW);
            assert_eq!(checks.len(), 1);
            assert!(checks[0].detail.contains("3 GB"));
            assert_eq!(checks[0].level == Level::Warning, tight);
        }
        let untried = Facts {
            checked_at: None,
            ..healthy()
        };
        assert_eq!(levels(&untried, 0), [Level::Warning]);
    }

    #[test]
    fn a_request_that_nobody_takes_is_broken() {
        let asked = |age| Facts {
            ignored_since: Some(NOW - age),
            ..healthy()
        };
        assert_eq!(levels(&asked(IGNORED_MS - 1), 0), [Level::Ok]);
        assert_eq!(levels(&asked(IGNORED_MS), 0), [Level::Broken]);
    }
}
