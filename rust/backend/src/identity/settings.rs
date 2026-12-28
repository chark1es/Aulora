//! How people may sign in: the environment, with an owner's values on top.
use super::{Private, sessions::confirmed};
use crate::{Answer, Caller, Ctx, Error, Result, State, View, access, limit, outbound::https_url};
use aulora_api::{
    Code,
    identity::{
        ChangeSettings, GetSignInSettings, Methods, Probe, Provider, Setting, SignInSettings,
        Source, Switch,
    },
};
use aulora_crypto::{Context, scope};
use axum::{Json, extract::State as Shared};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::BTreeMap;

pub(super) const MIN_PASSWORD: usize = 8;
const MAX_VALUE: usize = 8192;
const LOCAL: &str = "local";
const GROUP_ROLES: &str = "OIDC_GROUP_ROLE_MAP";
const LOCAL_SIGNUP: &str = "AUTH_LOCAL_SIGNUP";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Url,
    Boolean,
    Number(usize, usize),
    List,
    GroupRoles,
}

struct Variable {
    key: &'static str,
    kind: Kind,
    secret: bool,
}

const fn text(key: &'static str) -> Variable {
    kind(key, Kind::Text)
}
const fn kind(key: &'static str, kind: Kind) -> Variable {
    Variable {
        key,
        kind,
        secret: false,
    }
}
const fn hidden(key: &'static str) -> Variable {
    Variable {
        key,
        kind: Kind::Text,
        secret: true,
    }
}

static CATALOG: [Variable; 21] = [
    text("GITHUB_CLIENT_ID"),
    hidden("GITHUB_CLIENT_SECRET"),
    text("GOOGLE_CLIENT_ID"),
    hidden("GOOGLE_CLIENT_SECRET"),
    text("MICROSOFT_CLIENT_ID"),
    hidden("MICROSOFT_CLIENT_SECRET"),
    text("MICROSOFT_TENANT_ID"),
    text("APPLE_CLIENT_ID"),
    hidden("APPLE_CLIENT_SECRET"),
    text("OIDC_DISPLAY_NAME"),
    kind("OIDC_ISSUER", Kind::Url),
    kind("OIDC_DISCOVERY_URL", Kind::Url),
    text("OIDC_CLIENT_ID"),
    hidden("OIDC_CLIENT_SECRET"),
    kind("OIDC_SCOPES", Kind::List),
    kind("OIDC_TRUST_EMAIL", Kind::Boolean),
    text("OIDC_GROUP_CLAIM"),
    kind(GROUP_ROLES, Kind::GroupRoles),
    kind("AUTH_LOCAL_ENABLED", Kind::Boolean),
    kind(LOCAL_SIGNUP, Kind::Boolean),
    kind("AUTH_MIN_PASSWORD_LENGTH", Kind::Number(1, 128)),
];

/// Values that only make sense together. Once an owner sets one of them, the
/// environment's others no longer count, so a secret never meets a foreign ID.
static TOGETHER: [&[&str]; 5] = [
    &["GITHUB_CLIENT_ID", "GITHUB_CLIENT_SECRET"],
    &["GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET"],
    &["MICROSOFT_CLIENT_ID", "MICROSOFT_CLIENT_SECRET"],
    &["APPLE_CLIENT_ID", "APPLE_CLIENT_SECRET"],
    &[
        "OIDC_ISSUER",
        "OIDC_DISCOVERY_URL",
        "OIDC_CLIENT_ID",
        "OIDC_CLIENT_SECRET",
    ],
];

static PROVIDERS: [(&str, &str); 5] = [
    ("github", "GitHub"),
    ("google", "Google"),
    ("microsoft", "Microsoft"),
    ("apple", "Apple"),
    ("oidc", "SSO"),
];

/// Everything needed to talk to one provider. Never printed.
pub(super) struct ProviderConfig {
    pub id: &'static str,
    pub name: String,
    /// The first half of a login's key.
    pub issuer: String,
    /// GitHub has none.
    pub discovery: Option<String>,
    pub client_id: String,
    pub client_secret: String,
    pub scopes: String,
    /// The operator vouches for the provider's addresses.
    pub trust_email: bool,
    pub group_claim: Option<String>,
}

pub(super) struct Settings {
    values: BTreeMap<&'static str, String>,
    switches: BTreeMap<String, bool>,
}

fn context(key: &str) -> Context {
    Context::new(scope::ENV_OVERRIDE).record(key)
}

