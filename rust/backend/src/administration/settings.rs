//! Settings that an owner changes while the server runs. A saved value wins
//! over the deployment's, on every server process and from the next request.
use super::changed;
use crate::{
    Answer, Caller, Ctx, Env, Error, Handle, Result, State, View, access, http::Body, identity,
    limit, outbound::https_url, trouble,
};
use aulora_api::{
    Code,
    administration::{
        ChangeOverrides, Environment, GetEnvironment, Place, SetStorage, Storage, Variable as Wire,
    },
    attachments::PART,
    identity::Source,
};
use aulora_crypto::{Context, scope};
use aulora_operator::settings::{SETTINGS, Setting, To};
use axum::{Json, extract::State as Shared};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::{BTreeMap, BTreeSet};

const MAX_VALUE: usize = 8192;
const MAX_CHANGES: usize = 16;
/// What fits into a number of every client.
const MAX_BYTES: i64 = (1 << 53) - 1;
const MIN_UPLOAD: i64 = 1024;
/// A file's parts are counted in 32 bits, and a larger one would keep a backup busy
/// for hours.
const MOST_UPLOAD: i64 = Storage::LARGEST_UPLOAD;
/// 25 MiB, as in 1.x.
const DEFAULT_UPLOAD: i64 = 25 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Url,
    Boolean,
    Number(u32, u32),
    /// `turn:` and `turns:` addresses.
    Relays,
}

/// Which ones are secret is said once, in the operator's list of settings.
pub(super) struct Variable {
    key: &'static str,
    kind: Kind,
}

const fn variable(key: &'static str, kind: Kind) -> Variable {
    Variable { key, kind }
}

/// What may be changed here. Sign-in and mail settings have their own places.
/// Everything else could lock people out or make data unreadable.
static CATALOG: [Variable; 8] = [
    variable("PUSH_RELAY_ENABLED", Kind::Boolean),
    variable("PUSH_RELAY_URL", Kind::Url),
    variable("PUSH_RELAY_TOKEN", Kind::Text),
    variable("AULORA_SERVER_ID", Kind::Text),
    variable("TURN_URLS", Kind::Relays),
    variable("TURN_TTL_SECONDS", Kind::Number(60, 86_400)),
    variable(
        "AULORA_CALL_ALONE_TIMEOUT_SECONDS",
        Kind::Number(60, 86_400),
    ),
    variable("AUTH_RATE_LIMIT_MAX", Kind::Number(1, 100_000)),
];

/// These come from one place, so that the deployment's token never goes to an
/// address that an owner typed.
const RELAY: [&str; 2] = ["PUSH_RELAY_URL", "PUSH_RELAY_TOKEN"];

pub(super) fn context(key: &str) -> Context {
    Context::new(scope::ENV_OVERRIDE).record(key)
}

/// The saved values with their times. One that can't be opened has no value.
type Saved = BTreeMap<&'static str, (Option<String>, i64)>;

async fn saved(state: &State, db: &mut PgConnection) -> Result<Saved> {
    let rows: Vec<(String, String, i64)> =
        sqlx::query_as("SELECT key, sealed, updated_at FROM instance_overrides")
            .fetch_all(db)
            .await?;
    let mut saved = BTreeMap::new();
    for (key, sealed, at) in rows {
        // A key that is no longer in the list has no effect.
        let Ok(variable) = known(&key) else { continue };
        let value = state.keys().open_string(&context(&key), &sealed);
        let value = trouble::opened(&format!("the saved setting {key}"), value);
        saved.insert(variable.key, (value, at));
    }
    Ok(saved)
}

/// The deployment's variables with an owner's values on top. Read it whenever
/// you need a variable that is in the list above, and don't keep it. A value
/// that can't be opened leaves the deployment's in force.
pub(crate) async fn environment(state: &State, db: &mut PgConnection) -> Result<Env> {
    let saved = saved(state, db).await?;
    let mut env = state.env().clone();
    if RELAY.iter().any(|key| saved.contains_key(key)) {
        for key in RELAY {
            env = env.with(key, "");
        }
    }
    for (key, (value, _)) in &saved {
        if let Some(value) = value {
            env = env.with(key, value);
        }
    }
    Ok(env)
}

