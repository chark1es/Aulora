//! Registration, the password, and the step after either that every sign-in
//! shares: the second factor.
use super::{
    Client, MINUTE_MS, Private, accounts, digest, email_key, factor as factors, limited,
    limited_from, password as passwords,
    proof::{self, Purpose},
    secret,
    sessions::{self, Proof},
    settings, setup,
};
use crate::{Address, Ctx, Error, Result, State, access, http::Body, mail, stored_id};
use aulora_api::{
    Code, Id,
    identity::{Answer, Device, Mailed, Password, Register, Removed, SignIn},
};
use axum::{Json, extract::State as Shared, response::Response};

const CHALLENGE_MS: i64 = 10 * MINUTE_MS;
const MAX_ATTEMPTS: i32 = 5;

/// Someone proved the password or a provider identity. This starts the session,
/// or asks for the second factor if the account has one.
pub(super) async fn proven(
    ctx: &mut Ctx,
    user: &Id,
    proof: Proof,
    device: &Device,
) -> Result<SignIn> {
    // Deleting or blocking the account waits for this, or this sees it.
    sqlx::query("SELECT 1 FROM users WHERE id = $1 AND disabled_at IS NULL FOR SHARE")
        .bind(user.as_str())
        .fetch_optional(ctx.db())
        .await?
        .ok_or_else(passwords::wrong)?;
    match factors::state(ctx.db(), user).await? {
        factors::Factor::Absent | factors::Factor::Pending => {
            sessions::start(ctx, user, proof, device).await
        }
        factors::Factor::RecoveryRequired => Err(Error::new(
            Code::Denied,
            "The second factor of this account must be recovered first. Ask an owner of the \
             server.",
        )),
        factors::Factor::Verified => {
            let (challenge, expires_at) = (secret(), ctx.now + CHALLENGE_MS);
            sqlx::query(
                "INSERT INTO factor_challenges (id, user_id, expires_at) VALUES ($1, $2, $3)",
            )
            .bind(digest(&challenge))
            .bind(user.as_str())
            .bind(expires_at)
            .execute(ctx.db())
            .await?;
            Ok(SignIn::Factor {
                challenge,
                expires_at,
                removed: None,
            })
        }
    }
}

/// Tells the client what [`accounts::claim_address`] removed.
pub(super) fn noting(mut sign_in: SignIn, gone: Option<Removed>) -> SignIn {
    if let SignIn::Session { removed, .. } | SignIn::Factor { removed, .. } = &mut sign_in {
        *removed = gone;
    }
    sign_in
}

/// Starts a registration. The account exists only once the mailed code is
/// entered, so nobody can hold an address that isn't theirs.
pub(super) async fn register(
    _: Client,
    address: Address,
    Shared(state): Shared<State>,
    Body(wire): Body<Register>,
) -> Result<Private<Json<Mailed>>> {
    let email = mail::address(&wire.email)?;
    let name = accounts::name(&wire.name)?;
    let now = state.now();
    {
        let mut db = state.pool().acquire().await?;
        setup::require_complete(&mut db).await?;
        let settings = settings::load(&state, &mut db).await?;
        if !settings.local() || !settings.register() {
            return Err(Error::new(
                Code::Denied,
                "This server doesn't take new accounts with a password.",
            ));
        }
        passwords::acceptable(&wire.password, settings.min_password())?;
        // Before anyone looks whether the address has an account, so that the
        // policy answers the same either way.
        access::may_register(&mut db, &email, now).await?;
        mail::configured(&state, &mut db).await?;
    }
    limited_from(&state, "register", &address, 10, 2).await?;
    {
        let mut db = state.pool().acquire().await?;
        proof::limit_mail(&state, &mut db, &email).await?;
    }
    let hash = passwords::hash(wire.password).await?;
    let mut ctx = Ctx::begin(&state, None).await?;
    let purpose = Purpose::Register {
        name: &name,
        password_hash: &hash,
    };
    let mailed = proof::ask(&mut ctx, &email, purpose).await?;
    ctx.commit().await?;
    Ok(Private(Json(mailed)))
}

