//! Accounts, passwords, providers, second factors and how people sign in.
use super::{
    Ms, Whole, check,
    target::{Check, Import, Old, Reference, Target, USER},
};
use crate::{Error, Module, Result, State, identity, mail};
use aulora_crypto::{Context, LegacyFactor, Purpose, scope};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const FEATURE: &str = "identity";
const ACCOUNT: &str = "_components/betterAuth/account";
const TWO_FACTOR: &str = "_components/betterAuth/twoFactor";
const PASSWORD: &str = "credential";

pub(super) fn importers(module: Module) -> Module {
    module
        .import::<Users>()
        .import::<Bots>()
        .import::<Accounts>()
        .import::<Factors>()
        .import::<Setup>()
        .import::<Methods>()
        .import::<Overrides>()
        .import::<Mail>()
        .import_check::<SignIn>()
}

/// 1.x only ever read the oldest row of a table that has one.
pub(crate) fn oldest<T>(to: &mut Target, mut rows: Vec<Old<T>>) -> Option<Old<T>> {
    rows.sort_by_key(|row| row.created_at);
    let mut rows = rows.into_iter();
    let first = rows.next();
    for row in rows {
        to.leave(&row.id, "1.x only used the oldest row");
    }
    first
}

struct Users;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserRow {
    name: String,
    email: String,
    #[serde(default)]
    email_verified: bool,
    created_at: Ms,
}

impl UserRow {
    fn email(&self) -> String {
        self.email.trim().to_lowercase()
    }
    /// 1.x kept no time, only that the address was verified.
    fn verified_at(&self) -> Option<i64> {
        self.email_verified.then_some(self.created_at.0)
    }
}

impl Import for Users {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = USER;
    type Row = UserRow;

    async fn store(to: &mut Target, rows: Vec<Old<UserRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            // Shared history names this person, whatever happens to the account.
            sqlx::query("INSERT INTO users (id, created_at) VALUES ($1, $2)")
                .bind(&id)
                .bind(row.created_at.0)
                .execute(to.db())
                .await?;
            let taken: Option<String> =
                sqlx::query_scalar("SELECT user_id FROM accounts WHERE email = $1")
                    .bind(row.email())
                    .fetch_optional(to.db())
                    .await?;
            if let Some(other) = taken {
                to.reject(&id, format!("{other} has the same email address"));
                continue;
            }
            sqlx::query(
                "INSERT INTO accounts (user_id, email, email_verified_at, name, created_at)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(&id)
            .bind(row.email())
            .bind(row.verified_at())
            .bind(&row.name)
            .bind(row.created_at.0)
            .execute(to.db())
            .await?;
            // What access goes by for invites and allowed addresses.
            sqlx::query("INSERT INTO addresses VALUES ($1, $2, $3)")
                .bind(&id)
                .bind(row.email())
                .bind(row.email_verified)
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<UserRow>>) -> Result<()> {
        type Stored = (String, String, Option<i64>, String, i64, bool);
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        let mut stored: HashMap<String, _> = sqlx::query_as::<_, Stored>(
            "SELECT a.user_id, a.email, a.email_verified_at, a.name, u.created_at,
                u.disabled_at IS NULL AND d.email = a.email
                    AND d.verified = (a.email_verified_at IS NOT NULL)
             FROM accounts a JOIN users u ON u.id = a.user_id
             JOIN addresses d ON d.user_id = a.user_id WHERE u.id = ANY($1)",
        )
        .bind(ids)
        .fetch_all(to.db())
        .await?
        .into_iter()
        .map(|(id, email, verified, name, at, open)| (id, (email, verified, name, at, open)))
        .collect();
        for Old { id, row, .. } in rows {
            let expected = (
                row.email(),
                row.verified_at(),
                row.name,
                row.created_at.0,
                true,
            );
            if stored.remove(&id) != Some(expected) {
                to.differs(&id, "the account isn't the same");
            }
        }
        Ok(())
    }
}

/// Bots act under an account of their own, which has no way to sign in. What
/// they may do is `access`'s part of this table, and their code is `bots`'s.
struct Bots;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BotRow {
    user_id: String,
    enabled: bool,
    created_at: Ms,
    status_at: Ms,
}

impl BotRow {
    /// A bot that is switched off can't act, like a closed account.
    fn disabled_at(&self) -> Option<i64> {
        (!self.enabled).then_some(self.status_at.0)
    }
}

impl Import for Bots {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "bots";
    type Row = BotRow;

