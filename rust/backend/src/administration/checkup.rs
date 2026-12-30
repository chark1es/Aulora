//! Every half an hour the server counts its large tables, looks at everything
//! that it depends on, and tells owners by mail if backups fail. The job has one
//! row in the database, so one of several servers does it and not each.
use super::{backups, changed, counts, environment};
use crate::{
    Ctx, Env, Handle, Job, Result, Run, State, access,
    mail::{self, About, Letter},
    operations::{self, Effort, Finding},
    stored_id,
};
use aulora_api::{
    Id,
    administration::{Check, CheckNow, Level},
};
use aulora_crypto::Context;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::time::Duration;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How often owners hear about the same trouble.
const REMIND_MS: i64 = 7 * DAY_MS;

/// These are read when an owner looks, so an older answer isn't kept.
const LIVE: [&str; 5] = [
    "server",
    "jobs",
    "backups",
    "encryption key",
    "old database",
];
/// How long the way back from a restore is nobody's business.
const OLD_DATABASE_MS: i64 = 14 * DAY_MS;

impl From<Level> for operations::Level {
    fn from(level: Level) -> Self {
        match level {
            Level::Ok => Self::Ok,
            Level::Warning => Self::Warning,
            Level::Broken => Self::Broken,
            Level::Off => Self::Off,
        }
    }
}

impl From<Finding> for Check {
    fn from(finding: Finding) -> Self {
        Self {
            what: finding.what.into(),
            level: match finding.level {
                operations::Level::Ok => Level::Ok,
                operations::Level::Warning => Level::Warning,
                operations::Level::Broken => Level::Broken,
                operations::Level::Off => Level::Off,
            },
            detail: finding.detail,
        }
    }
}

pub(super) struct Last {
    /// When this server first looked at itself.
    pub first_at: Option<i64>,
    pub at: Option<i64>,
    pub findings: Vec<Check>,
}

pub(super) async fn last(db: &mut PgConnection) -> Result<Last> {
    let (first_at, at, findings) =
        sqlx::query_as::<_, (Option<i64>, Option<i64>, serde_json::Value)>(
            "SELECT first_at, at, findings FROM checkup",
        )
        .fetch_one(db)
        .await?;
    Ok(Last {
        first_at,
        at,
        findings: serde_json::from_value(findings)?,
    })
}

/// While it is there, deleted files stay in the storage.
pub(super) fn old_database(since: i64, now: i64) -> Check {
    Check {
        what: "old database".into(),
        level: Level::Warning,
        detail: operations::why_it_matters(since, now),
    }
}

/// What owners get mail about, again and again for as long as there is a reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Alarm {
    Backups,
    OldDatabase,
}

/// The words around what is wrong.
struct Reminder {
    subject: &'static str,
    before: &'static str,
    after: &'static str,
}

const BACKUPS: Reminder = Reminder {
    subject: "Your Aulora backups need attention",
    before: "The backups of your Aulora server need attention.",
    after: "The server settings in Aulora show the last backups. On the server's machine, the log \
            of the backup service says more.",
};
const OLD_DATABASE: Reminder = Reminder {
    subject: "Deleted files are still kept on your Aulora server",
    before: "Your Aulora server keeps files that people have deleted.",
    after: "Whoever looks after the server's machine can end that once nobody needs the way back.",
};

