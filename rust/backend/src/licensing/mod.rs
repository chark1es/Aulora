//! The commercial license: a key, what the licensing server says about it, and
//! the monthly number of active people. See the README beside this file.
//!
//! **For other features.** Call [`record`] when a member shows presence or
//! sends a message. Never ask whether there is a license before you let
//! someone do something.
mod import;
mod proof;
mod refresh;
mod report;

use crate::{
    Address, Answer, Caller, Ctx, Error, Handle, Happening, MessageHook, Module, Result, State,
    View, http::Body,
};
use crate::{access, administration, identity, limit, trouble};
use aulora_api::{
    Id,
    licensing::{GetLicense, License, LicenseState, RemoveKey, SetKey, Verified, path},
};
use aulora_crypto::{Context, scope};
use axum::{Json, Router, extract::State as Shared, routing::post};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

/// Where keys are checked, unless `AULORA_LICENSE_SERVER_URL` says otherwise.
const SERVER: &str = "https://aulora-licenses.spwnd.dev";
/// The key that it signs with. The private half is only there.
const PUBLIC_KEY: &str = "-----BEGIN PUBLIC KEY-----
MIIBojANBgkqhkiG9w0BAQEFAAOCAY8AMIIBigKCAYEAuGVKTJ/KLUVh5gobpDf2
5H3jARcKWkEaidKPpQ1qXkYaiwcBR8o+CNywXtX6h4JKOEzzVk0GwfKKEP0RMp+v
MVdpQ77x5hxVIhHO0HEgEGqvy0bBrLIwZwguXlyO826GaPqX6MRUnDp/gqp84mrU
Ry1lTojSnySMYzTiOMtz9JKR6WZch1xEpbDPDkqe6/kb4HYDOIeqhrMrsY6G/w59
LNMcpoKte+s54p8MJvsoi+mBQoAiV3q+idJi+lqplKxsqiErBtVOq2PvCVOXrf+X
NYFZuFufezpErpiQfI52NByTfKlFkmZxYbVkslnJCchJzCnbu8Oz7sc8qqPdF0P9
nzkD8tKY2ChPE3/SUBdAsl5RdByaVw0ukHUZCpV8AxwyY4fCUqE2GpcNq+/pjU1e
/AJTX6qbtxCSEZnN6fyotjYcGejeMrr+iPGc6Zj/70AOk6wLlW5YsmtBIJjqnSZo
oEBgNxbxEIUKpe8/Xi3Jb7re+Rgr59YZ1d/+kQC5W0TjAgMBAAE=
-----END PUBLIC KEY-----
";

/// The billing model that counts active people. Older licenses have seats.
const BILLED: &str = "monthly-active-users";

const FREE: &str = "Personal and noncommercial use is free. Company subscriptions are $1 per \
                    monthly active user.";
const UNSUPPORTED: &str =
    "This key uses an unsupported format. Request an AULORA2 subscription key.";
const LOST: &str = "The saved key can't be opened with this server's encryption keys. Enter it \
                    again.";
const WAITING: &str = "The key is saved and awaiting validation by the Aulora licensing server.";
const EXPIRED: &str = "The paid license term has expired. Renew the subscription to stay licensed.";
const STALE: &str = "Server validation has expired. Check connectivity to the Aulora licensing \
                     server and verify again.";
const CROWDED: &str = "This installation exceeds the paid seat count. Increase the company \
                       subscription before verifying again.";

/// What the licensing server last said, stored with the names of 1.x.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Verdict {
    state: LicenseState,
    license_id: Option<String>,
    billing_model: Option<String>,
    tier: Option<String>,
    licensee: Option<String>,
    issued_at: Option<i64>,
    /// The end of the paid term.
    expires_at: Option<i64>,
    checked_at: i64,
    /// The end of this answer, at most an hour after it.
    valid_until: i64,
    note: String,
    tags: Vec<String>,
    seats: i64,
}