    async fn store(to: &mut Target, rows: Vec<Old<BotRow>>) -> Result<()> {
        for Old { row, .. } in rows {
            sqlx::query("INSERT INTO users (id, created_at, disabled_at) VALUES ($1, $2, $3)")
                .bind(&row.user_id)
                .bind(row.created_at.0)
                .bind(row.disabled_at())
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<BotRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<(i64, Option<i64>)> =
                sqlx::query_as("SELECT created_at, disabled_at FROM users WHERE id = $1")
                    .bind(&row.user_id)
                    .fetch_optional(to.db())
                    .await?;
            if stored != Some((row.created_at.0, row.disabled_at())) {
                to.differs(&id, "the bot's account isn't the same");
            }
        }
        Ok(())
    }
}

/// A password, or an identity at a provider.
struct Accounts;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountRow {
    account_id: String,
    provider_id: String,
    user_id: String,
    password: Option<String>,
    created_at: Ms,
}

/// The first half of a login's key, as [`identity::offered`] has it.
fn issuer(to: &Target, provider: &str) -> Option<String> {
    let known = match provider {
        "github" => "https://github.com",
        "google" => "https://accounts.google.com",
        "microsoft" => "https://login.microsoftonline.com",
        "apple" => "https://appleid.apple.com",
        "oidc" => {
            let old = check::oidc_issuer(to.manifest()).map(str::to_owned);
            return old.or_else(|| to.env().get("OIDC_ISSUER").map(str::to_owned));
        }
        _ => return None,
    };
    Some(known.into())
}

impl Import for Accounts {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = ACCOUNT;
    const REFERENCES: &'static [Reference] = &[Reference::needs("userId", FEATURE, USER)];
    type Row = AccountRow;

    async fn store(to: &mut Target, rows: Vec<Old<AccountRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            if row.provider_id == PASSWORD {
                let Some(hash) = &row.password else {
                    to.leave(&id, "it has no password");
                    continue;
                };
                let done = sqlx::query(
                    "UPDATE accounts SET password_hash = $2
                     WHERE user_id = $1 AND password_hash IS NULL",
                )
                .bind(&row.user_id)
                .bind(hash)
                .execute(to.db())
                .await?;
                if done.rows_affected() == 0 {
                    to.reject(&id, format!("{} has two passwords", row.user_id));
                }
                continue;
            }
            let Some(issuer) = issuer(to, &row.provider_id) else {
                to.reject(&id, "2.0 doesn't have this sign-in method");
                continue;
            };
            let done = sqlx::query(
                "INSERT INTO logins (issuer, subject, provider, user_id, created_at)
                 VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
            )
            .bind(issuer)
            .bind(&row.account_id)
            .bind(&row.provider_id)
            .bind(&row.user_id)
            .bind(row.created_at.0)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.reject(&id, "the same identity at the provider appears twice");
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<AccountRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let same: Option<i32> = if row.provider_id == PASSWORD {
                sqlx::query_scalar(
                    "SELECT 1 FROM accounts WHERE user_id = $1 AND password_hash = $2",
                )
                .bind(&row.user_id)
                .bind(&row.password)
                .fetch_optional(to.db())
                .await?
            } else {
                let issuer = issuer(to, &row.provider_id);
                sqlx::query_scalar(
                    "SELECT 1 FROM logins WHERE user_id = $1 AND issuer = $2 AND subject = $3
                     AND provider = $4 AND created_at = $5",
                )
                .bind(&row.user_id)
                .bind(issuer)
                .bind(&row.account_id)
                .bind(&row.provider_id)
                .bind(row.created_at.0)
                .fetch_optional(to.db())
                .await?
            };
            if same.is_none() {
                to.differs(&id, "the way to sign in isn't the same");
            }
        }
        Ok(())
    }
}

/// Second factors, sealed again under the server's own key.
struct Factors;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FactorRow {
    user_id: String,
    secret: String,
    backup_codes: String,
    verified: Option<bool>,
    failed_verification_count: Option<Whole>,
    locked_until: Option<Ms>,
}