async fn overrides(
    state: &State,
    db: &mut PgConnection,
) -> Result<BTreeMap<String, (Option<String>, i64)>> {
    let rows: Vec<(String, String, i64)> =
        sqlx::query_as("SELECT key, sealed, updated_at FROM setting_overrides")
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(key, sealed, at)| {
            let opened = state.keys().open_string(&context(&key), &sealed);
            if let Err(e) = &opened {
                eprintln!("the saved setting {key} can't be opened: {e}");
            }
            (key, (opened.ok(), at))
        })
        .collect())
}

/// Reads the settings that are in force. A saved value that can't be opened is
/// left out, so that a lost key doesn't also lock everyone out. Registration
/// stays closed then, because the lost value may have closed it.
pub(super) async fn load(state: &State, db: &mut PgConnection) -> Result<Settings> {
    let saved = overrides(state, db).await?;
    let mut values = BTreeMap::new();
    for variable in &CATALOG {
        let key = variable.key;
        let value = match saved.get(key) {
            Some((Some(value), _)) => Some(value.as_str()),
            Some((None, _)) if key == LOCAL_SIGNUP => Some("false"),
            _ => {
                let replaced = TOGETHER
                    .iter()
                    .filter(|group| group.contains(&key))
                    .any(|group| group.iter().any(|other| saved.contains_key(*other)));
                state.env().get(key).filter(|_| !replaced)
            }
        };
        if let Some(value) = value {
            values.insert(key, value.to_owned());
        }
    }
    let switches: Vec<(String, bool)> =
        sqlx::query_as("SELECT method, enabled FROM sign_in_methods")
            .fetch_all(db)
            .await?;
    Ok(Settings {
        values,
        switches: switches.into_iter().collect(),
    })
}

impl Settings {
    fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    fn on(&self, method: &str) -> bool {
        self.switches.get(method).copied().unwrap_or(true)
    }

    /// Someone asked for no passwords, here or in the environment.
    fn local_unwanted(&self) -> bool {
        match self.switches.get(LOCAL) {
            Some(enabled) => !enabled,
            None => self.get("AUTH_LOCAL_ENABLED") == Some("false"),
        }
    }

    /// Whether passwords work. They always do while nothing else would.
    pub(super) fn local(&self) -> bool {
        !self.local_unwanted() || self.providers().next().is_none()
    }

    pub(super) fn register(&self) -> bool {
        self.get(LOCAL_SIGNUP) != Some("false")
    }

    pub(super) fn min_password(&self) -> usize {
        self.get("AUTH_MIN_PASSWORD_LENGTH")
            .and_then(|length| length.parse().ok())
            .map_or(MIN_PASSWORD, |length: usize| length.clamp(1, 128))
    }

    fn offered(&self) -> Methods {
        Methods {
            local: self.local(),
            register: self.local() && self.register(),
            min_password_length: self.min_password(),
            providers: self
                .providers()
                .map(|config| Provider {
                    id: config.id.into(),
                    name: config.name,
                })
                .collect(),
        }
    }

    fn providers(&self) -> impl Iterator<Item = ProviderConfig> {
        PROVIDERS
            .iter()
            .filter_map(move |(id, _)| self.provider(id))
    }

    /// A provider that is fully configured and switched on.
    pub(super) fn provider(&self, id: &str) -> Option<ProviderConfig> {
        let (id, name) = *PROVIDERS.iter().find(|(known, _)| *known == id)?;
        if !self.on(id) {
            return None;
        }
        let prefix = id.to_uppercase();
        let own = |name: &str| self.get(&format!("{prefix}_{name}")).map(str::to_owned);
        let config = |issuer: &str, discovery: Option<&str>, scopes: &str| {
            Some(ProviderConfig {
                id,
                name: name.into(),
                issuer: issuer.into(),
                discovery: discovery.map(str::to_owned),
                client_id: own("CLIENT_ID")?,
                client_secret: own("CLIENT_SECRET")?,
                scopes: scopes.into(),
                trust_email: false,
                group_claim: None,
            })
        };
        match id {
            "github" => config("https://github.com", None, "read:user user:email"),
            "google" => config(
                "https://accounts.google.com",
                Some("https://accounts.google.com/.well-known/openid-configuration"),
                "openid email profile",
            ),
            "microsoft" => {
                let tenant = own("TENANT_ID").unwrap_or_else(|| "common".into());
                let discovery = format!(
                    "https://login.microsoftonline.com/{tenant}/v2.0/.well-known/openid-configuration"
                );
                config(
                    "https://login.microsoftonline.com",
                    Some(&discovery),
                    "openid email profile",
                )
            }
            "apple" => config(
                "https://appleid.apple.com",
                Some("https://appleid.apple.com/.well-known/openid-configuration"),
                "openid email name",
            ),
            _ => {
                let scopes = own("SCOPES").unwrap_or_else(|| "openid profile email".into());
                let scopes = scopes.replace(',', " ");
                let found = config(&own("ISSUER")?, Some(&own("DISCOVERY_URL")?), &scopes)?;
                Some(ProviderConfig {
                    name: own("DISPLAY_NAME").unwrap_or(found.name),
                    trust_email: own("TRUST_EMAIL").as_deref() == Some("true"),
                    group_claim: own("GROUP_CLAIM"),
                    ..found
                })
            }
        }
    }
}