/// Where to wake phones. The token is never shown or logged.
pub(crate) struct PushRelay {
    /// Without a slash at the end.
    pub url: String,
    pub token: String,
    /// What phones compare to know which server woke them.
    #[allow(dead_code)] // For whoever sends the wakes.
    pub server: String,
}

/// `None` if push is off or not set up. Pass what [`environment`] returned.
pub(crate) fn push_relay(env: &Env, origin: &str) -> Option<PushRelay> {
    if env.get("PUSH_RELAY_ENABLED") == Some("false") {
        return None;
    }
    Some(PushRelay {
        url: env.get("PUSH_RELAY_URL")?.trim_end_matches('/').into(),
        token: env.get("PUSH_RELAY_TOKEN")?.into(),
        server: env.get("AULORA_SERVER_ID").unwrap_or(origin).into(),
    })
}

/// How much can be stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    /// For all files together. 0 means no limit.
    pub quota_bytes: i64,
    pub max_upload_bytes: i64,
}

/// The largest request that the proxy lets through, written as for nginx: `100m`,
/// `2g` or a number of bytes. `None` if nothing is known or 0 lifts the limit.
fn proxy_limit(env: &Env) -> Option<i64> {
    let text = env.get("AULORA_MAX_UPLOAD")?;
    let digits = text.trim_end_matches(['m', 'M', 'g', 'G']);
    let unit = match &text[digits.len()..] {
        "" => 1,
        "m" | "M" => 1 << 20,
        "g" | "G" => 1 << 30,
        _ => return None,
    };
    let bytes = digits.parse::<i64>().ok()?.checked_mul(unit)?;
    (bytes > 0).then_some(bytes)
}

/// The limits in force. Uploads must respect them. They have nothing to do with
/// the proxy's limit for a request, because files arrive in parts.
pub(crate) async fn limits(state: &State, db: &mut PgConnection) -> Result<Limits> {
    let saved = sqlx::query_as::<_, (Option<i64>, Option<i64>)>(
        "SELECT quota_bytes, max_upload_bytes FROM storage_limits",
    )
    .fetch_one(db)
    .await?;
    let deployment = || {
        let bytes = state.env().get("UPLOAD_MAX_BYTES")?.parse::<i64>().ok()?;
        (bytes > 0).then_some(bytes)
    };
    Ok(match saved {
        (Some(quota_bytes), Some(max_upload_bytes)) => Limits {
            quota_bytes,
            max_upload_bytes: max_upload_bytes.min(MOST_UPLOAD),
        },
        _ => Limits {
            quota_bytes: 0,
            max_upload_bytes: deployment().unwrap_or(DEFAULT_UPLOAD).min(MOST_UPLOAD),
        },
    })
}

/// The quota, and nobody else reserves room until this transaction ends. `None`
/// without one, and then nobody waits. A transaction whose snapshot is older than
/// the last reservation fails here and has to start again.
pub(crate) async fn hold_quota(db: &mut PgConnection) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "UPDATE storage_limits SET reservations = reservations + 1 WHERE quota_bytes > 0
         RETURNING quota_bytes",
    )
    .fetch_optional(db)
    .await?)
}

/// What is wrong if the proxy refuses even one part of a file.
pub(crate) fn proxy_refuses_parts(env: &Env) -> Option<String> {
    let most = proxy_limit(env)?;
    let set = env.get("AULORA_MAX_UPLOAD").unwrap_or_default();
    (most.unsigned_abs() < PART).then(|| {
        format!(
            "files arrive in parts of {} MiB, and the proxy refuses them because \
             AULORA_MAX_UPLOAD is {set}. Raise it",
            PART >> 20
        )
    })
}