impl FactorRow {
    /// Better Auth counts an old row without the flag as confirmed.
    fn confirmed(&self) -> bool {
        self.verified != Some(false)
    }
    fn failures(&self) -> i64 {
        self.failed_verification_count
            .map_or(0, |count| i64::from(count.0.max(0)))
    }

    /// Both values under the new key. `None` if they can't be opened.
    fn sealed(&self, to: &Target) -> Option<(String, String)> {
        let source = to.source();
        let legacy = LegacyFactor {
            secret: &self.secret,
            backup_codes: &self.backup_codes,
        };
        let secret = source.auth_secret.as_ref()?;
        let sealed = source.keys.convert_factor(secret, &self.user_id, legacy);
        sealed.ok().map(|new| (new.totp_secret, new.backup_codes))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Flag {
    two_factor_enabled: Option<bool>,
}

type StoredFactor = (
    String,
    Option<String>,
    Option<String>,
    i64,
    Option<i64>,
    i64,
);

impl Import for Factors {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = TWO_FACTOR;
    const REFERENCES: &'static [Reference] = &[Reference::needs("userId", FEATURE, USER)];
    type Row = FactorRow;

    async fn store(to: &mut Target, rows: Vec<Old<FactorRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let sealed = row.sealed(to);
            let state = match &sealed {
                Some(_) if row.confirmed() => "verified",
                Some(_) => "pending",
                None => {
                    // The secret was proven before, so 1.x can't open it either.
                    to.noted(&id, "it can't be opened, so an owner must recover it");
                    "recovery_required"
                }
            };
            let (secret, codes) = sealed.unzip();
            let done = sqlx::query(
                "INSERT INTO factors (account, state, totp_secret, backup_codes, failures,
                    locked_until, created_at)
                 VALUES ($1, $2, $3, $4, $5, to_timestamp($6::bigint / 1000.0), $7)
                 ON CONFLICT DO NOTHING",
            )
            .bind(&row.user_id)
            .bind(state)
            .bind(secret)
            .bind(codes)
            .bind(row.failures())
            .bind(row.locked_until.map(|at| at.0))
            .bind(created_at)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.reject(&id, format!("{} has two second factors", row.user_id));
            }
        }
        Ok(())
    }

    /// An account that asks for a second factor and has no confirmed one must
    /// not open without it. Someone has to recover it first.
    async fn finish(to: &mut Target) -> Result<()> {
        let now = to.now();
        for Old { id, row, .. } in to.table::<Flag>(USER).await? {
            if row.two_factor_enabled != Some(true) {
                continue;
            }
            sqlx::query(
                "INSERT INTO factors (account, state, created_at)
                 SELECT user_id, 'recovery_required', $2 FROM accounts WHERE user_id = $1
                 ON CONFLICT (account) DO UPDATE SET state = excluded.state
                 WHERE factors.state = 'pending'",
            )
            .bind(id)
            .bind(now)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<FactorRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let stored: Option<StoredFactor> = sqlx::query_as(
                "SELECT state, totp_secret, backup_codes, failures,
                    (extract(epoch FROM locked_until) * 1000)::bigint, created_at
                 FROM factors WHERE account = $1",
            )
            .bind(&row.user_id)
            .fetch_optional(to.db())
            .await?;
            let Some((state, secret, codes, failures, locked, at)) = stored else {
                to.differs(&id, "the second factor is missing");
                continue;
            };
            let again = row.sealed(to);
            let state_fits = match &*state {
                "verified" => row.confirmed() && again.is_some(),
                "pending" => !row.confirmed() && again.is_some(),
                _ => !row.confirmed() || again.is_none(),
            };
            let (again_secret, again_codes) = again.unzip();
            let same = |purpose: Purpose, one: &Option<String>, two: &Option<String>| {
                let open = |sealed: &Option<String>| {
                    let context = purpose.context(&row.user_id);
                    let sealed = sealed.as_ref()?;
                    to.keys().open_string(&context, sealed).ok()
                };
                open(one) == open(two)
            };
            let fits = state_fits
                && same(Purpose::TotpSecret, &secret, &again_secret)
                && same(Purpose::BackupCodes, &codes, &again_codes)
                && (failures, locked, at)
                    == (row.failures(), row.locked_until.map(|at| at.0), created_at);
            if !fits {
                to.differs(&id, "the second factor isn't the same");
            }
        }
        Ok(())
    }
}