impl Alarm {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Backups => "backups",
            Self::OldDatabase => "old database",
        }
    }

    fn reminder(self) -> &'static Reminder {
        match self {
            Self::Backups => &BACKUPS,
            Self::OldDatabase => &OLD_DATABASE,
        }
    }

    /// What is wrong now and worth a letter.
    async fn troubles(self, env: &Env, db: &mut PgConnection, now: i64) -> Result<Vec<Check>> {
        Ok(match self {
            Self::Backups => {
                let mut troubles = backups::checks(env, db, now).await?;
                troubles.retain(|check| check.level == Level::Broken);
                troubles
            }
            Self::OldDatabase => {
                let since = operations::replaced_since(db).await?;
                let since = since.filter(|since| now - since >= OLD_DATABASE_MS);
                since
                    .map(|since| old_database(since, now))
                    .into_iter()
                    .collect()
            }
        })
    }

    /// What a letter says about these.
    fn text(self, state: &State, troubles: &[Check]) -> String {
        let details: Vec<&str> = troubles.iter().map(|check| check.detail.as_str()).collect();
        let (reminder, origin) = (self.reminder(), &state.settings().origin);
        format!(
            "{}\n\n{}\n\n{}\n\n{origin}",
            reminder.before,
            details.join("\n\n"),
            reminder.after
        )
    }

    /// What a letter to this owner has to say now. It may have waited for hours, and by then
    /// something else can be wrong. Nothing if it isn't true any more.
    pub(crate) async fn words(
        self,
        state: &State,
        db: &mut PgConnection,
        owner: &Id,
    ) -> Result<Option<String>> {
        let is_owner = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM members m JOIN users u ON u.id = m.user_id
                WHERE m.user_id = $1 AND m.owner AND u.disabled_at IS NULL)",
        )
        .bind(owner.as_str())
        .fetch_one(&mut *db)
        .await?;
        if !is_owner {
            return Ok(None);
        }
        let troubles = self.troubles(state.env(), db, state.now()).await?;
        Ok((!troubles.is_empty()).then(|| self.text(state, &troubles)))
    }

    /// The relay has taken a letter to an owner. Until then nobody has heard, and it is tried
    /// again however long the relay is away.
    pub(crate) async fn heard(self, ctx: &mut Ctx) -> Result<()> {
        let sql = match self {
            Self::Backups => "UPDATE checkup SET backups_mailed_at = $1",
            Self::OldDatabase => "UPDATE checkup SET old_database_mailed_at = $1",
        };
        sqlx::query(sql).bind(ctx.now).execute(ctx.db()).await?;
        Ok(())
    }

    /// Writes to every owner, and once a week again. `mailed_at` is when one last heard.
    async fn remind(self, ctx: &mut Ctx, state: &State, mailed_at: Option<i64>) -> Result<()> {
        let now = ctx.now;
        let troubles = self.troubles(state.env(), ctx.db(), now).await?;
        if troubles.is_empty() {
            // The next trouble is news again.
            let sql = match self {
                Self::Backups => "UPDATE checkup SET backups_mailed_at = NULL",
                Self::OldDatabase => "UPDATE checkup SET old_database_mailed_at = NULL",
            };
            sqlx::query(sql).execute(ctx.db()).await?;
        } else if mailed_at.is_none_or(|at| now - at >= REMIND_MS) {
            mail_owners(ctx, state, self, &troubles).await?;
        }
        Ok(())
    }
}

/// Speaks up when backups fail or stop, and when a restore's old database has
/// been forgotten.
async fn alarm(run: &Run) -> Result<()> {
    let mut ctx = run.begin().await?;
    let (now, state) = (ctx.now, run.state.clone());
    // The lock lets two servers mail only once.
    let (backups_at, old_at) = sqlx::query_as::<_, (Option<i64>, Option<i64>)>(
        "UPDATE checkup SET first_at = coalesce(first_at, $1)
         RETURNING backups_mailed_at, old_database_mailed_at",
    )
    .bind(now)
    .fetch_one(ctx.db())
    .await?;
    Alarm::Backups.remind(&mut ctx, &state, backups_at).await?;
    Alarm::OldDatabase.remind(&mut ctx, &state, old_at).await?;
    ctx.commit().await
}

/// Without mail nobody hears, and the next look tries again. A restored copy stays
/// quiet, because the real server speaks for itself.
async fn mail_owners(ctx: &mut Ctx, state: &State, alarm: Alarm, troubles: &[Check]) -> Result<()> {
    if state.held().is_some() || mail::configured(state, ctx.db()).await.is_err() {
        return Ok(());
    }
    let owners = sqlx::query_as::<_, (String, String)>(
        "SELECT a.user_id, a.email FROM members m JOIN accounts a ON a.user_id = m.user_id
         JOIN users u ON u.id = m.user_id WHERE m.owner AND u.disabled_at IS NULL
         ORDER BY a.email",
    )
    .fetch_all(ctx.db())
    .await?;
    let text = alarm.text(state, troubles);
    for (owner, email) in owners {
        let owner = stored_id(owner)?;
        let letter = Letter::new(&email, alarm.reminder().subject, &text);
        mail::enqueue(ctx, &letter.about(About::Alarm { alarm, owner })).await?;
    }
    Ok(())
}