impl Handle for SetStorage {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now, state) = (ctx.user()?, ctx.now, ctx.state.clone());
        access::require_owner(ctx.db(), &user, now).await?;
        let (quota, upload) = (self.quota_bytes, self.max_upload_bytes);
        if !(0..=MAX_BYTES).contains(&quota) {
            return Err(Error::invalid(
                "The storage quota can't be negative. 0 means no limit.",
            ));
        }
        if !(MIN_UPLOAD..=MOST_UPLOAD).contains(&upload) {
            return Err(Error::invalid(
                "The largest upload must be between 1 KiB and 16 GiB.",
            ));
        }
        if quota > 0 && upload > quota {
            return Err(Error::invalid(
                "The largest upload can't exceed the storage quota.",
            ));
        }
        sqlx::query("SELECT 1 FROM storage_limits FOR UPDATE")
            .execute(ctx.db())
            .await?;
        let before = limits(&state, ctx.db()).await?;
        // Saved even if nothing differs: from now on the deployment's limit
        // has no say.
        sqlx::query("UPDATE storage_limits SET quota_bytes = $1, max_upload_bytes = $2")
            .bind(quota)
            .bind(upload)
            .execute(ctx.db())
            .await?;
        changed(ctx, "storage");
        let details = json!({
            "storageQuotaBytes": {"from": before.quota_bytes, "to": quota},
            "maxUploadBytes": {"from": before.max_upload_bytes, "to": upload},
        });
        access::audit(ctx, "instance.storage.update", None, details).await
    }
}

pub(super) fn known(key: &str) -> Result<&'static Variable> {
    CATALOG
        .iter()
        .find(|variable| variable.key == key)
        .ok_or_else(|| Error::invalid("That setting can't be changed here."))
}

/// The value as it is stored, or what is wrong with it. The message never
/// repeats the value.
pub(super) fn normalized(variable: &Variable, raw: &str) -> Result<String> {
    let value = raw.trim();
    let bad = |message: String| Err(Error::invalid(format!("{}: {message}", variable.key)));
    if value.is_empty() || value.len() > MAX_VALUE || value.chars().any(char::is_control) {
        return bad(format!("enter a value of up to {MAX_VALUE} characters."));
    }
    match variable.kind {
        Kind::Text => Ok(value.into()),
        Kind::Url => match https_url(value) {
            Some(_) => Ok(value.trim_end_matches('/').into()),
            None => bad("enter an https address.".into()),
        },
        Kind::Boolean => match value.to_lowercase().as_str() {
            known @ ("true" | "false") => Ok(known.into()),
            _ => bad("enter true or false.".into()),
        },
        Kind::Number(min, max) => match value.parse::<u32>() {
            Ok(number) if (min..=max).contains(&number) => Ok(number.to_string()),
            _ => bad(format!("enter a number from {min} to {max}.")),
        },
        Kind::Relays => {
            let list: Vec<&str> = value
                .split([',', ' '])
                .filter(|item| !item.is_empty())
                .collect();
            let relay = |item: &&str| {
                let address = item.strip_prefix("turn:").or(item.strip_prefix("turns:"));
                address.is_some_and(|address| !address.is_empty())
            };
            if list.iter().all(relay) && !list.is_empty() {
                Ok(list.join(","))
            } else {
                bad(
                    "enter addresses like turn:team.example.com:3478, with commas between them."
                        .into(),
                )
            }
        }
    }
}

fn locked(state: &State) -> bool {
    state.env().get("AULORA_ALLOW_UI_ENV_OVERRIDES") == Some("false")
}