/// The server has an owner, so nobody can claim it again.
struct Setup;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetupRow {
    owner_id: String,
}

impl Import for Setup {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "server";
    // An owner without an account is refused by the database, and not left out:
    // without an owner, anyone with a setup token could claim the server.
    const AFTER: &'static [(&'static str, &'static str)] = &[(FEATURE, USER)];
    type Row = SetupRow;

    async fn store(to: &mut Target, rows: Vec<Old<SetupRow>>) -> Result<()> {
        if let Some(server) = oldest(to, rows) {
            sqlx::query("UPDATE setup SET owner_id = $1, claimed_at = $2")
                .bind(&server.row.owner_id)
                .bind(server.created_at)
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<SetupRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let stored: (Option<String>, Option<i64>) =
                sqlx::query_as("SELECT owner_id, claimed_at FROM setup")
                    .fetch_one(to.db())
                    .await?;
            if stored != (Some(row.owner_id), Some(created_at)) {
                to.differs(&id, "the server has another first owner");
            }
        }
        Ok(())
    }
}

/// The sign-in methods that an owner switched on or off.
struct Methods;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MethodsRow {
    auth_providers: Option<BTreeMap<String, Option<bool>>>,
}

impl MethodsRow {
    fn switches(self) -> impl Iterator<Item = (String, bool)> {
        let all = self.auth_providers.unwrap_or_default();
        all.into_iter()
            .filter_map(|(method, enabled)| Some((method, enabled?)))
    }
}

impl Import for Methods {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "instanceSettings";
    type Row = MethodsRow;

    async fn store(to: &mut Target, rows: Vec<Old<MethodsRow>>) -> Result<()> {
        let Some(settings) = oldest(to, rows) else {
            return Ok(());
        };
        for (method, enabled) in settings.row.switches() {
            sqlx::query("INSERT INTO sign_in_methods VALUES ($1, $2)")
                .bind(method)
                .bind(enabled)
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<MethodsRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Vec<(String, bool)> =
                sqlx::query_as("SELECT method, enabled FROM sign_in_methods")
                    .fetch_all(to.db())
                    .await?;
            let stored: BTreeMap<String, bool> = stored.into_iter().collect();
            let expected: BTreeMap<String, bool> = row.switches().collect();
            if stored != expected {
                to.differs(&id, "the switches for signing in aren't the same");
            }
        }
        Ok(())
    }
}

/// An owner's values for the variables about signing in. `admin` takes the rest.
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
            if !identity::can_be_saved(&row.key) {
                to.pass(&id);
                continue;
            }
            let context = Context::new(scope::ENV_OVERRIDE).record(&*row.key);
            let value = to.keys().open_string(&context, &row.value_ciphertext);
            if !value.is_ok_and(|value| !value.trim().is_empty()) {
                to.leave(
                    &id,
                    "1.x ignored it, because it is empty or can't be opened",
                );
                continue;
            }
            let done = sqlx::query(
                "INSERT INTO setting_overrides (key, sealed, updated_at, updated_by)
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
            let stored: Option<String> =
                sqlx::query_scalar("SELECT sealed FROM setting_overrides WHERE key = $1")
                    .bind(&row.key)
                    .fetch_optional(to.db())
                    .await?;
            if stored != Some(row.value_ciphertext) {
                to.differs(&id, "the saved setting isn't the same");
            }
        }
        Ok(())
    }
}

/// The relay that an owner saved. 2.0 talks to it without a gateway.
struct Mail;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MailRow {
    provider: String,
    from: String,
    resend_api_key_ciphertext: Option<String>,
    smtp_host: Option<String>,
    smtp_port: Option<Whole>,
    smtp_secure: Option<bool>,
    smtp_user: Option<String>,
    smtp_password_ciphertext: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OwnerRow {
    owner_id: String,
}

impl Import for Mail {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "emailSettings";
    const AFTER: &'static [(&'static str, &'static str)] = &[(FEATURE, USER)];
    type Row = MailRow;

