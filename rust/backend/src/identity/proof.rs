//! Codes by mail that prove an address. The code works only together with the
//! secret that the asking client got, so reading someone's mail aloud, or
//! typing a code into the wrong window, signs nobody else in.
use super::{
    Client, MINUTE_MS,
    accounts::{self, Identity, NewAccount, Resolved},
    digest, email_key, hex, secret, sessions, sign_in,
};
use crate::{
    Caller, Ctx, Error, Result, State, access,
    http::Body,
    limit,
    mail::{self, About, Letter},
    stored_id,
};
use aulora_api::{
    Id,
    identity::{Mailed, Resend, Verify},
};
use axum::{Json, extract::State as Shared, response::Response};
use serde_json::Value;
use sqlx::PgConnection;

const LIFE_MS: i64 = 30 * MINUTE_MS;
const MAX_ATTEMPTS: i32 = 5;
const MAX_SENT: i32 = 3;

/// What happens once the address is proven.
pub(super) enum Purpose<'a> {
    Register {
        name: &'a str,
        password_hash: &'a str,
    },
    Provider(&'a Identity),
    /// An account confirms its own address.
    Own(&'a Id),
}

fn new_code() -> String {
    format!("{:08}", rand::random_range(0..100_000_000u32))
}

const CODE: &str = "email-code";

/// Eight digits are guessed in a second, so a plain digest would hand the code
/// to whoever can read the database. The secret of the client is in it too.
fn digest_code(state: &State, proof: &str, code: &str) -> Result<Vec<u8>> {
    let data = format!("{proof}:{code}");
    let digest = state.keys().fingerprint(CODE, data.as_bytes());
    Ok(digest.map_err(anyhow::Error::from)?.into_bytes())
}

fn is_code(state: &State, proof: &str, code: &str, known: &[u8]) -> Result<bool> {
    let known = std::str::from_utf8(known).map_err(anyhow::Error::from)?;
    let data = format!("{proof}:{code}");
    let same = state.keys().matches(CODE, data.as_bytes(), known);
    Ok(same.map_err(anyhow::Error::from)?)
}

/// `number` counts the codes of this proof.
fn code_letter(email: &str, proof: &[u8], number: i32, code: &str, expires_at: i64) -> Letter {
    Letter::new(
        email,
        "Your Aulora code",
        &format!(
            "Enter this code in Aulora to confirm your address:\n\n{code}\n\n\
             If you didn't ask for it, ignore this mail and don't give the code to anyone."
        ),
    )
    .ending("The code", expires_at)
    .about(About::Code {
        proof: hex(proof),
        number,
    })
}

/// Whether this code still opens anything. It doesn't once there is a newer one, once somebody
/// has used it, or after too many wrong ones.
pub(crate) async fn code_counts(db: &mut PgConnection, proof: &str, number: i32) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM email_proofs
            WHERE id = decode($1, 'hex') AND sent = $2 AND attempts < $3)",
    )
    .bind(proof)
    .bind(number)
    .bind(MAX_ATTEMPTS)
    .fetch_one(db)
    .await?)
}

fn taken_letter(email: &str) -> Letter {
    Letter::new(
        email,
        "You already have an Aulora account",
        "Someone tried to create an account with your address, and it already has one. If that \
         was you, sign in instead, or reset your password if you forgot it.\n\n\
         If it wasn't you, there's nothing to do.",
    )
}