fn is_key(key: &str) -> bool {
    key.strip_prefix("AULORA2_").is_some_and(|rest| {
        rest.len() == 43
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

fn hash(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn mask(key: &str) -> String {
    let letters: Vec<char> = key.chars().collect();
    if letters.len() <= 10 {
        return "…".into();
    }
    let part = |range: &[char]| range.iter().collect::<String>();
    format!(
        "{}…{}",
        part(&letters[..8]),
        part(&letters[letters.len() - 4..])
    )
}

/// The key as it was found in the database.
enum Saved {
    None,
    /// Sealed with an encryption key that is gone.
    Lost,
    Key(String),
}

struct Row {
    saved: Saved,
    hash: Option<String>,
    verdict: Option<Verdict>,
    problem: Option<String>,
}

const KEY: &str = "license-key";

fn key_context() -> Context {
    Context::new(KEY)
}

async fn load(state: &State, db: &mut PgConnection) -> Result<Row> {
    let (sealed, hash, verdict, problem) =
        sqlx::query_as::<
            _,
            (
                Option<String>,
                Option<String>,
                Option<Value>,
                Option<String>,
            ),
        >("SELECT key_sealed, key_hash, verdict, problem FROM license")
        .fetch_one(db)
        .await?;
    let saved = match sealed {
        None => Saved::None,
        Some(sealed) => {
            let key = state.keys().open_string(&key_context(), &sealed);
            trouble::opened("the saved license key", key).map_or(Saved::Lost, Saved::Key)
        }
    };
    Ok(Row {
        saved,
        hash,
        verdict: verdict.map(serde_json::from_value).transpose()?,
        problem,
    })
}

/// What a key and the last answer about it are worth now.
fn describe(row: &Row, now: i64) -> License {
    let mut license = License {
        state: LicenseState::Invalid,
        tier: None,
        licensee: None,
        issued_at: None,
        expires_at: None,
        note: String::new(),
        license_id: None,
        billing_model: None,
        masked_key: None,
        tags: Vec::new(),
        checked_at: None,
        problem: row.problem.clone(),
    };
    if let Saved::Key(key) = &row.saved {
        license.masked_key = Some(mask(key));
    }
    if let Some(verdict) = &row.verdict {
        license.license_id = verdict.license_id.clone();
        license.billing_model = verdict.billing_model.clone();
        license.tags = verdict.tags.clone();
        license.checked_at = Some(verdict.checked_at);
    }
    let (state, note) = match (&row.saved, &row.verdict) {
        (Saved::None, _) => (LicenseState::Unlicensed, FREE),
        (Saved::Lost, _) => (LicenseState::Invalid, LOST),
        (Saved::Key(key), _) if !is_key(key) => (LicenseState::Invalid, UNSUPPORTED),
        (Saved::Key(_), None) => (LicenseState::Invalid, WAITING),
        (Saved::Key(_), Some(verdict)) => {
            let ended = verdict.expires_at.is_some_and(|at| at <= now);
            if !ended && verdict.valid_until <= now {
                (LicenseState::Invalid, STALE)
            } else {
                license.tier = verdict.tier.clone();
                license.licensee = verdict.licensee.clone();
                license.issued_at = verdict.issued_at;
                license.expires_at = verdict.expires_at;
                if ended {
                    (LicenseState::Expired, EXPIRED)
                } else {
                    (verdict.state, verdict.note.as_str())
                }
            }
        }
    };
    license.state = state;
    license.note = note.into();
    license
}

/// The license as an owner sees it. It doesn't check who asks.
pub(crate) async fn status(state: &State, db: &mut PgConnection, now: i64) -> Result<License> {
    let row = load(state, db).await?;
    let mut license = describe(&row, now);
    let seats = row.verdict.map(|verdict| verdict.seats);
    if license.state == LicenseState::Active
        && license.billing_model.is_none()
        && let Some(seats) = seats
    {
        // It reads one row more than there are seats, and not every member.
        let crowded: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM members OFFSET $1 LIMIT 1)")
                .bind(seats)
                .fetch_one(db)
                .await?;
        if crowded {
            license.state = LicenseState::Invalid;
            license.note = CROWDED.into();
        }
    }
    Ok(license)
}

/// The UTC month of a time, such as `2026-12`.
fn month(ms: i64) -> String {
    // Howard Hinnant's `civil_from_days`. Its years begin in March.
    let days = ms.div_euclid(24 * 60 * 60 * 1000) + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}")
}

/// Counts a member as active in this month, once. Call it when someone signs
/// in, shows presence or sends a message, in the same transaction.
///
/// It does nothing for bots, for people who aren't members, and without a
/// license that is billed by activity. It writes one row for each person and
/// month, and otherwise only looks at three. It waits for nobody else, and no
/// stored value makes it fail. An outage of the licensing server doesn't stop
/// it before the paid term ends.
pub(crate) async fn record(db: &mut PgConnection, user: &Id, now: i64) -> Result<()> {
    sqlx::query(
        "INSERT INTO license_activity (license_id, month, user_id, at)
         SELECT l.verdict->>'licenseId', $2, m.user_id, $3
         FROM license l JOIN members m ON m.user_id = $1 AND m.bot_grants IS NULL
         WHERE l.verdict->>'state' = 'active' AND l.verdict->>'billingModel' = $4
         AND l.verdict->>'licenseId' IS NOT NULL AND l.verdict->'expiresAt' > to_jsonb($3::bigint)
         AND NOT EXISTS (SELECT 1 FROM license_activity a
            WHERE a.license_id = l.verdict->>'licenseId' AND a.month = $2
            AND a.user_id = m.user_id)
         ON CONFLICT DO NOTHING",
    )
    .bind(user.as_str())
    .bind(month(now))
    .bind(now)
    .bind(BILLED)
    .execute(db)
    .await?;
    Ok(())
}

/// Whoever sends a message is active, also without a request in between.
struct Senders;
impl MessageHook for Senders {
    async fn on(ctx: &mut Ctx, what: &Happening<'_>) -> Result<()> {
        // The server writes a line about a pin, and nobody sent that.
        if let Happening::Posted(message) = what
            && message.system.is_none()
        {
            let now = ctx.now;
            record(ctx.db(), &message.author, now).await?;
        }
        Ok(())
    }
}

/// [`record`] for a request that must go on whatever happens here. Never use
/// it inside a transaction, which a failed statement would end.
pub(crate) async fn seen(db: &mut PgConnection, user: &Id, now: i64) {
    if let Err(e) = record(db, user, now).await {
        drop(e.into_failure());
    }
}

/// An owner saves a key. The answer about it follows by itself.
async fn set_key(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<SetKey>,
) -> Result<Json<License>> {
    let mut ctx = Ctx::begin(&state, Some(caller.clone())).await?;
    let now = ctx.now;
    caller.again(ctx.db(), now, true).await?;
    access::require_owner(ctx.db(), &caller.user, now).await?;
    identity::confirmed(&mut ctx).await?;
    let key = wire.key.trim();
    if !is_key(key) {
        return Err(Error::invalid("Paste an AULORA2 subscription license key."));
    }
    let sealed = state
        .keys()
        .seal_string(&key_context(), key)
        .map_err(anyhow::Error::from)?;
    // One owner after the other. Otherwise the second statement below could put this key
    // beside the answer about another one.
    sqlx::query("SELECT 1 FROM license FOR UPDATE")
        .execute(ctx.db())
        .await?;
    // The same key again keeps its answer, so a repeated request does no harm.
    let changed = sqlx::query(
        "UPDATE license SET key_sealed = $1, key_hash = $2, verdict = NULL, attempted_at = NULL,
            problem = NULL WHERE key_hash IS DISTINCT FROM $2",
    )
    .bind(&sealed)
    .bind(hash(key))
    .execute(ctx.db())
    .await?;
    if changed.rows_affected() > 0 {
        access::audit(&mut ctx, "instance.license.set", None, json!({})).await?;
        administration::changed(&mut ctx, "license");
    } else {
        // Sealed again, in case the old copy can't be opened any more.
        sqlx::query("UPDATE license SET key_sealed = $1")
            .bind(&sealed)
            .execute(ctx.db())
            .await?;
    }
    ctx.enqueue(&refresh::Now {}, Some("key"), now).await?;
    let license = status(&state, ctx.db(), now).await?;
    ctx.commit().await?;
    Ok(Json(license))
}

impl Handle for RemoveKey {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::require_owner(ctx.db(), &user, now).await?;
        identity::confirmed(ctx).await?;
        let changed = sqlx::query(
            "UPDATE license SET key_sealed = NULL, key_hash = NULL, verdict = NULL,
                attempted_at = NULL, problem = NULL WHERE key_hash IS NOT NULL",
        )
        .execute(ctx.db())
        .await?;
        if changed.rows_affected() == 0 {
            return Ok(());
        }
        administration::changed(ctx, "license");
        access::audit(ctx, "instance.license.clear", None, json!({})).await
    }
}

/// Asks the licensing server while the owner waits.
async fn verify(
    Shared(state): Shared<State>,
    caller: Caller,
    from: Address,
) -> Result<Json<Verified>> {
    let now = state.now();
    {
        let mut db = state.pool().acquire().await?;
        access::require_owner(&mut db, &caller.user, now).await?;
        limit::take(&mut db, now, &format!("license:{}", from.as_str()), 10, 5).await?;
    }
    let Some(asked) = refresh::ask(&state).await? else {
        return Ok(Json(Verified {
            verified: false,
            error: None,
        }));
    };
    let mut ctx = Ctx::begin(&state, Some(caller)).await?;
    refresh::save(&mut ctx, &asked).await?;
    ctx.commit().await?;
    Ok(Json(match asked.verdict {
        Ok(verdict) => Verified {
            verified: verdict.state == LicenseState::Active,
            error: None,
        },
        Err(problem) => Verified {
            verified: false,
            error: Some(problem.into()),
        },
    }))
}

impl Answer for GetLicense {
    async fn run(self, view: &mut View) -> Result<License> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        access::require_owner(view.db(), &user, now).await?;
        status(&state, view.db(), now).await
    }
}