pub(super) async fn password(
    client: Client,
    address: Address,
    Shared(state): Shared<State>,
    Body(wire): Body<Password>,
) -> Result<Response> {
    // An address that can't exist gets the answer of one that doesn't.
    let email = mail::address(&wire.email).unwrap_or_default();
    // Three limits. The first is for one network, whatever it tries. The second is for one
    // account from there. If it counted everybody's tries, a stranger could lock its owner
    // out with a wrong password every half minute. The third is for one account from
    // everywhere: far above what a person needs, and it leaves whoever has many addresses
    // 30,000 guesses a day, against a password of at least eight characters. With IPv6 the
    // first two also count for the networks around, or one customer of a provider would
    // have enough places to use up the third.
    limited_from(&state, "sign-in", &address, 30, 20).await?;
    let mut tries = vec![];
    for (network, times) in address.networks() {
        let here = email_key(&state, "sign-in", &format!("{email} {network}"))?;
        limited(&state, &here, 10 * times, 2 * times).await?;
        tries.push(here);
    }
    let everywhere = email_key(&state, "sign-in", &email)?;
    limited(&state, &everywhere, 200, 20).await?;
    tries.push(everywhere);
    let found: Option<(String, Option<String>)> = {
        let mut db = state.pool().acquire().await?;
        if !settings::load(&state, &mut db).await?.local() {
            return Err(settings::local_off());
        }
        sqlx::query_as("SELECT user_id, password_hash FROM accounts WHERE email = $1")
            .bind(&email)
            .fetch_optional(&mut *db)
            .await?
    };
    let (user, stored) = found.unzip();
    let stored = stored.flatten();
    let right = passwords::matches(stored.clone(), wire.password.clone()).await?;
    let (true, Some(user), Some(stored)) = (right, user, stored) else {
        return Err(passwords::wrong());
    };
    let user = stored_id(user)?;
    let mut ctx = Ctx::begin(&state, None).await?;
    passwords::unchanged(&mut ctx, &user, Some(&stored)).await?;
    let sign_in = proven(&mut ctx, &user, Proof::Password, &wire.device).await?;
    // Only failures should add up.
    sqlx::query("DELETE FROM rate_limits WHERE key = ANY($1)")
        .bind(&tries)
        .execute(ctx.db())
        .await?;
    ctx.commit().await?;
    passwords::upgrade(&state, &user, &stored, wire.password).await;
    Ok(sessions::respond(client, sign_in))
}

pub(super) async fn factor(
    client: Client,
    Shared(state): Shared<State>,
    Body(wire): Body<Answer>,
) -> Result<Response> {
    let mut ctx = Ctx::begin(&state, None).await?;
    let (now, id) = (ctx.now, digest(&wire.challenge));
    let row: Option<(String, i32)> = sqlx::query_as(
        "SELECT user_id, attempts FROM factor_challenges
         WHERE id = $1 AND expires_at > $2 FOR UPDATE",
    )
    .bind(&id)
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    let ended = || Error::sign_in();
    let (user, attempts) = row.ok_or_else(ended)?;
    let user = stored_id(user)?;
    if attempts >= MAX_ATTEMPTS {
        return Err(ended());
    }
    sqlx::query("SELECT 1 FROM users WHERE id = $1 AND disabled_at IS NULL FOR SHARE")
        .bind(user.as_str())
        .fetch_optional(ctx.db())
        .await?
        .ok_or_else(ended)?;
    if !factors::check(&mut ctx, &user, &wire.code).await? {
        sqlx::query("UPDATE factor_challenges SET attempts = attempts + 1 WHERE id = $1")
            .bind(&id)
            .execute(ctx.db())
            .await?;
        ctx.commit().await?;
        return Err(factors::wrong());
    }
    sqlx::query("DELETE FROM factor_challenges WHERE id = $1")
        .bind(&id)
        .execute(ctx.db())
        .await?;
    let sign_in = sessions::start(&mut ctx, &user, Proof::Factor, &wire.device).await?;
    ctx.commit().await?;
    Ok(sessions::respond(client, sign_in))
}
