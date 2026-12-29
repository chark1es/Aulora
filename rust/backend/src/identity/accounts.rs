//! Accounts, and which provider identities may sign in to them.
use super::{
    sessions::{self, Which},
    settings, setup,
};
use crate::{
    Answer, Ctx, Error, Handle, Result, View,
    access::{self, Way},
    mail::{self, Letter},
    stored_id,
};
use aulora_api::{
    Id, SessionOver,
    identity::{GetMe, Me, Removed, Unlink},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

const MAX_NAME: usize = 80;

/// Someone as a provider describes them. Checked before it gets here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Identity {
    pub provider: String,
    pub issuer: String,
    pub subject: String,
    pub email: Option<String>,
    /// The provider says that this person controls the address.
    pub email_verified: bool,
    pub name: Option<String>,
    pub groups: Vec<String>,
}

pub(super) struct NewAccount<'a> {
    pub email: &'a str,
    /// False only for the first owner, who proves the setup token instead.
    pub verified: bool,
    pub name: &'a str,
    pub password_hash: Option<&'a str>,
    pub identity: Option<&'a Identity>,
}

pub(super) fn name(raw: &str) -> Result<String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(Error::invalid(format!(
            "Enter a name of up to {MAX_NAME} characters."
        )));
    }
    Ok(name)
}

/// Changes the name that others see. A bot has no account and no name here.
pub(crate) async fn rename(ctx: &mut Ctx, user: &Id, raw: &str) -> Result<()> {
    let name = name(raw)?;
    let done = sqlx::query("UPDATE accounts SET name = $2 WHERE user_id = $1")
        .bind(user.as_str())
        .bind(name)
        .execute(ctx.db())
        .await?;
    match done.rows_affected() {
        0 => Err(Error::not_found()),
        _ => Ok(()),
    }
}

/// One sign-up or link at a time for each address.
pub(super) async fn lock_email(ctx: &mut Ctx, email: &str) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 101))")
        .bind(email)
        .execute(ctx.db())
        .await?;
    Ok(())
}

pub(super) async fn by_email(db: &mut PgConnection, email: &str) -> Result<Option<Id>> {
    sqlx::query_scalar::<_, String>("SELECT user_id FROM accounts WHERE email = $1")
        .bind(email)
        .fetch_optional(db)
        .await?
        .map(stored_id)
        .transpose()
}

async fn by_identity(db: &mut PgConnection, identity: &Identity) -> Result<Option<Id>> {
    // Whoever removes this identity waits until the sign-in with it has its session, and
    // can end that. Or this waits, and doesn't find it any more.
    sqlx::query_scalar::<_, String>(
        "SELECT user_id FROM logins WHERE issuer = $1 AND subject = $2 FOR SHARE",
    )
    .bind(&identity.issuer)
    .bind(&identity.subject)
    .fetch_optional(db)
    .await?
    .map(stored_id)
    .transpose()
}

/// Every way in that this account has: its address, and its accounts at providers.
pub(crate) async fn ways_in(db: &mut PgConnection, user: &Id) -> Result<Vec<Way>> {
    let email: Option<String> = sqlx::query_scalar("SELECT email FROM accounts WHERE user_id = $1")
        .bind(user.as_str())
        .fetch_optional(&mut *db)
        .await?;
    let logins: Vec<(String, String)> =
        sqlx::query_as("SELECT issuer, subject FROM logins WHERE user_id = $1")
            .bind(user.as_str())
            .fetch_all(db)
            .await?;
    let mut ways: Vec<Way> = email.iter().map(|email| Way::address(email)).collect();
    ways.extend(identities(&logins));
    Ok(ways)
}

fn identities(logins: &[(String, String)]) -> impl Iterator<Item = Way> {
    logins
        .iter()
        .map(|(issuer, subject)| Way::identity(issuer, subject))
}