/// Stores what waits for the code and mails it. If someone registers an
/// address that already has an account, the owner of the address gets another
/// mail instead, and the answer to the client looks the same.
pub(super) async fn ask(ctx: &mut Ctx, email: &str, purpose: Purpose<'_>) -> Result<Mailed> {
    let taken = matches!(purpose, Purpose::Register { .. })
        && accounts::by_email(ctx.db(), email).await?.is_some();
    let (proof, code) = (secret(), new_code());
    let (id, code_digest) = (digest(&proof), digest_code(&ctx.state, &proof, &code)?);
    let expires_at = ctx.now + LIFE_MS;
    let (name, password_hash, identity, user) = match purpose {
        Purpose::Register {
            name,
            password_hash,
        } => (Some(name), Some(password_hash), None, None),
        Purpose::Provider(identity) => (None, None, Some(serde_json::to_value(identity)?), None),
        Purpose::Own(user) => (None, None, None, Some(user.as_str())),
    };
    sqlx::query(
        "INSERT INTO email_proofs (id, email, name, password_hash, identity, user_id,
            code_hash, expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(&id)
    .bind(email)
    .bind(name)
    .bind(password_hash)
    .bind(identity)
    .bind(user)
    .bind((!taken).then_some(code_digest))
    .bind(expires_at)
    .execute(ctx.db())
    .await?;
    let letter = if taken {
        taken_letter(email)
    } else {
        code_letter(email, &id, 1, &code, expires_at)
    };
    mail::enqueue(ctx, &letter).await?;
    Ok(Mailed {
        proof,
        email: email.into(),
        expires_at,
    })
}

/// Before a mail goes to an address that someone only typed. It protects the
/// person there from a flood, whoever asks for it.
pub(super) async fn limit_mail(state: &State, db: &mut PgConnection, email: &str) -> Result<()> {
    let key = email_key(state, "mail", email)?;
    limit::take_hourly(db, state.now(), &key, 5, 6).await
}

fn wrong() -> Error {
    Error::invalid("That code is wrong or has expired.")
}

type Row = (
    String,
    Option<String>,
    Option<String>,
    Option<Value>,
    Option<String>,
    Option<Vec<u8>>,
    i32,
);

pub(super) async fn verify(
    client: Client,
    Shared(state): Shared<State>,
    Body(wire): Body<Verify>,
) -> Result<Response> {
    let mut ctx = Ctx::begin(&state, None).await?;
    let (now, id) = (ctx.now, digest(&wire.proof));
    let row = sqlx::query_as::<_, Row>(
        "SELECT email, name, password_hash, identity, user_id, code_hash, attempts
         FROM email_proofs WHERE id = $1 AND expires_at > $2 FOR UPDATE",
    )
    .bind(&id)
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    let (email, name, password_hash, identity, user, code_hash, attempts) =
        row.ok_or_else(wrong)?;
    let right = match code_hash {
        Some(known) => is_code(&state, &wire.proof, wire.code.trim(), &known)?,
        None => false,
    };
    if !right || attempts >= MAX_ATTEMPTS {
        sqlx::query("UPDATE email_proofs SET attempts = attempts + 1 WHERE id = $1")
            .bind(&id)
            .execute(ctx.db())
            .await?;
        ctx.commit().await?;
        return Err(wrong());
    }
    sqlx::query("DELETE FROM email_proofs WHERE id = $1")
        .bind(&id)
        .execute(ctx.db())
        .await?;
    let mut ended = false;
    let sign_in = if let Some(user) = user {
        // This proves the address and nothing else, so it starts no session.
        accounts::verified_now(&mut ctx, &stored_id(user)?, &email).await?;
        None
    } else if let Some(identity) = identity {
        let identity: Identity = serde_json::from_value(identity)?;
        let Resolved::User(user, removed) = accounts::resolve(&mut ctx, &identity, true).await?
        else {
            return Err(anyhow::anyhow!("a proven address counts as unproven").into());
        };
        ended = removed.is_some();
        let sign_in =
            sign_in::proven(&mut ctx, &user, sessions::Proof::Provider, &wire.device).await?;
        Some(sign_in::noting(sign_in, removed))
    } else {
        accounts::lock_email(&mut ctx, &email).await?;
        if accounts::by_email(ctx.db(), &email).await?.is_some() {
            return Err(Error::conflict(
                "This address already has an account. Sign in instead.",
            ));
        }
        access::may_register(ctx.db(), &email, now).await?;
        let new = NewAccount {
            email: &email,
            verified: true,
            name: name.as_deref().unwrap_or(&email),
            password_hash: password_hash.as_deref(),
            identity: None,
        };
        let user = accounts::create(&mut ctx, new).await?;
        Some(sign_in::proven(&mut ctx, &user, sessions::Proof::Password, &wire.device).await?)
    };
    ctx.commit().await?;
    Ok(match sign_in {
        Some(sign_in) if ended => sessions::respond_settled(client, sign_in),
        Some(sign_in) => sessions::respond(client, sign_in),
        None => axum::response::IntoResponse::into_response(Json(())),
    })
}

/// Mails a new code. The old one stops working, and wrong tries still count. After too many of
/// them no code would work, so there is no new one.
pub(super) async fn resend(
    _: Client,
    Shared(state): Shared<State>,
    Body(wire): Body<Resend>,
) -> Result<Json<()>> {
    let mut ctx = Ctx::begin(&state, None).await?;
    let (now, id, code) = (ctx.now, digest(&wire.proof), new_code());
    let row: Option<(String, bool, i64, i32)> = sqlx::query_as(
        "UPDATE email_proofs SET sent = sent + 1,
            code_hash = CASE WHEN code_hash IS NULL THEN NULL ELSE $3 END
         WHERE id = $1 AND expires_at > $2 AND sent < $4 AND attempts < $5
         RETURNING email, code_hash IS NOT NULL, expires_at, sent",
    )
    .bind(&id)
    .bind(now)
    .bind(digest_code(&state, &wire.proof, &code)?)
    .bind(MAX_SENT)
    .bind(MAX_ATTEMPTS)
    .fetch_optional(ctx.db())
    .await?;
    let (email, real, expires_at, number) =
        row.ok_or_else(|| Error::conflict("Start again to get another code."))?;
    // The same work for an address that has an account, so that the time
    // doesn't tell the two apart.
    let letter = if real {
        code_letter(&email, &id, number, &code, expires_at)
    } else {
        taken_letter(&email)
    };
    mail::enqueue(&mut ctx, &letter).await?;
    ctx.commit().await?;
    Ok(Json(()))
}

/// Mails a code to the address of whoever is signed in. Only the newest one works, so that a late
/// letter from before doesn't look like it.
pub(super) async fn verify_own(
    Shared(state): Shared<State>,
    caller: Caller,
) -> Result<super::Private<Json<Mailed>>> {
    let mut ctx = Ctx::begin(&state, Some(caller.clone())).await?;
    let now = ctx.now;
    caller.again(ctx.db(), now, false).await?;
    let email: Option<String> = sqlx::query_scalar(
        "SELECT email FROM accounts WHERE user_id = $1 AND email_verified_at IS NULL",
    )
    .bind(caller.user.as_str())
    .fetch_optional(ctx.db())
    .await?;
    let email = email.ok_or_else(|| Error::conflict("Your address is already confirmed."))?;
    limit_mail(&state, ctx.db(), &email).await?;
    sqlx::query("DELETE FROM email_proofs WHERE user_id = $1")
        .bind(caller.user.as_str())
        .execute(ctx.db())
        .await?;
    let mailed = ask(&mut ctx, &email, Purpose::Own(&caller.user)).await?;
    ctx.commit().await?;
    Ok(super::Private(Json(mailed)))
}
