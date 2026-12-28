//! The second factor: codes from an authenticator app and ten backup codes.
//!
//! The database refuses to remove or weaken a confirmed factor without a
//! grant, so a password reset can't do it even by mistake. See migration 0110.
use super::{
    MINUTE_MS, Private, limited, secret,
    sessions::{self, Proof, Which, confirmed},
};
use crate::{
    Caller, Ctx, Error, Handle, Result, State, access,
    http::Body,
    mail::{self, Letter},
    new_id, stored_id,
};
use aulora_api::{
    Id,
    identity::{BackupCodes, Enrollment, FactorCode, RecoverFactor},
};
use aulora_crypto::{BackupCodes as Codes, Secret};
use axum::{Json, extract::State as Shared};
use ring::hmac;
use serde_json::json;
use sqlx::PgConnection;
use subtle::ConstantTimeEq;

const STEP_MS: i64 = 30_000;
/// One step early or late, for clocks that aren't exact.
const DRIFT: i64 = 1;
const BACKUP_CODES: usize = 10;
/// After this many wrong codes in a row the factor rests.
const MAX_FAILURES: i64 = 5;
const REST_MS: i64 = 15 * MINUTE_MS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Factor {
    Absent,
    /// Enrolled and never confirmed. It protects nothing yet.
    Pending,
    Verified,
    /// It came from 1.x and can't be read. Nobody gets past it.
    RecoveryRequired,
}

impl Factor {
    pub(super) fn protects(self) -> bool {
        matches!(self, Self::Verified | Self::RecoveryRequired)
    }
}

pub(super) async fn state(db: &mut PgConnection, user: &Id) -> Result<Factor> {
    let state: Option<String> = sqlx::query_scalar("SELECT state FROM factors WHERE account = $1")
        .bind(user.as_str())
        .fetch_optional(db)
        .await?;
    Ok(match state.as_deref() {
        None => Factor::Absent,
        Some("pending") => Factor::Pending,
        Some("verified") => Factor::Verified,
        Some(_) => Factor::RecoveryRequired,
    })
}

pub(super) fn wrong() -> Error {
    Error::invalid("That code is wrong or was already used.")
}

fn sealed(e: impl Into<anyhow::Error>) -> Error {
    Error::Internal(e.into())
}

/// RFC 6238 with SHA-1, six digits and 30 seconds, which every app supports.
/// The key is the stored text itself, as Better Auth did it.
fn code_at(secret: &Secret, step: i64) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret.expose());
    let tag = hmac::sign(&key, &step.to_be_bytes());
    let tag = tag.as_ref();
    let at = usize::from(tag[tag.len() - 1] & 15);
    let word = u32::from_be_bytes([tag[at], tag[at + 1], tag[at + 2], tag[at + 3]]);
    format!("{:06}", (word & 0x7fff_ffff) % 1_000_000)
}

/// The newest step that the code fits and that is later than `used`.
fn matching_step(secret: &Secret, code: &str, now: i64, used: i64) -> Option<i64> {
    let current = now / STEP_MS;
    let mut found = None;
    for step in current - DRIFT..=current + DRIFT {
        let fits = code_at(secret, step).as_bytes().ct_eq(code.as_bytes());
        if bool::from(fits) && step > used {
            found = Some(step);
        }
    }
    found
}

type Row = (String, String, i64, i64, Option<i64>);

/// Checks a code from the app or a backup code, and uses it up. Commit the
/// transaction also when the answer is `false`, because the failure counts.
///
/// The row stays locked until then, so the same code can't pass twice.
pub(super) async fn check(ctx: &mut Ctx, user: &Id, code: &str) -> Result<bool> {
    let (state, now, code) = (ctx.state.clone(), ctx.now, code.trim());
    let row = sqlx::query_as::<_, Row>(
        "SELECT totp_secret, backup_codes, used_step, failures,
            (extract(epoch FROM locked_until) * 1000)::bigint
         FROM factors WHERE account = $1 AND state = 'verified' FOR UPDATE",
    )
    .bind(user.as_str())
    .fetch_optional(ctx.db())
    .await?;
    let Some((totp, backup, used, failures, locked)) = row else {
        return Err(Error::conflict("This account has no second factor."));
    };
    if let Some(rest) = locked.map(|until| until - now).filter(|rest| *rest > 0) {
        return Err(Error::rate_limited(rest.unsigned_abs()));
    }
    let keys = state.keys();
    if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
        let secret = keys
            .open_totp_secret(user.as_str(), &totp)
            .map_err(sealed)?;
        if let Some(step) = matching_step(&secret, code, now, used) {
            sqlx::query(
                "UPDATE factors SET used_step = $2, failures = 0, locked_until = NULL
                 WHERE account = $1",
            )
            .bind(user.as_str())
            .bind(step)
            .execute(ctx.db())
            .await?;
            return Ok(true);
        }
    } else {
        let mut codes = keys
            .open_backup_codes(user.as_str(), &backup)
            .map_err(sealed)?;
        // Codes from 1.x can have capitals. New ones never do.
        if codes.redeem(code) || codes.redeem(&code.to_lowercase()) {
            let rest = keys
                .seal_backup_codes(user.as_str(), &codes)
                .map_err(sealed)?;
            sqlx::query(
                "UPDATE factors SET backup_codes = $2, failures = 0, locked_until = NULL
                 WHERE account = $1",
            )
            .bind(user.as_str())
            .bind(rest)
            .execute(ctx.db())
            .await?;
            return Ok(true);
        }
    }
    let failures = failures + 1;
    let locked = (failures % MAX_FAILURES == 0).then_some(now + REST_MS);
    sqlx::query(
        "UPDATE factors SET failures = $2, locked_until = to_timestamp($3::bigint / 1000.0)
         WHERE account = $1",
    )
    .bind(user.as_str())
    .bind(failures)
    .bind(locked)
    .execute(ctx.db())
    .await?;
    Ok(false)
}