/// Applies an owner's changes together.
pub(super) async fn change(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<ChangeOverrides>,
) -> Result<Json<()>> {
    let mut ctx = Ctx::begin(&state, Some(caller.clone())).await?;
    let now = ctx.now;
    caller.again(ctx.db(), now, true).await?;
    access::require_owner(ctx.db(), &caller.user, now).await?;
    identity::confirmed(&mut ctx).await?;
    if locked(&state) {
        return Err(Error::new(
            Code::Denied,
            "The deployment doesn't allow changing these settings here.",
        ));
    }
    let keys: Vec<&String> = wire.set.iter().map(|(key, _)| key).collect();
    let all: BTreeSet<&String> = keys.iter().copied().chain(&wire.clear).collect();
    let count = keys.len() + wire.clear.len();
    if count == 0 || count > MAX_CHANGES || all.len() != count {
        return Err(Error::invalid(format!(
            "Change each setting once, and at most {MAX_CHANGES} together."
        )));
    }
    let key = format!("instance.env:{}", caller.user);
    limit::take(ctx.db(), now, &key, 30, 30).await?;
    // Two owners take turns, so that the relay's pair can't be torn apart.
    sqlx::query("SELECT 1 FROM checkup FOR UPDATE")
        .execute(ctx.db())
        .await?;
    let mut cleared = Vec::new();
    for key in &wire.clear {
        let gone = sqlx::query("DELETE FROM instance_overrides WHERE key = $1")
            .bind(known(key)?.key)
            .execute(ctx.db())
            .await?;
        if gone.rows_affected() > 0 {
            cleared.push(key);
        }
    }
    for (key, raw) in &wire.set {
        let variable = known(key)?;
        let sealed = state
            .keys()
            .seal_string(&context(key), &normalized(variable, raw)?)
            .map_err(anyhow::Error::from)?;
        sqlx::query(
            "INSERT INTO instance_overrides (key, sealed, updated_at, updated_by)
             VALUES ($1, $2, $3, $4) ON CONFLICT (key) DO UPDATE SET sealed = excluded.sealed,
                updated_at = excluded.updated_at, updated_by = excluded.updated_by",
        )
        .bind(variable.key)
        .bind(sealed)
        .bind(now)
        .bind(caller.user.as_str())
        .execute(ctx.db())
        .await?;
    }
    let pair: i64 =
        sqlx::query_scalar("SELECT count(*) FROM instance_overrides WHERE key = ANY($1)")
            .bind(&RELAY[..])
            .fetch_one(ctx.db())
            .await?;
    if pair == 1 {
        return Err(Error::invalid(
            "Enter the push relay's address and its token together, or clear both.",
        ));
    }
    // Names only. The values stay out of the log.
    if !keys.is_empty() {
        access::audit(
            &mut ctx,
            "instance.env.override",
            None,
            json!({"keys": keys}),
        )
        .await?;
    }
    if !cleared.is_empty() {
        access::audit(
            &mut ctx,
            "instance.env.reset",
            None,
            json!({"keys": cleared}),
        )
        .await?;
    }
    changed(&mut ctx, "settings");
    ctx.commit().await?;
    Ok(Json(()))
}

fn place(setting: &Setting) -> Place {
    if known(setting.name).is_ok() {
        return Place::Here;
    }
    match (setting.group, setting.name) {
        (_, "AULORA_ALLOW_UI_ENV_OVERRIDES") => Place::Deployment,
        ("Sign-in", _) => Place::SignIn,
        ("Mail", _) => Place::Mail,
        (_, "UPLOAD_MAX_BYTES") => Place::Storage,
        _ => Place::Deployment,
    }
}