pub(super) fn local_off() -> Error {
    Error::new(Code::Denied, "This server doesn't use passwords.")
}

/// Which roles an identity provider's groups give, from `OIDC_GROUP_ROLE_MAP`.
/// A map that can't be read gives none.
pub(crate) async fn group_role_map(ctx: &mut Ctx) -> Result<BTreeMap<String, Vec<String>>> {
    let state = ctx.state.clone();
    let settings = load(&state, ctx.db()).await?;
    Ok(settings
        .get(GROUP_ROLES)
        .and_then(parse_group_roles)
        .unwrap_or_default())
}

/// One role name or a list of them for each group.
fn parse_group_roles(text: &str) -> Option<BTreeMap<String, Vec<String>>> {
    let map: BTreeMap<String, Value> = serde_json::from_str(text).ok()?;
    let mut roles = BTreeMap::new();
    for (group, value) in map {
        let names = match value {
            Value::String(name) => vec![name],
            Value::Array(names) => names
                .into_iter()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect(),
            _ => return None,
        };
        let names: Vec<String> = names
            .iter()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .collect();
        if names.is_empty() {
            return None;
        }
        roles.insert(group, names);
    }
    Some(roles)
}

fn normalized(variable: &Variable, raw: &str) -> Result<String> {
    let value = raw.trim();
    let bad = |message: String| Err(Error::invalid(format!("{}: {message}", variable.key)));
    if value.is_empty() || value.len() > MAX_VALUE || value.chars().any(char::is_control) {
        return bad(format!("enter a value of up to {MAX_VALUE} characters."));
    }
    match variable.kind {
        Kind::Text => Ok(value.into()),
        Kind::Url => match https_url(value) {
            Some(_) => Ok(value.into()),
            None => bad("enter an https address.".into()),
        },
        Kind::Boolean => match value.to_lowercase().as_str() {
            known @ ("true" | "false") => Ok(known.into()),
            _ => bad("enter true or false.".into()),
        },
        Kind::Number(min, max) => match value.parse::<usize>() {
            Ok(number) if (min..=max).contains(&number) => Ok(number.to_string()),
            _ => bad(format!("enter a number from {min} to {max}.")),
        },
        Kind::List => {
            let items: Vec<_> = value
                .split([',', ' '])
                .filter(|item| !item.is_empty())
                .collect();
            Ok(items.join(" "))
        }
        Kind::GroupRoles => match parse_group_roles(value) {
            Some(_) => Ok(value.into()),
            None => bad("enter a JSON object from group to role names.".into()),
        },
    }
}

fn locked(state: &State) -> bool {
    state.env().get("AULORA_ALLOW_UI_ENV_OVERRIDES") == Some("false")
}

fn known(key: &str) -> Result<&'static Variable> {
    CATALOG
        .iter()
        .find(|variable| variable.key == key)
        .ok_or_else(|| Error::invalid("That setting can't be changed here."))
}

/// Whether an owner can save a value for this variable.
pub(crate) fn can_be_saved(key: &str) -> bool {
    known(key).is_ok()
}

/// What people can sign in with now: whether passwords work, and the issuer of
/// each provider. An import from 1.x compares it with the old server.
pub(crate) async fn offered(
    state: &State,
    db: &mut PgConnection,
) -> Result<(bool, BTreeMap<&'static str, String>)> {
    let settings = load(state, db).await?;
    let providers = settings.providers().map(|p| (p.id, p.issuer)).collect();
    Ok((settings.local(), providers))
}