/// Without letters and digits that look alike, 49 bits each.
fn new_codes() -> Vec<String> {
    const LETTERS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let letter = || char::from(LETTERS[rand::random_range(0..LETTERS.len())]);
    let half = || (0..5).map(|_| letter()).collect::<String>();
    (0..BACKUP_CODES)
        .map(|_| format!("{}-{}", half(), half()))
        .collect()
}

/// RFC 4648 without padding, for typing the secret into an app.
fn base32(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut text = String::new();
    for chunk in bytes.chunks(5) {
        let mut block = [0u8; 8];
        block[3..3 + chunk.len()].copy_from_slice(chunk);
        let bits = u64::from_be_bytes(block);
        for i in 0..(chunk.len() * 8).div_ceil(5) {
            let index = (bits >> (35 - 5 * i)) & 31;
            text.push(char::from(LETTERS[index as usize]));
        }
    }
    text
}

/// Opens a transaction in which the caller is signed in.
async fn begin(state: &State, caller: &Caller) -> Result<Ctx> {
    let mut ctx = Ctx::begin(state, Some(caller.clone())).await?;
    let now = ctx.now;
    caller.again(ctx.db(), now, false).await?;
    Ok(ctx)
}

async fn email(ctx: &mut Ctx, user: &Id) -> Result<String> {
    sqlx::query_scalar("SELECT email FROM accounts WHERE user_id = $1")
        .bind(user.as_str())
        .fetch_optional(ctx.db())
        .await?
        .ok_or_else(Error::sign_in)
}

pub(super) async fn enroll(
    Shared(state): Shared<State>,
    caller: Caller,
) -> Result<Private<Json<Enrollment>>> {
    let user = &caller.user;
    let mut ctx = begin(&state, &caller).await?;
    confirmed(&mut ctx).await?;
    let email = email(&mut ctx, user).await?;
    // Text, because that is what 1.x stored and what the key is made of.
    let text = secret();
    let keys = state.keys();
    let totp = keys
        .seal_totp_secret(user.as_str(), &Secret::from(text.as_str()))
        .map_err(sealed)?;
    let codes = keys
        .seal_backup_codes(user.as_str(), &Codes::new(new_codes()))
        .map_err(sealed)?;
    let now = ctx.now;
    let done = sqlx::query(
        "INSERT INTO factors (account, state, totp_secret, backup_codes, created_at)
         VALUES ($1, 'pending', $2, $3, $4)
         ON CONFLICT (account) DO UPDATE SET totp_secret = excluded.totp_secret,
            backup_codes = excluded.backup_codes, created_at = excluded.created_at
         WHERE factors.state = 'pending'",
    )
    .bind(user.as_str())
    .bind(totp)
    .bind(codes)
    .bind(now)
    .execute(ctx.db())
    .await?;
    if done.rows_affected() == 0 {
        return Err(Error::conflict("Remove the current second factor first."));
    }
    ctx.commit().await?;
    let secret = base32(text.as_bytes());
    let label = url::form_urlencoded::byte_serialize(email.as_bytes()).collect::<String>();
    let uri = format!(
        "otpauth://totp/Aulora:{label}?secret={secret}&issuer=Aulora&algorithm=SHA1&digits=6&period=30"
    );
    Ok(Private(Json(Enrollment { secret, uri })))
}