/// What came of a real try of the call relay.
#[derive(Serialize, Deserialize)]
struct Tried {
    at: i64,
    /// Of the settings. With others it says nothing.
    setup: String,
    checks: Vec<Check>,
}

const RELAY: &str = "call relay";
/// What only a real try can tell. A regular look repeats what came of the last one.
const TRIED: [&str; 3] = [RELAY, "call codecs", "call address"];

/// A digest of what decides whether a try of the call relay still counts.
fn relay_setup(env: &Env) -> String {
    let mut digest = Sha256::new();
    for name in [
        "TURN_URLS",
        "TURN_SECRET",
        "LIVEKIT_API_URL",
        "LIVEKIT_API_KEY",
        "LIVEKIT_API_SECRET",
        "LIVEKIT_VIDEO_CODECS",
        "LIVEKIT_STUN_SERVERS",
        "NODE_IP",
    ] {
        digest.update(env.get(name).unwrap_or_default());
        digest.update([0u8]);
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What to say about a call relay that this checkup didn't try.
fn untried(tried: Option<&Tried>, setup: &str, now: i64) -> Vec<Check> {
    let Some(tried) = tried.filter(|tried| tried.setup == setup) else {
        return vec![Check {
            what: RELAY.into(),
            level: Level::Warning,
            detail: "It is set up and was never tried. Ask for a check to try it.".into(),
        }];
    };
    let ago = backups::ago(now - tried.at);
    let again = tried.checks.iter().cloned();
    again
        .map(|check| Check {
            detail: format!("{} (tried {ago})", check.detail),
            ..check
        })
        .collect()
}

/// Whether to sign in to the mail relay: once a day, after a change, and after
/// a failure until it works. In between it is enough that the relay answers.
fn sign_in_due(last: Option<i64>, same: bool, now: i64) -> bool {
    !same || last.is_none_or(|at| now - at >= DAY_MS)
}

pub(super) const MAIL: &str = "checkup.mail";

fn mail_context() -> Context {
    Context::new(MAIL)
}

struct Before {
    env: Env,
    mail: Option<String>,
    signed_in_at: Option<i64>,
    same_mail: bool,
    tried: Option<Tried>,
}

async fn before(state: &State) -> Result<Before> {
    let mut db = state.pool().acquire().await?;
    let (signed_in_at, sealed, tried) =
        sqlx::query_as::<_, (Option<i64>, Option<String>, Option<serde_json::Value>)>(
            "SELECT mail_signed_in_at, mail_sealed, call_relay FROM checkup",
        )
        .fetch_one(&mut *db)
        .await?;
    let mail = mail::fingerprint(state, &mut db).await?;
    let known = sealed.and_then(|sealed| {
        let opened = state.keys().open_string(&mail_context(), &sealed);
        opened.ok()
    });
    Ok(Before {
        env: environment(state, &mut db).await?,
        same_mail: mail == known,
        mail,
        signed_in_at,
        tried: tried.map(serde_json::from_value).transpose()?,
    })
}

async fn look(run: &Run, asked: bool) -> Result<()> {
    let state = &run.state;
    alarm(run).await?;
    {
        let mut db = state.pool().acquire().await?;
        counts::measure(&mut db, state.now()).await?;
    }
    // A restored copy has the real server's settings, so by itself it leaves
    // the services of that server alone.
    if state.held().is_some() && !asked {
        return Ok(());
    }
    let before = before(state).await?;
    let sign_in = asked || sign_in_due(before.signed_in_at, before.same_mail, state.now());
    let effort = if asked {
        Effort::Full
    } else {
        Effort::Regular { sign_in }
    };
    // This talks to other servers, so nothing is locked meanwhile.
    let mut findings = operations::examine(state, effort).await;
    findings.retain(|finding| !LIVE.contains(&finding.what));
    let mut checks: Vec<Check> = findings.into_iter().map(Check::from).collect();

    let mut ctx = run.begin().await?;
    let now = ctx.now;
    let told = checks.iter().filter(|c| TRIED.contains(&c.what.as_str()));
    let told: Vec<Check> = told.cloned().collect();
    if asked {
        let tried = Tried {
            at: now,
            setup: relay_setup(&before.env),
            checks: told,
        };
        sqlx::query("UPDATE checkup SET call_relay = $1")
            .bind(serde_json::to_value(tried)?)
            .execute(ctx.db())
            .await?;
    } else {
        let setup = relay_setup(&before.env);
        let again = untried(before.tried.as_ref(), &setup, now).into_iter();
        // Some faults of a relay show without a try, and that there is none.
        checks.extend(again.filter(|c| !told.iter().any(|known| known.what == c.what)));
    }

    let works = checks
        .iter()
        .any(|check| check.what == "mail" && check.level == Level::Ok);
    let signed_in_at = match (works, sign_in) {
        (false, _) => None,
        (true, true) => Some(now),
        (true, false) => before.signed_in_at,
    };
    let sealed = before
        .mail
        .map(|print| state.keys().seal_string(&mail_context(), &print))
        .transpose()
        .map_err(anyhow::Error::from)?;
    sqlx::query(
        "UPDATE checkup SET findings = $1, at = $2, mail_signed_in_at = $3, mail_sealed = $4",
    )
    .bind(serde_json::to_value(checks)?)
    .bind(now)
    .bind(signed_in_at)
    .bind(sealed)
    .execute(ctx.db())
    .await?;
    changed(&mut ctx, "overview");
    ctx.commit().await
}

#[derive(Serialize, Deserialize)]
pub(super) struct Checkup {}
impl Job for Checkup {
    const KIND: &'static str = "administration.checkup";
    const LANE: crate::Lane = crate::Lane::Outside;
    const EVERY: Option<Duration> = Some(Duration::from_secs(30 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        look(run, false).await
    }
}

/// Once, because an owner asked.
#[derive(Serialize, Deserialize)]
pub(super) struct Now {}
impl Job for Now {
    const KIND: &'static str = "administration.checkup_now";
    const LANE: crate::Lane = crate::Lane::Outside;

    async fn run(self, run: &Run) -> Result<()> {
        look(run, true).await
    }
}

impl Handle for CheckNow {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::require_owner(ctx.db(), &user, now).await?;
        ctx.enqueue(&Now {}, Some("now"), now).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_is_signed_in_to_once_a_day_and_when_there_is_a_reason() {
        let now = 10 * DAY_MS;
        assert!(!sign_in_due(Some(now), true, now));
        assert!(!sign_in_due(Some(now - DAY_MS + 1), true, now));
        assert!(sign_in_due(Some(now - DAY_MS), true, now));
        // Other settings, and after a failure or never.
        assert!(sign_in_due(Some(now), false, now));
        assert!(sign_in_due(None, true, now));
    }

    #[test]
    fn a_try_of_the_call_relay_counts_for_its_own_settings() {
        let env = Env::new([("TURN_URLS", "turn:a.example"), ("TURN_SECRET", "one")]);
        let setup = relay_setup(&env);
        assert_ne!(setup, relay_setup(&env.with("TURN_SECRET", "two")));
        let broken = Check {
            what: RELAY.into(),
            level: Level::Broken,
            detail: "It refuses".into(),
        };
        let tried = Tried {
            at: 0,
            setup: setup.clone(),
            checks: vec![broken],
        };
        let later = untried(Some(&tried), &setup, 3 * DAY_MS);
        assert_eq!(later[0].level, Level::Broken);
        assert_eq!(later[0].detail, "It refuses (tried 3 days ago)");
        assert_eq!(untried(Some(&tried), "other", 0)[0].level, Level::Warning);
        assert_eq!(untried(None, &setup, 0)[0].level, Level::Warning);
    }
}