/// Applies an owner's changes together. Refused if nobody could sign in then.
pub(super) async fn change(
    Shared(state): Shared<State>,
    caller: Caller,
    Json(wire): Json<ChangeSettings>,
) -> Result<Json<()>> {
    let mut ctx = Ctx::begin(&state, Some(caller.clone())).await?;
    let now = ctx.now;
    caller.again(ctx.db(), now, true).await?;
    access::require_owner(ctx.db(), &caller.user, now).await?;
    confirmed(&mut ctx).await?;
    if locked(&state) && !(wire.set.is_empty() && wire.clear.is_empty()) {
        return Err(Error::new(
            Code::Denied,
            "The deployment doesn't allow changing these settings here.",
        ));
    }
    // Two changes take turns. Each alone could leave one way in, and both none.
    sqlx::query("SELECT 1 FROM setup FOR UPDATE")
        .execute(ctx.db())
        .await?;
    for key in &wire.clear {
        sqlx::query("DELETE FROM setting_overrides WHERE key = $1")
            .bind(known(key)?.key)
            .execute(ctx.db())
            .await?;
    }
    for (key, raw) in &wire.set {
        let variable = known(key)?;
        let sealed = state
            .keys()
            .seal_string(&context(key), &normalized(variable, raw)?)
            .map_err(anyhow::Error::from)?;
        sqlx::query(
            "INSERT INTO setting_overrides (key, sealed, updated_at, updated_by)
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
    for Switch { method, enabled } in &wire.switches {
        if method != LOCAL && !PROVIDERS.iter().any(|(id, _)| id == method) {
            return Err(Error::invalid("That sign-in method doesn't exist."));
        }
        sqlx::query(
            "INSERT INTO sign_in_methods VALUES ($1, $2)
             ON CONFLICT (method) DO UPDATE SET enabled = excluded.enabled",
        )
        .bind(method)
        .bind(enabled)
        .execute(ctx.db())
        .await?;
    }
    let after = load(&state, ctx.db()).await?;
    if after.local_unwanted() && after.providers().next().is_none() {
        return Err(Error::conflict(
            "Nobody could sign in then. Keep passwords on, or set up and switch on a provider \
             first.",
        ));
    }
    log(&mut ctx, &wire).await?;
    ctx.commit().await?;
    Ok(Json(()))
}

/// Names what an owner changed. The values stay out of the log.
async fn log(ctx: &mut Ctx, wire: &ChangeSettings) -> Result<()> {
    if !wire.set.is_empty() {
        let keys: Vec<&String> = wire.set.iter().map(|(key, _)| key).collect();
        access::audit(ctx, "instance.env.override", None, json!({"keys": keys})).await?;
    }
    if !wire.clear.is_empty() {
        let keys = json!({"keys": wire.clear});
        access::audit(ctx, "instance.env.reset", None, keys).await?;
    }
    if !wire.switches.is_empty() {
        let methods: Vec<&String> = wire.switches.iter().map(|switch| &switch.method).collect();
        let methods = json!({"methods": methods});
        access::audit(ctx, "instance.authProviders.update", None, methods).await?;
    }
    Ok(())
}

/// Asks a provider for its description, to find mistakes before people do.
pub(super) async fn probe(
    Shared(state): Shared<State>,
    caller: Caller,
    Json(wire): Json<Probe>,
) -> Result<Json<()>> {
    let now = state.now();
    let config = {
        let mut db = state.pool().acquire().await?;
        access::require_owner(&mut db, &caller.user, now).await?;
        limit::take(&mut db, now, &format!("probe:{}", caller.user), 10, 5).await?;
        load(&state, &mut db).await?.provider(&wire.provider)
    };
    let config = config.ok_or_else(|| {
        Error::conflict("That provider isn't fully configured, or it's switched off.")
    })?;
    if config.discovery.is_some() {
        state
            .providers()
            .fresh_metadata(&state, &config)
            .await
            .map_err(|problem| Error::conflict(problem.explain()))?;
    }
    Ok(Json(()))
}

/// What the sign-in screen offers.
pub(super) async fn methods(Shared(state): Shared<State>) -> Result<Private<Json<Methods>>> {
    let mut db = state.pool().acquire().await?;
    Ok(Private(Json(load(&state, &mut db).await?.offered())))
}

/// The same, with the providers as 1.x clients describe them. Everything in it
/// is what 1.x published too. The secrets stay here.
pub(crate) async fn for_legacy(
    state: &State,
    db: &mut PgConnection,
) -> Result<(Methods, Vec<aulora_legacy::Provider>)> {
    let settings = load(state, db).await?;
    let providers = settings
        .providers()
        .map(|config| match config.discovery {
            Some(discovery_url) if config.id == "oidc" => aulora_legacy::Provider::Oidc {
                id: config.id.into(),
                display_name: config.name,
                issuer: config.issuer,
                discovery_url,
                client_id: config.client_id,
                scopes: config.scopes.split_whitespace().map(Into::into).collect(),
            },
            _ => aulora_legacy::Provider::OAuth {
                id: config.id.into(),
                display_name: config.name,
            },
        })
        .collect();
    Ok((settings.offered(), providers))
}

impl Answer for GetSignInSettings {
    async fn run(self, view: &mut View) -> Result<SignInSettings> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        access::require_owner(view.db(), &user, now).await?;
        let saved = overrides(&state, view.db()).await?;
        let switches: Vec<(String, bool)> =
            sqlx::query_as("SELECT method, enabled FROM sign_in_methods ORDER BY method")
                .fetch_all(view.db())
                .await?;
        let settings = CATALOG
            .iter()
            .map(|variable| {
                let row = saved.get(variable.key);
                let source = match (row, state.env().get(variable.key)) {
                    (Some(_), _) => Source::Owner,
                    (None, Some(_)) => Source::Environment,
                    (None, None) => Source::Unset,
                };
                Setting {
                    key: variable.key.into(),
                    source,
                    value: row
                        .and_then(|(value, _)| value.clone())
                        .filter(|_| !variable.secret),
                    secret: variable.secret,
                    updated_at: row.map(|(_, at)| *at),
                }
            })
            .collect();
        Ok(SignInSettings {
            locked: locked(&state),
            settings,
            switches: switches
                .into_iter()
                .map(|(method, enabled)| Switch { method, enabled })
                .collect(),
            callbacks: PROVIDERS
                .iter()
                .map(|(id, _)| Provider {
                    id: (*id).into(),
                    name: super::visit::callback_url(&state, id),
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(values: &[(&'static str, &str)], switches: &[(&str, bool)]) -> Settings {
        Settings {
            values: values.iter().map(|(k, v)| (*k, (*v).to_owned())).collect(),
            switches: switches
                .iter()
                .map(|(k, v)| ((*k).to_owned(), *v))
                .collect(),
        }
    }

    #[test]
    fn passwords_stay_while_nothing_else_works() {
        let google = [
            ("GOOGLE_CLIENT_ID", "id"),
            ("GOOGLE_CLIENT_SECRET", "secret"),
            ("AUTH_LOCAL_ENABLED", "false"),
        ];
        assert!(!settings(&google, &[]).local());
        assert!(settings(&google, &[("local", true)]).local());
        // The only provider is switched off or half configured.
        assert!(settings(&google, &[("google", false)]).local());
        assert!(settings(&google[1..], &[]).local());
        assert!(settings(&[], &[("local", false)]).local());
    }

    #[test]
    fn values_are_checked_and_normalized() {
        let check = |key: &str, value: &str| normalized(known(key).unwrap(), value).ok();
        assert_eq!(
            check("OIDC_SCOPES", "openid, email").as_deref(),
            Some("openid email")
        );
        assert_eq!(
            check("AUTH_LOCAL_SIGNUP", "FALSE").as_deref(),
            Some("false")
        );
        assert_eq!(check("AUTH_LOCAL_SIGNUP", "no"), None);
        assert_eq!(check("AUTH_MIN_PASSWORD_LENGTH", "0"), None);
        assert_eq!(
            check("AUTH_MIN_PASSWORD_LENGTH", "12").as_deref(),
            Some("12")
        );
        for bad in [
            "http://idp.example",
            "ftp://x",
            "idp.example",
            "https://169.254.1.1",
        ] {
            assert_eq!(check("OIDC_ISSUER", bad), None, "{bad}");
        }
        assert!(check("OIDC_ISSUER", "https://idp.example/realm").is_some());
        assert!(check(GROUP_ROLES, r#"{"a":"Admin","b":["Mod","Helper"]}"#).is_some());
        for bad in ["[]", "{", r#"{"a":1}"#, r#"{"a":[]}"#] {
            assert_eq!(check(GROUP_ROLES, bad), None, "{bad}");
        }
        assert!(known("BETTER_AUTH_SECRET").is_err());
    }
}