impl Answer for GetEnvironment {
    /// Every variable that this server gets, and where its value comes from.
    async fn run(self, view: &mut View) -> Result<Environment> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        access::require_owner(view.db(), &user, now).await?;
        let mut owned = saved(&state, view.db()).await?;
        // Identity shows these values itself.
        let elsewhere: BTreeMap<String, i64> =
            sqlx::query_as::<_, (String, i64)>("SELECT key, updated_at FROM setting_overrides")
                .fetch_all(view.db())
                .await?
                .into_iter()
                .collect();
        let variables = SETTINGS
            .iter()
            .filter(|setting| setting.to.contains(&To::Server))
            .map(|setting| {
                let (value, updated_at) = match owned.remove(setting.name) {
                    Some((value, at)) => (value.filter(|_| !setting.secret), Some(at)),
                    None => (None, elsewhere.get(setting.name).copied()),
                };
                Wire {
                    key: setting.name.into(),
                    group: setting.group.into(),
                    help: setting.help.into(),
                    default: setting.default.into(),
                    secret: setting.secret,
                    place: place(setting),
                    source: match (updated_at, state.env().get(setting.name)) {
                        (Some(_), _) => Source::Owner,
                        (None, Some(_)) => Source::Environment,
                        (None, None) => Source::Unset,
                    },
                    value,
                    updated_at,
                }
            })
            .collect();
        Ok(Environment {
            locked: locked(&state),
            variables,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_checked_and_made_uniform() {
        let of = |key: &str, raw: &str| normalized(known(key).unwrap(), raw).ok();
        for (key, raw, expected) in [
            (
                "PUSH_RELAY_URL",
                " https://push.example/ ",
                "https://push.example",
            ),
            ("PUSH_RELAY_ENABLED", "FALSE", "false"),
            ("TURN_TTL_SECONDS", "0060", "60"),
            (
                "TURN_URLS",
                "turn:a.example:3478?transport=udp, turns:b.example",
                "turn:a.example:3478?transport=udp,turns:b.example",
            ),
        ] {
            assert_eq!(of(key, raw).as_deref(), Some(expected), "{key}");
        }
        for (key, raw) in [
            ("PUSH_RELAY_URL", "http://push.example"),
            ("PUSH_RELAY_URL", "https://169.254.169.254"),
            ("PUSH_RELAY_ENABLED", "yes"),
            ("TURN_TTL_SECONDS", "59"),
            ("TURN_TTL_SECONDS", "86401"),
            ("TURN_TTL_SECONDS", "-60"),
            ("TURN_URLS", "stun:a.example"),
            ("TURN_URLS", "turn:"),
            ("TURN_URLS", ","),
            ("AUTH_RATE_LIMIT_MAX", "0"),
            ("AULORA_SERVER_ID", "  "),
            ("AULORA_SERVER_ID", "a\nb"),
            ("PUSH_RELAY_TOKEN", "x".repeat(MAX_VALUE + 1).as_str()),
        ] {
            assert_eq!(of(key, raw), None, "{key}: {raw}");
        }
    }

    #[test]
    fn nothing_that_could_lock_people_out_can_be_changed() {
        for key in [
            "AULORA_SITE_URL",
            "AULORA_ENCRYPTION_KEY",
            "DATABASE_URL",
            "AULORA_LICENSE_SERVER_URL",
            "AULORA_ALLOW_UI_ENV_OVERRIDES",
            "TURN_SECRET",
            "NOBODY_KNOWS_THIS",
        ] {
            assert!(known(key).is_err(), "{key}");
        }
    }

    #[test]
    fn every_variable_here_is_a_listed_setting_of_the_server() {
        for variable in &CATALOG {
            let setting = aulora_operator::settings::find(variable.key).unwrap();
            assert!(setting.to.contains(&To::Server), "{}", variable.key);
        }
    }

    #[test]
    fn the_proxy_has_to_let_one_part_through() {
        let of = |text: &str| proxy_refuses_parts(&Env::new([("AULORA_MAX_UPLOAD", text)]));
        assert!(of("3m").unwrap().contains("AULORA_MAX_UPLOAD is 3m"));
        for enough in ["4m", "100m", "2g", "0", ""] {
            assert_eq!(of(enough), None, "{enough}");
        }
    }

    #[test]
    fn the_proxys_limit_is_read_as_nginx_reads_it() {
        let of = |text: &str| proxy_limit(&Env::new([("AULORA_MAX_UPLOAD", text)]));
        assert_eq!(of("100m"), Some(104_857_600));
        assert_eq!(of("2G"), Some(2_147_483_648));
        assert_eq!(of("4096"), Some(4096));
        for none in ["", "0", "0m", "m", "10k", "10mm", "99999999999g"] {
            assert_eq!(of(none), None, "{none}");
        }
    }

    #[test]
    fn push_needs_an_address_and_a_token() {
        let env = Env::new([("PUSH_RELAY_URL", "https://push.example/")]);
        assert!(push_relay(&env, "https://team.example").is_none());
        let env = env.with("PUSH_RELAY_TOKEN", "synthetic");
        let relay = push_relay(&env, "https://team.example").unwrap();
        assert_eq!(relay.url, "https://push.example");
        assert_eq!(relay.server, "https://team.example");
        let named = push_relay(&env.with("AULORA_SERVER_ID", "team"), "x").unwrap();
        assert_eq!(named.server, "team");
        assert!(push_relay(&env.with("PUSH_RELAY_ENABLED", "false"), "x").is_none());
    }
}