    async fn store(to: &mut Target, rows: Vec<Old<MailRow>>) -> Result<()> {
        let Some(Old {
            id,
            created_at,
            row,
        }) = oldest(to, rows)
        else {
            return Ok(());
        };
        let smtp = row.provider == "smtp";
        // 1.x keeps the key when an owner switches mail off.
        if row.provider == "none" || (!smtp && row.resend_api_key_ciphertext.is_none()) {
            let why = if row.provider == "none" {
                "mail was switched off. 2.0 reads the environment instead, and needs a relay"
            } else {
                "the Resend key is in the environment, where 2.0 reads all mail settings then"
            };
            to.leave(&id, why);
            return Ok(());
        }
        let servers = to.table::<OwnerRow>("server").await?;
        let Some(server) = servers.into_iter().min_by_key(|row| row.created_at) else {
            to.reject(&id, "no owner is known for it");
            return Ok(());
        };
        let implicit = row.smtp_secure == Some(true) || !smtp;
        let host = row.smtp_host.unwrap_or_default().trim().to_lowercase();
        sqlx::query(
            "INSERT INTO mail_settings (provider, sender, host, port, tls, username,
                password_sealed, resend_key_sealed, revision, updated_at, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(if smtp { "smtp" } else { "resend" })
        .bind(row.from.trim())
        .bind(host)
        .bind(match row.smtp_port {
            Some(port) if smtp => port.0,
            _ if smtp => 587,
            _ => 443,
        })
        .bind(if implicit { "implicit" } else { "starttls" })
        .bind(row.smtp_user.unwrap_or_default().trim())
        .bind(row.smtp_password_ciphertext)
        .bind(row.resend_api_key_ciphertext)
        .bind(&id)
        .bind(created_at)
        .bind(server.row.owner_id)
        .execute(to.db())
        .await?;
        if smtp && !implicit {
            to.noted(
                &id,
                "the relay must offer STARTTLS now. Send a test mail after the move",
            );
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<MailRow>>) -> Result<()> {
        type Stored = (String, String, Option<String>, Option<String>);
        for Old { id, row, .. } in rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT provider, sender, password_sealed, resend_key_sealed FROM mail_settings
                 WHERE revision = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let expected = (
                row.provider,
                row.from.trim().to_owned(),
                row.smtp_password_ciphertext,
                row.resend_api_key_ciphertext,
            );
            if stored != Some(expected) {
                to.differs(&id, "the mail settings aren't the same");
            }
        }
        Ok(())
    }
}

/// Everyone's ways to sign in, before and after.
struct SignIn;

#[derive(Default)]
struct Before {
    password: Option<String>,
    providers: BTreeSet<String>,
    /// The switch on the account. Without it 1.x never asked for a code.
    asks: bool,
}

type After = (String, String, Option<String>, Option<String>, Vec<String>);

async fn before(to: &mut Target) -> Result<BTreeMap<String, Before>> {
    let mut people = BTreeMap::new();
    for user in to.table::<Flag>(USER).await? {
        let before = Before {
            asks: user.row.two_factor_enabled == Some(true),
            ..Before::default()
        };
        people.insert(user.id, before);
    }
    let mut accounts = to.table::<AccountRow>(ACCOUNT).await?;
    accounts.sort_by_key(|account| account.created_at);
    for Old { row, .. } in accounts {
        // An orphan opens nothing.
        let Some(person) = people.get_mut(&row.user_id) else {
            continue;
        };
        if row.provider_id != PASSWORD {
            person.providers.insert(row.provider_id);
        } else if person.password.is_none() {
            person.password = row.password;
        }
    }
    Ok(people)
}

/// Whether someone who needed a second factor could now go without.
fn weaker(before: &Before, after: Option<&str>) -> bool {
    before.asks && matches!(after, None | Some("pending"))
}

/// What changes for the second factor as `changes-from-1x.md` says.
fn announced(before: &Before, after: Option<&str>) -> Option<&'static str> {
    match after {
        Some("recovery_required") => {
            Some("must have the second factor recovered by an owner before signing in")
        }
        Some("verified") if !before.asks => {
            Some("is asked for the second factor, which 1.x kept but had switched off")
        }
        Some("verified") if !before.providers.is_empty() => {
            Some("is asked for the second factor after signing in with a provider too")
        }
        _ => None,
    }
}

impl Check for SignIn {
    const FEATURE: &'static str = FEATURE;