/// Turns the enrolled factor on once a code shows that the app has it.
pub(super) async fn enable(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<FactorCode>,
) -> Result<Private<Json<BackupCodes>>> {
    let user = &caller.user;
    limited(&state, &format!("confirm:{user}"), 10, 2).await?;
    let mut ctx = begin(&state, &caller).await?;
    confirmed(&mut ctx).await?;
    let row: Option<(String, String, i64)> = sqlx::query_as(
        "SELECT totp_secret, backup_codes, used_step FROM factors
         WHERE account = $1 AND state = 'pending' FOR UPDATE",
    )
    .bind(user.as_str())
    .fetch_optional(ctx.db())
    .await?;
    let (totp, backup, used) = row.ok_or_else(|| Error::conflict("Start the enrollment again."))?;
    let keys = state.keys();
    let secret = keys
        .open_totp_secret(user.as_str(), &totp)
        .map_err(sealed)?;
    let step = matching_step(&secret, wire.code.trim(), ctx.now, used).ok_or_else(wrong)?;
    sqlx::query("UPDATE factors SET state = 'verified', used_step = $2 WHERE account = $1")
        .bind(user.as_str())
        .bind(step)
        .execute(ctx.db())
        .await?;
    // This session showed the factor. Every other one has to confirm again.
    sessions::prove(&mut ctx, &caller.session, Proof::Factor).await?;
    let text = keys
        .open_string(
            &aulora_crypto::Purpose::BackupCodes.context(user.as_str()),
            &backup,
        )
        .map_err(sealed)?;
    let codes = serde_json::from_str(&text)?;
    let email = email(&mut ctx, user).await?;
    let letter = Letter::new(
        &email,
        "Your Aulora account has a second factor now",
        "From now on, signing in also needs a code from your authenticator app.\n\n\
         If that wasn't you, tell the owner of the server.",
    );
    mail::notify(&mut ctx, &letter).await?;
    ctx.commit().await?;
    Ok(Private(Json(BackupCodes { codes })))
}

/// Replaces every backup code, used or not.
pub(super) async fn codes(
    Shared(state): Shared<State>,
    caller: Caller,
) -> Result<Private<Json<BackupCodes>>> {
    let user = &caller.user;
    let mut ctx = begin(&state, &caller).await?;
    confirmed(&mut ctx).await?;
    let codes = new_codes();
    let backup = state
        .keys()
        .seal_backup_codes(user.as_str(), &Codes::new(codes.clone()))
        .map_err(sealed)?;
    let done = sqlx::query(
        "UPDATE factors SET backup_codes = $2 WHERE account = $1 AND state = 'verified'",
    )
    .bind(user.as_str())
    .bind(backup)
    .execute(ctx.db())
    .await?;
    if done.rows_affected() == 0 {
        return Err(Error::conflict("This account has no second factor."));
    }
    ctx.commit().await?;
    Ok(Private(Json(BackupCodes { codes })))
}

/// Why a factor may go, for the grant and its proof.
#[derive(Clone, Copy)]
pub(super) enum Removal {
    /// Its own code was just entered.
    Code,
    /// The account is being deleted from a session that showed the factor.
    Session,
    Owner,
    Operator,
}

/// Removes a factor with a grant that works once, in this transaction. Any
/// other way to delete the row fails in the database.
pub(super) async fn delete(ctx: &mut Ctx, user: &Id, actor: &str, why: Removal) -> Result<()> {
    if state(ctx.db(), user).await? == Factor::Absent {
        return Ok(());
    }
    let (kind, reason) = match why {
        Removal::Code => ("code", "authorized_removal"),
        Removal::Session => ("session", "authorized_removal"),
        Removal::Owner => ("owner", "verified_recovery"),
        Removal::Operator => ("operator", "verified_recovery"),
    };
    let (now, proof) = (ctx.now, ctx.new_id());
    sqlx::query("INSERT INTO factor_verifications VALUES ($1, $2, $3, $4)")
        .bind(proof.as_str())
        .bind(user.as_str())
        .bind(kind)
        .bind(now)
        .execute(ctx.db())
        .await?;
    let grant: String = sqlx::query_scalar(
        "INSERT INTO factor_removals (account, reason, actor, proof) VALUES ($1, $2, $3, $4)
         RETURNING id::text",
    )
    .bind(user.as_str())
    .bind(reason)
    .bind(actor)
    .bind(proof.as_str())
    .fetch_one(ctx.db())
    .await?;
    sqlx::query("SELECT set_config('aulora.factor_removal', $1, true)")
        .bind(grant)
        .execute(ctx.db())
        .await?;
    sqlx::query("DELETE FROM factors WHERE account = $1")
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
    Ok(())
}

