//! Self-service password reset by mail.
use super::{
    Client, MINUTE_MS, accounts, digest, hex, limited_from, password,
    proof::limit_mail,
    secret,
    sessions::{self, Which},
    settings,
};
use crate::{
    Address, Ctx, Error, Job, Result, Run, State,
    http::Body,
    mail::{self, About, Letter},
    stored_id,
};
use aulora_api::{
    SessionOver,
    identity::{Forgot, Removed, Reset},
};
use axum::{Json, extract::State as Shared};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

const LIFE_MS: i64 = 60 * MINUTE_MS;

/// Whether this link still opens anything. It doesn't once it was used, or once the password was
/// changed in another way.
pub(crate) async fn reset_counts(db: &mut PgConnection, token: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM password_resets WHERE token_hash = decode($1, 'hex'))",
    )
    .bind(token)
    .fetch_one(db)
    .await?)
}

/// The request only queues this job. Whether the address has an account comes
/// out later, where nobody can time it.
#[derive(Serialize, Deserialize)]
pub(super) struct Forgotten {
    email: String,
}

impl Job for Forgotten {
    const KIND: &'static str = "identity.forgotten";
    const LANE: crate::Lane = crate::Lane::Letters;

    async fn run(self, run: &Run) -> Result<()> {
        let mut ctx = run.begin().await?;
        if let Some(user) = accounts::by_email(ctx.db(), &self.email).await? {
            let (token, expires_at) = (secret(), ctx.now + LIFE_MS);
            let hash = digest(&token);
            sqlx::query(
                "INSERT INTO password_resets (token_hash, user_id, expires_at)
                 VALUES ($1, $2, $3)",
            )
            .bind(&hash)
            .bind(user.as_str())
            .bind(expires_at)
            .execute(ctx.db())
            .await?;
            // In the fragment, which browsers don't send to any server.
            let link = format!("{}/reset#token={token}", run.state.settings().origin);
            let letter = Letter::new(
                &self.email,
                "Reset your Aulora password",
                &format!(
                    "Use this link to choose a new password:\n\n{link}\n\n\
                     It works once, and signs you out everywhere. A second factor stays \
                     on.\n\nIf you didn't ask for it, ignore this mail."
                ),
            )
            .ending("The link", expires_at)
            .about(About::Reset(hex(&hash)));
            mail::enqueue(&mut ctx, &letter).await?;
        }
        ctx.commit().await
    }
}

pub(super) async fn forgot(
    _: Client,
    address: Address,
    Shared(state): Shared<State>,
    Body(wire): Body<Forgot>,
) -> Result<Json<()>> {
    let email = mail::address(&wire.email)?;
    {
        let mut db = state.pool().acquire().await?;
        if !settings::load(&state, &mut db).await?.local() {
            return Err(settings::local_off());
        }
        mail::configured(&state, &mut db).await?;
    }
    limited_from(&state, "reset", &address, 10, 2).await?;
    {
        let mut db = state.pool().acquire().await?;
        limit_mail(&state, &mut db, &email).await?;
    }
    let mut ctx = Ctx::begin(&state, None).await?;
    let now = ctx.now;
    ctx.enqueue(&Forgotten { email }, None, now).await?;
    ctx.commit().await?;
    Ok(Json(()))
}

/// Sets the new password and ends every session. It never touches the second
/// factor, and it doesn't sign anyone in, so the factor is asked next.
pub(super) async fn finish(
    _: Client,
    address: Address,
    Shared(state): Shared<State>,
    Body(wire): Body<Reset>,
) -> Result<Json<Option<Removed>>> {
    limited_from(&state, "reset", &address, 10, 2).await?;
    let gone = || Error::invalid("This link was already used or has expired. Ask for a new one.");
    let token = digest(&wire.token);
    {
        let mut db = state.pool().acquire().await?;
        let settings = settings::load(&state, &mut db).await?;
        if !settings.local() {
            return Err(settings::local_off());
        }
        // A look before the expensive part. The delete below decides.
        sqlx::query("SELECT 1 FROM password_resets WHERE token_hash = $1 AND expires_at > $2")
            .bind(&token)
            .bind(state.now())
            .fetch_optional(&mut *db)
            .await?
            .ok_or_else(gone)?;
        // A password that is too short doesn't use up the link.
        password::acceptable(&wire.password, settings.min_password())?;
    }
    let hash = password::hash(wire.password).await?;
    let mut ctx = Ctx::begin(&state, None).await?;
    let now = ctx.now;
    let user: Option<String> = sqlx::query_scalar(
        "DELETE FROM password_resets WHERE token_hash = $1 AND expires_at > $2 RETURNING user_id",
    )
    .bind(&token)
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    let user = stored_id(user.ok_or_else(gone)?)?;
    let email: Option<String> = sqlx::query_scalar("SELECT email FROM accounts WHERE user_id = $1")
        .bind(user.as_str())
        .fetch_optional(ctx.db())
        .await?;
    let email = email.ok_or_else(gone)?;
    // The link reached them, so the address is theirs. Providers that someone
    // connected before that go, as with a sign-in from outside. The password
    // and the sessions go in any case, so only providers are news.
    accounts::lock_email(&mut ctx, &email).await?;
    let removed = accounts::claim_address(&mut ctx, &user, &email)
        .await?
        .filter(|removed| !removed.providers.is_empty())
        .map(|removed| Removed {
            providers: removed.providers,
            ..Removed::default()
        });
    sqlx::query("UPDATE accounts SET password_hash = $2 WHERE user_id = $1")
        .bind(user.as_str())
        .bind(hash)
        .execute(ctx.db())
        .await?;
    let over = Some(SessionOver::PasswordChanged);
    sessions::end_replaced(&mut ctx, &user, Which::All, over).await?;
    let mut letter = password::changed_letter(&email);
    if let Some(removed) = &removed {
        letter.text.push_str("\n\n");
        letter.text.push_str(&accounts::removed_text(removed, true));
    }
    mail::notify(&mut ctx, &letter).await?;
    ctx.commit().await?;
    tokio::time::sleep(crate::SETTLE).await;
    Ok(Json(removed))
}