/// Creates an account. The caller holds [`lock_email`] and found the address free. Not for
/// somebody who was banned with this address and has deleted that account.
pub(super) async fn create(ctx: &mut Ctx, new: NewAccount<'_>) -> Result<Id> {
    access::refuse_banned(ctx, None, &[Way::address(new.email)]).await?;
    let (now, user) = (ctx.now, ctx.new_id());
    let verified_at = new.verified.then_some(now);
    sqlx::query("INSERT INTO users (id, created_at) VALUES ($1, $2)")
        .bind(user.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
    sqlx::query(
        "INSERT INTO accounts (user_id, email, email_verified_at, name, password_hash, created_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(user.as_str())
    .bind(new.email)
    .bind(verified_at)
    .bind(new.name)
    .bind(new.password_hash)
    .bind(now)
    .execute(ctx.db())
    .await?;
    if let Some(identity) = new.identity {
        link(ctx, &user, identity).await?;
    }
    let groups = new
        .identity
        .map(|identity| identity.groups.as_slice())
        .unwrap_or_default();
    access::account_created(ctx, &user, new.email, new.verified, groups).await?;
    Ok(user)
}

async fn link(ctx: &mut Ctx, user: &Id, identity: &Identity) -> Result<()> {
    let way = Way::identity(&identity.issuer, &identity.subject);
    access::refuse_banned(ctx, Some(user), &[way]).await?;
    let now = ctx.now;
    sqlx::query(
        "INSERT INTO logins (issuer, subject, provider, user_id, created_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&identity.issuer)
    .bind(&identity.subject)
    .bind(&identity.provider)
    .bind(user.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(())
}

pub(super) enum Resolved {
    User(Id, Option<Removed>),
    /// Nobody proved that this person owns the address. Ask for a mailed code.
    Unproven(String),
}

/// Finds or makes the account for an identity.
///
/// A known identity always reaches its own account, whatever its address says
/// now. A new one joins the account with the same address only if the address
/// is proven, by the provider or by a mailed code (`proven`).
pub(super) async fn resolve(ctx: &mut Ctx, identity: &Identity, proven: bool) -> Result<Resolved> {
    if let Some(user) = by_identity(ctx.db(), identity).await? {
        return Ok(Resolved::User(user, None));
    }
    let Some(email) = &identity.email else {
        return Err(Error::invalid(
            "The provider didn't share an email address. Allow it and try again.",
        ));
    };
    if !proven && !identity.email_verified {
        return Ok(Resolved::Unproven(email.clone()));
    }
    lock_email(ctx, email).await?;
    // The same person may have finished in another window meanwhile.
    if let Some(user) = by_identity(ctx.db(), identity).await? {
        return Ok(Resolved::User(user, None));
    }
    if let Some(user) = by_email(ctx.db(), email).await? {
        let removed = claim_address(ctx, &user, email).await?;
        link(ctx, &user, identity).await?;
        let letter = linked_letter(ctx, email, removed.as_ref()).await?;
        mail::notify(ctx, &letter).await?;
        return Ok(Resolved::User(user, removed));
    }
    setup::require_complete(ctx.db()).await?;
    let now = ctx.now;
    access::may_register(ctx.db(), email, now).await?;
    let name = identity
        .name
        .as_deref()
        .and_then(|raw| name(raw).ok())
        .unwrap_or_else(|| local_part(email));
    let new = NewAccount {
        email,
        verified: true,
        name: &name,
        password_hash: None,
        identity: Some(identity),
    };
    Ok(Resolved::User(create(ctx, new).await?, None))
}

fn local_part(email: &str) -> String {
    let local = email.split('@').next().unwrap_or(email);
    local.chars().take(MAX_NAME).collect()
}

/// Tells the owner of the address what a provider sign-in changed.
async fn linked_letter(ctx: &mut Ctx, email: &str, removed: Option<&Removed>) -> Result<Letter> {
    let mut text = "Your account can now be opened with another sign-in provider that uses this \
                    address."
        .to_owned();
    if let Some(removed) = removed {
        let state = ctx.state.clone();
        let local = settings::load(&state, ctx.db()).await?.local();
        text.push_str("\n\n");
        text.push_str(&removed_text(removed, local));
    }
    text.push_str("\n\nIf that wasn't you, tell the owner of the server.");
    Ok(Letter::new(
        email,
        "Your Aulora account has a new way to sign in",
        &text,
    ))
}

/// What went, why, and how to get it back.
pub(super) fn removed_text(removed: &Removed, local: bool) -> String {
    let mut gone = vec![];
    if removed.password {
        gone.push("the old password".to_owned());
    }
    if !removed.providers.is_empty() {
        gone.push(format!(
            "the connection to {}",
            removed.providers.join(" and ")
        ));
    }
    if removed.sessions > 0 {
        gone.push("every device that was signed in".to_owned());
    }
    let mut text = format!(
        "This was the first proof that the address is yours. To keep out anyone who may have used \
         it before you, we removed {}. Your messages and files are still there.",
        gone.join(", ")
    );
    if removed.password && local {
        text.push_str(
            "\n\nTo use a password again, set a new one in your account settings, or choose \
             \"Forgot password\" when you sign in.",
        );
    }
    if !removed.providers.is_empty() {
        text.push_str("\n\nYou can connect the provider again in your account settings.");
    }
    text
}

/// Someone outside the account proved that its address is theirs. If nobody
/// had before, whoever made the account may not be them, so every way in that
/// was set up without that proof goes. A second factor stays, and still asks.
///
/// Someone who is signed in uses [`connect`] or a mailed code instead. They
/// show both the account and the address, so nothing goes.
///
/// The caller holds [`lock_email`].
pub(super) async fn claim_address(
    ctx: &mut Ctx,
    user: &Id,
    email: &str,
) -> Result<Option<Removed>> {
    let (verified, password): (Option<i64>, bool) = sqlx::query_as(
        "SELECT email_verified_at, password_hash IS NOT NULL FROM accounts
         WHERE user_id = $1 FOR UPDATE",
    )
    .bind(user.as_str())
    .fetch_one(ctx.db())
    .await?;
    if verified.is_some() {
        return Ok(None);
    }
    sqlx::query("UPDATE accounts SET password_hash = NULL WHERE user_id = $1")
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
    // Without the lock for policy, because this holds the account already.
    let ways = ways_in(ctx.db(), user).await?;
    access::keep_out(ctx, user, &ways).await?;
    let mut providers: Vec<String> =
        sqlx::query_scalar("DELETE FROM logins WHERE user_id = $1 RETURNING provider")
            .bind(user.as_str())
            .fetch_all(ctx.db())
            .await?;
    providers.sort();
    providers.dedup();
    let over = Some(SessionOver::PasswordChanged);
    let sessions = sessions::end_replaced(ctx, user, Which::All, over).await?;
    verified_now(ctx, user, email).await?;
    let removed = Removed {
        password,
        providers,
        sessions,
    };
    if removed == Removed::default() {
        return Ok(None);
    }
    let metadata = serde_json::to_value(&removed)?;
    access::audit(ctx, "account.claim", Some(user), metadata).await?;
    Ok(Some(removed))
}

/// Connects a provider to the account of someone who is signed in and just
/// confirmed it. Nothing is removed. As in 1.x, the address must be the same.
pub(super) async fn connect(ctx: &mut Ctx, identity: &Identity) -> Result<()> {
    let (caller, now) = (ctx.caller()?.clone(), ctx.now);
    let user = &caller.user;
    let own: Option<String> = sqlx::query_scalar("SELECT email FROM accounts WHERE user_id = $1")
        .bind(user.as_str())
        .fetch_optional(ctx.db())
        .await?;
    let own = own.ok_or_else(Error::sign_in)?;
    lock_email(ctx, &own).await?;
    // Only now. The owner of the address may just have ended this session, and
    // then it must not leave a new way in behind.
    caller.again(ctx.db(), now, true).await?;
    sessions::confirmed(ctx).await?;
    match by_identity(ctx.db(), identity).await? {
        Some(linked) if linked == *user => return Ok(()),
        Some(_) => {
            return Err(Error::conflict(
                "That sign-in already belongs to another account.",
            ));
        }
        None => {}
    }
    if identity.email.as_deref() != Some(own.as_str()) {
        return Err(Error::conflict(
            "That sign-in uses another email address than your account.",
        ));
    }
    link(ctx, user, identity).await?;
    if identity.email_verified {
        verified_now(ctx, user, &own).await?;
    }
    let letter = linked_letter(ctx, &own, None).await?;
    mail::notify(ctx, &letter).await
}

/// Notes that the address is proven, here and for invites and allowlists.
pub(super) async fn verified_now(ctx: &mut Ctx, user: &Id, email: &str) -> Result<()> {
    let now = ctx.now;
    let changed = sqlx::query(
        "UPDATE accounts SET email_verified_at = $3
         WHERE user_id = $1 AND email = $2 AND email_verified_at IS NULL",
    )
    .bind(user.as_str())
    .bind(email)
    .bind(now)
    .execute(ctx.db())
    .await?;
    if changed.rows_affected() == 1 {
        access::email_changed(ctx, user, email, true).await?;
    }
    Ok(())
}

impl Handle for Unlink {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        sessions::confirmed(ctx).await?;
        let (user, state) = (ctx.user()?, ctx.state.clone());
        // Before the account's row, as when an account is deleted.
        access::change(ctx.db()).await?;
        // The lock makes two of these take turns, so that both can't go.
        let password: Option<String> =
            sqlx::query_scalar("SELECT password_hash FROM accounts WHERE user_id = $1 FOR UPDATE")
                .bind(user.as_str())
                .fetch_optional(ctx.db())
                .await?
                .ok_or_else(Error::sign_in)?;
        let settings = settings::load(&state, ctx.db()).await?;
        let linked: Vec<String> =
            sqlx::query_scalar("SELECT provider FROM logins WHERE user_id = $1")
                .bind(user.as_str())
                .fetch_all(ctx.db())
                .await?;
        if !linked.contains(&self.provider) {
            return Err(Error::not_found());
        }
        let other = linked
            .iter()
            .any(|id| *id != self.provider && settings.provider(id).is_some());
        if !other && !(password.is_some() && settings.local()) {
            return Err(Error::conflict(
                "That's your last way to sign in. Set a password or connect another provider \
                 first.",
            ));
        }
        // Whoever is banned can't take an identity out first, and come back with it.
        let gone: Vec<(String, String)> = sqlx::query_as(
            "DELETE FROM logins WHERE user_id = $1 AND provider = $2 RETURNING issuer, subject",
        )
        .bind(user.as_str())
        .bind(&self.provider)
        .fetch_all(ctx.db())
        .await?;
        let gone: Vec<Way> = identities(&gone).collect();
        access::keep_out(ctx, &user, &gone).await
    }
}

type MeRow = (String, Option<i64>, String, bool);

impl Answer for GetMe {
    async fn run(self, view: &mut View) -> Result<Me> {
        let (user, state) = (view.caller.user.clone(), view.state.clone());
        let row = sqlx::query_as::<_, MeRow>(
            "SELECT email, email_verified_at, name, password_hash IS NOT NULL
             FROM accounts WHERE user_id = $1",
        )
        .bind(user.as_str())
        .fetch_optional(view.db())
        .await?;
        let (email, verified_at, name, has_password) = row.ok_or_else(Error::sign_in)?;
        let providers: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT provider FROM logins WHERE user_id = $1 ORDER BY provider",
        )
        .bind(user.as_str())
        .fetch_all(view.db())
        .await?;
        let backup: Option<String> = sqlx::query_scalar(
            "SELECT backup_codes FROM factors WHERE account = $1 AND state = 'verified'",
        )
        .bind(user.as_str())
        .fetch_optional(view.db())
        .await?;
        let backup_codes_left = backup
            .map(|sealed| state.keys().open_backup_codes(user.as_str(), &sealed))
            .transpose()
            .map_err(anyhow::Error::from)?
            .map_or(0, |codes| codes.remaining());
        let factor = super::factor::state(view.db(), &user).await?.protects();
        Ok(Me {
            user,
            email,
            email_verified: verified_at.is_some(),
            name,
            has_password,
            providers,
            factor,
            backup_codes_left,
        })
    }
}