fn removed_letter(email: &str) -> Letter {
    Letter::new(
        email,
        "The second factor of your Aulora account was removed",
        "Signing in no longer needs a code from your authenticator app. You can set up a new one \
         in your account settings.\n\n\
         If that wasn't you, change your password and tell the owner of the server.",
    )
}

pub(super) async fn remove(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<FactorCode>,
) -> Result<Private<Json<()>>> {
    let user = &caller.user;
    limited(&state, &format!("confirm:{user}"), 10, 2).await?;
    let mut ctx = begin(&state, &caller).await?;
    let right = check(&mut ctx, user, &wire.code).await?;
    if right {
        delete(&mut ctx, user, user.as_str(), Removal::Code).await?;
        let email = email(&mut ctx, user).await?;
        mail::notify(&mut ctx, &removed_letter(&email)).await?;
    }
    ctx.commit().await?;
    if right {
        Ok(Private(Json(())))
    } else {
        Err(wrong())
    }
}

/// Removes the factor of someone who lost it. Their sessions end, and they
/// still need their password or provider.
async fn recover(ctx: &mut Ctx, user: &Id, actor: &str, why: Removal) -> Result<()> {
    if !state(ctx.db(), user).await?.protects() {
        return Err(Error::conflict("That account has no second factor."));
    }
    // The operator has no account, so the log says it in words.
    let by = match why {
        Removal::Operator => "operator",
        _ => "owner",
    };
    // Before the factor goes, because a sign-in in its last step still needs it.
    // Without a reason. Nobody signed these devices out on purpose, and no password changed, so
    // what somebody wrote there stays.
    sessions::end_replaced(ctx, user, Which::All, None).await?;
    delete(ctx, user, actor, why).await?;
    access::audit(ctx, "factor.recover", Some(user), json!({"by": by})).await?;
    let email = email(ctx, user).await?;
    mail::notify(ctx, &removed_letter(&email)).await
}

impl Handle for RecoverFactor {
    const REVOKES: bool = true;
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (owner, now) = (ctx.user()?, ctx.now);
        access::require_owner(ctx.db(), &owner, now).await?;
        confirmed(ctx).await?;
        if self.user == owner {
            return Err(Error::invalid("Remove your own second factor with a code."));
        }
        recover(ctx, &self.user, owner.as_str(), Removal::Owner).await
    }
}

/// For an operator with access to the machine, when the only owner lost their
/// second factor.
pub async fn recover_factor(state: &State, email: &str) -> Result<()> {
    let email = mail::address(email)?;
    let mut ctx = Ctx::begin(state, None).await?;
    let user: Option<String> =
        sqlx::query_scalar("SELECT user_id FROM accounts WHERE email = $1 FOR UPDATE")
            .bind(email)
            .fetch_optional(ctx.db())
            .await?;
    let user = stored_id(user.ok_or_else(Error::not_found)?)?;
    let actor = format!("operator:{}", new_id(ctx.now));
    recover(&mut ctx, &user, &actor, Removal::Operator).await?;
    ctx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_match_rfc_6238() {
        let secret = Secret::from("12345678901234567890");
        for (seconds, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
        ] {
            assert_eq!(code_at(&secret, seconds / 30), code);
        }
    }

    #[test]
    fn a_step_counts_once_and_only_near_its_time() {
        let secret = Secret::from("12345678901234567890");
        let now = 100 * STEP_MS;
        let fits = |step, used| matching_step(&secret, &code_at(&secret, step), now, used);
        assert_eq!(fits(100, 0), Some(100));
        assert_eq!((fits(99, 0), fits(101, 0)), (Some(99), Some(101)));
        assert_eq!((fits(98, 0), fits(102, 0)), (None, None));
        assert_eq!((fits(100, 100), fits(99, 100)), (None, None));
        assert_eq!(fits(101, 100), Some(101));
        assert_eq!(matching_step(&secret, "", now, 0), None);
    }

    #[test]
    fn base32_matches_rfc_4648() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "MY"),
            ("fo", "MZXQ"),
            ("foo", "MZXW6"),
            ("foob", "MZXW6YQ"),
            ("fooba", "MZXW6YTB"),
            ("foobar", "MZXW6YTBOI"),
        ] {
            assert_eq!(base32(plain.as_bytes()), encoded);
        }
    }

    #[test]
    fn backup_codes_are_ten_and_all_different() {
        let codes = new_codes();
        let unique: std::collections::BTreeSet<_> = codes.iter().collect();
        assert_eq!((codes.len(), unique.len()), (10, 10));
        for code in &codes {
            assert_eq!((code.len(), code.find('-')), (11, Some(5)));
        }
    }
}