pub fn module() -> Module {
    let module = Module::new()
        .migration(
            1510,
            "licensing",
            include_str!("../../migrations/1510_licensing.sql"),
        )
        .migration(
            1511,
            "turns of the monthly reports",
            include_str!("../../migrations/1511_report_turns.sql"),
        )
        .sealed("license", "key_sealed", KEY, "''")
        .sealed(
            "license_report_keys",
            "sealed",
            scope::LICENSE_REPORT_KEY,
            "license_id",
        )
        .kept("license")
        .query::<GetLicense>()
        .query::<aulora_api::licensing::GetUsage>()
        .command::<RemoveKey>()
        .job::<refresh::Refresh>()
        .job::<refresh::Now>()
        .job::<report::Report>()
        .message_hook::<Senders>()
        .routes(
            Router::new()
                .route(path::KEY, post(set_key))
                .route(path::VERIFY, post(verify)),
        );
    import::importers(module)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;
    const HOUR: i64 = 60 * 60 * 1000;

    fn key() -> String {
        format!("AULORA2_{}", "a".repeat(43))
    }

    fn row(saved: Saved, verdict: Option<Verdict>) -> Row {
        Row {
            saved,
            hash: None,
            verdict,
            problem: None,
        }
    }

    fn active() -> Verdict {
        Verdict {
            state: LicenseState::Active,
            license_id: None,
            billing_model: None,
            tier: Some("commercial".into()),
            licensee: Some("Acme".into()),
            issued_at: Some(NOW - 1000),
            expires_at: Some(NOW + 24 * HOUR),
            checked_at: NOW,
            valid_until: NOW + HOUR,
            note: "Verified".into(),
            tags: vec![],
            seats: 10,
        }
    }

    #[test]
    fn a_key_is_worth_what_the_last_answer_says_and_only_for_a_while() {
        let state = |saved, verdict, now| {
            let license = describe(&row(saved, verdict), now);
            (license.state, license.note)
        };
        let saved = || Saved::Key(key());
        let is = |expected: LicenseState, note: &str| (expected, note.to_owned());
        assert_eq!(
            state(Saved::None, None, NOW),
            is(LicenseState::Unlicensed, FREE)
        );
        let old = Saved::Key("AULORA1.CO.0.0.ACME.ABCD".into());
        assert_eq!(
            state(old, None, NOW),
            is(LicenseState::Invalid, UNSUPPORTED)
        );
        assert_eq!(
            state(saved(), None, NOW),
            is(LicenseState::Invalid, WAITING)
        );
        let good = Some(active());
        assert_eq!(
            state(saved(), good.clone(), NOW),
            is(LicenseState::Active, "Verified")
        );
        assert_eq!(
            state(saved(), good.clone(), NOW + HOUR),
            is(LicenseState::Invalid, STALE)
        );
        assert_eq!(
            state(saved(), good.clone(), NOW + 24 * HOUR),
            is(LicenseState::Expired, EXPIRED)
        );
        assert_eq!(
            state(Saved::Lost, good, NOW),
            is(LicenseState::Invalid, LOST)
        );
    }

    #[test]
    fn an_answer_that_ended_names_nobody() {
        let stale = describe(&row(Saved::Key(key()), Some(active())), NOW + HOUR);
        assert_eq!((stale.licensee, stale.expires_at), (None, None));
        assert_eq!(stale.checked_at, Some(NOW));
        let ended = describe(&row(Saved::Key(key()), Some(active())), NOW + 24 * HOUR);
        assert_eq!(ended.licensee.as_deref(), Some("Acme"));
    }

    #[test]
    fn keys() {
        assert!(is_key(&key()));
        for bad in [
            "",
            "AULORA2_",
            &format!("{}a", key()),
            &key()[1..],
            &format!("AULORA2_{}!", "a".repeat(42)),
            &format!("AULORA2_{}", "é".repeat(43)),
        ] {
            assert!(!is_key(bad), "{bad}");
        }
        assert_eq!(mask(&key()), "AULORA2_…aaaa");
        assert_eq!(mask("short"), "…");
        assert_eq!(hash(&key()).len(), 64);
    }

    #[test]
    fn a_record_of_1x_can_be_read() {
        let old = json!({
            "keyHash": "hash", "state": "invalid", "tier": null, "licensee": null,
            "issuedAt": null, "expiresAt": null, "checkedAt": 1, "validUntil": 2,
            "note": "x", "tags": [], "seats": 0,
        });
        let verdict: Verdict = serde_json::from_value(old).unwrap();
        assert_eq!(verdict.state, LicenseState::Invalid);
        assert_eq!((verdict.license_id, verdict.billing_model), (None, None));
    }

    #[test]
    fn months_begin_at_midnight_in_utc() {
        for (ms, expected) in [
            (0, "1970-01"),
            (-1, "1969-12"),
            (951_782_400_000, "2000-02"), // 29 February
            (951_868_800_000, "2000-03"),
            (1_793_491_199_999, "2026-10"),
            (1_793_491_200_000, "2026-11"),
            (NOW, "2027-01"),
            (4_107_542_400_000, "2100-03"), // 2100 has no 29 February
        ] {
            assert_eq!(month(ms), expected, "{ms}");
        }
    }
}