    async fn run(state: &State, to: &mut Target) -> Result<String> {
        let mut people = before(to).await?;
        let total = people.len();
        let mut using: BTreeMap<String, usize> = BTreeMap::new();
        let mut only_password = 0;
        let accounts: Vec<After> = sqlx::query_as(
            "SELECT a.user_id, a.email, a.password_hash, f.state,
                ARRAY(SELECT DISTINCT provider FROM logins l WHERE l.user_id = a.user_id)
             FROM accounts a LEFT JOIN factors f ON f.account = a.user_id ORDER BY a.user_id",
        )
        .fetch_all(to.db())
        .await?;
        for (id, email, password, factor, providers) in accounts {
            let Some(before) = people.remove(&id) else {
                to.differs(&id, "the export doesn't have this account");
                continue;
            };
            let who = |what: &str| format!("{email} {what}");
            let providers: BTreeSet<String> = providers.into_iter().collect();
            if password != before.password {
                to.changed(&id, who("doesn't have the same password"));
            }
            if providers != before.providers {
                to.changed(&id, who("can't sign in with the same providers"));
            }
            // The form normalizes what people type, so nothing else would match.
            let usable = mail::address(&email).is_ok_and(|address| address == email);
            if password.is_some() && !usable {
                to.changed(&id, who("has an address that 2.0 doesn't accept"));
            }
            if weaker(&before, factor.as_deref()) {
                to.changed(&id, who("isn't asked for the second factor any more"));
            } else if let Some(what) = announced(&before, factor.as_deref()) {
                to.expected(&id, who(what));
            }
            only_password += usize::from(password.is_some() && providers.is_empty());
            for provider in providers {
                *using.entry(provider).or_default() += 1;
            }
        }
        for id in people.keys() {
            to.changed(id, "their account is missing");
        }
        let (passwords, offered) = identity::offered(state, to.db()).await?;
        let old: Vec<String> = to
            .manifest()
            .identity
            .providers
            .iter()
            .map(|provider| provider.id.clone())
            .collect();
        for (provider, count) in using.iter().filter(|(provider, _)| old.contains(provider)) {
            let expected = issuer(to, provider);
            match offered.get(provider.as_str()) {
                None => to.differs(
                    provider,
                    format!(
                        "{count} people sign in with it, and it isn't set up here. Copy its \
                         variables from the old server"
                    ),
                ),
                Some(issuer) if Some(issuer) != expected.as_ref() => to.differs(
                    provider,
                    format!("its issuer is {issuer} here, and was another on the old server"),
                ),
                Some(_) => {}
            }
        }
        let mut sentence = format!("How {total} people sign in, with their second factors.");
        if !passwords && only_password > 0 {
            sentence.push_str(&format!(
                " Passwords are switched off, and {only_password} people have nothing else."
            ));
        }
        match mail::configured(state, to.db()).await {
            Ok(_) => {}
            Err(Error::Failure(_)) => sentence.push_str(
                " This server can't send mail yet, which password resets and new accounts need.",
            ),
            Err(e) => to.differs(
                "mail",
                format!("the mail settings don't work: {}", e.detail()),
            ),
        }
        Ok(sentence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn less_protection_is_never_announced() {
        let person = |asks| Before {
            asks,
            ..Before::default()
        };
        for after in [None, Some("pending")] {
            assert!(weaker(&person(true), after));
            assert!(!weaker(&person(false), after));
            assert_eq!(announced(&person(true), after), None);
        }
        for (asks, after, told) in [
            (true, "verified", false),
            (false, "verified", true),
            (true, "recovery_required", true),
            (false, "recovery_required", true),
        ] {
            assert!(!weaker(&person(asks), Some(after)));
            let announced = announced(&person(asks), Some(after));
            assert_eq!(announced.is_some(), told, "{after}");
        }
        let linked = Before {
            providers: BTreeSet::from(["github".to_owned()]),
            ..person(true)
        };
        assert!(announced(&linked, Some("verified")).is_some());
    }
}
