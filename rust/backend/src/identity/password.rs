//! Passwords. Every check does the same work, whether the account exists, has
//! no password, or still has a hash from 1.x.
use super::{
    Private, factor, limited,
    sessions::{self, Which, confirmed},
    settings,
};
use crate::{
    Caller, Ctx, Error, Result, State,
    http::Body,
    mail::{self, Letter},
};
use aulora_api::{Id, identity::ChangePassword};
use aulora_crypto::password as hashing;
use axum::{Json, extract::State as Shared};
use sqlx::PgConnection;
use std::sync::OnceLock;
use tokio::sync::Semaphore;

/// Each check takes tens of megabytes, so a crowd waits its turn.
static TURNS: Semaphore = Semaphore::const_new(4);
const MAX_CHARS: usize = 128;
/// A passphrase this long needs no mix of characters.
const PASSPHRASE: usize = 16;
const COMMON: [&str; 10] = [
    "12345678",
    "123456789",
    "1234567890",
    "admin123",
    "letmein",
    "password",
    "password1",
    "password123",
    "qwerty123",
    "welcome1",
];

pub(super) fn wrong() -> Error {
    Error::invalid("The email or password is wrong.")
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    let _turn = TURNS.acquire().await.map_err(anyhow::Error::from)?;
    Ok(tokio::task::spawn_blocking(work)
        .await
        .map_err(anyhow::Error::from)?)
}

pub(super) async fn hash(password: String) -> Result<String> {
    Ok(blocking(move || hashing::hash(&password))
        .await?
        .map_err(anyhow::Error::from)?)
}

/// Hashes that nothing matches, one of each kind.
fn stand_ins() -> &'static (String, String) {
    static STAND_INS: OnceLock<(String, String)> = OnceLock::new();
    STAND_INS.get_or_init(|| {
        let argon = hashing::hash("stand-in").expect("a short password can be hashed");
        (argon, format!("{}:{}", "0".repeat(32), "0".repeat(128)))
    })
}

/// Whether the password is right. It always runs Argon2id once and the scrypt
/// of 1.x once, so the time says nothing about the account.
pub(super) async fn matches(stored: Option<String>, password: String) -> Result<bool> {
    blocking(move || {
        let (argon, scrypt) = stand_ins();
        let modern = stored.as_deref().filter(|hash| hash.starts_with('$'));
        let legacy = stored.as_deref().filter(|hash| !hash.starts_with('$'));
        // An unusable hash counts as a wrong password. A reset replaces it.
        let first = hashing::verify(modern.unwrap_or(argon), &password).unwrap_or(false);
        let second = hashing::verify(legacy.unwrap_or(scrypt), &password).unwrap_or(false);
        (modern.is_some() && first) || (legacy.is_some() && second)
    })
    .await
}

pub(super) async fn stored(db: &mut PgConnection, user: &Id) -> Result<Option<String>> {
    let hash: Option<Option<String>> =
        sqlx::query_scalar("SELECT password_hash FROM accounts WHERE user_id = $1")
            .bind(user.as_str())
            .fetch_optional(db)
            .await?;
    Ok(hash.flatten())
}

/// Locks the account against password changes and fails if the hash isn't the
/// one that was checked. Otherwise an old password could still start a session
/// just after it was replaced.
pub(super) async fn unchanged(ctx: &mut Ctx, user: &Id, checked: Option<&str>) -> Result<()> {
    sqlx::query(
        "SELECT 1 FROM accounts WHERE user_id = $1
         AND password_hash IS NOT DISTINCT FROM $2 FOR SHARE",
    )
    .bind(user.as_str())
    .bind(checked)
    .fetch_optional(ctx.db())
    .await?
    .map(|_| ())
    .ok_or_else(wrong)
}

/// Replaces a hash from 1.x, unless someone changed it in the meantime.
pub(super) async fn upgrade(state: &State, user: &Id, checked: &str, password: String) {
    if !hashing::needs_rehash(checked) {
        return;
    }
    let Ok(new) = hash(password).await else {
        return;
    };
    let done = sqlx::query(
        "UPDATE accounts SET password_hash = $3 WHERE user_id = $1 AND password_hash = $2",
    )
    .bind(user.as_str())
    .bind(checked)
    .bind(new)
    .execute(state.pool())
    .await;
    if let Err(e) = done {
        // The next sign-in tries again.
        drop(Error::from(e).into_failure());
    }
}

/// The rules for a new password. The length counts characters, as in 1.x.
pub(super) fn acceptable(password: &str, minimum: usize) -> Result<()> {
    let length = password.chars().count();
    if length < minimum {
        return Err(Error::invalid(format!(
            "Use at least {minimum} characters for the password."
        )));
    }
    if length > MAX_CHARS {
        return Err(Error::invalid(format!(
            "Use at most {MAX_CHARS} characters for the password."
        )));
    }
    if COMMON.contains(&password.to_lowercase().as_str()) {
        return Err(Error::invalid(
            "That password is too common. Choose something unique.",
        ));
    }
    Ok(())
}

/// An owner's first password must also be long or mixed.
pub(super) fn acceptable_for_owner(password: &str, minimum: usize) -> Result<()> {
    acceptable(password, minimum.max(settings::MIN_PASSWORD))?;
    let classes = [
        password.chars().any(|c| c.is_ascii_lowercase()),
        password.chars().any(|c| c.is_ascii_uppercase()),
        password.chars().any(|c| c.is_ascii_digit()),
        password.chars().any(|c| !c.is_ascii_alphanumeric()),
    ];
    let mixed = classes.iter().filter(|class| **class).count() >= 3;
    if mixed || password.chars().count() >= PASSPHRASE {
        return Ok(());
    }
    Err(Error::invalid(
        "Mix at least three of lower case, upper case, numbers and symbols, or use 16 or more \
         characters.",
    ))
}

/// Changes the password of someone who is signed in, and ends their other
/// sessions. A second factor stays as it is.
pub(super) async fn change(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<ChangePassword>,
) -> Result<Private<Json<()>>> {
    let user = &caller.user;
    limited(&state, &format!("confirm:{user}"), 10, 2).await?;
    let (old, minimum, protected) = {
        let mut db = state.pool().acquire().await?;
        let settings = settings::load(&state, &mut db).await?;
        if !settings.local() {
            return Err(settings::local_off());
        }
        let protected = factor::state(&mut db, user).await?.protects();
        (
            stored(&mut db, user).await?,
            settings.min_password(),
            protected,
        )
    };
    acceptable(&wire.password, minimum)?;
    if old.is_some() {
        let current = wire.current.unwrap_or_default();
        if !matches(old.clone(), current).await? {
            return Err(Error::invalid("The current password is wrong."));
        }
    }
    let new = hash(wire.password).await?;
    let mut ctx = Ctx::begin(&state, Some(caller.clone())).await?;
    let now = ctx.now;
    caller.again(ctx.db(), now, false).await?;
    if old.is_none() || protected {
        confirmed(&mut ctx).await?;
    }
    let email: Option<String> = sqlx::query_scalar(
        "UPDATE accounts SET password_hash = $3 WHERE user_id = $1
         AND password_hash IS NOT DISTINCT FROM $2 RETURNING email",
    )
    .bind(user.as_str())
    .bind(&old)
    .bind(new)
    .fetch_optional(ctx.db())
    .await?;
    let email = email.ok_or_else(|| Error::conflict("The password was just changed."))?;
    sessions::end(&mut ctx, user, Which::AllBut(&caller.session)).await?;
    end_unfinished(&mut ctx, user).await?;
    mail::notify(&mut ctx, &changed_letter(&email)).await?;
    ctx.commit().await?;
    tokio::time::sleep(crate::SETTLE).await;
    Ok(Private(Json(())))
}

/// Forgets sign-ins that wait for a second factor and links that reset the
/// password. They were started with what is now replaced.
pub(super) async fn end_unfinished(ctx: &mut Ctx, user: &Id) -> Result<()> {
    for sql in [
        "DELETE FROM factor_challenges WHERE user_id = $1",
        "DELETE FROM password_resets WHERE user_id = $1",
    ] {
        sqlx::query(sql)
            .bind(user.as_str())
            .execute(ctx.db())
            .await?;
    }
    Ok(())
}

pub(super) fn changed_letter(email: &str) -> Letter {
    Letter::new(
        email,
        "Your Aulora password was changed",
        "Your password was changed, and your other devices were signed out.\n\n\
         If that wasn't you, reset your password now and tell the owner of the server.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_need_more_than_length() {
        assert!(acceptable("abcdefgh", 8).is_ok());
        assert!(acceptable_for_owner("abcdefgh", 8).is_err());
        assert!(acceptable_for_owner("Abcdefg1", 8).is_ok());
        assert!(acceptable_for_owner("correct horse battery", 8).is_ok());
        // An operator can lower the minimum for a demo, but not for an owner.
        assert!(acceptable("abc", 3).is_ok());
        assert!(acceptable_for_owner("Ab1", 3).is_err());
        for bad in ["short", "Password123", &"x".repeat(129)] {
            assert!(acceptable(bad, 8).is_err(), "{bad}");
        }
        // Characters count, not bytes.
        assert!(acceptable(&"é".repeat(128), 8).is_ok());
    }

    #[tokio::test]
    async fn every_kind_of_hash_is_checked() {
        let new = hash("right".into()).await.unwrap();
        for (stored, password, expected) in [
            (Some(new.clone()), "right", true),
            (Some(new), "wrong", false),
            (Some("not a hash".into()), "right", false),
            (None, "stand-in", false),
        ] {
            assert_eq!(matches(stored, password.into()).await.unwrap(), expected);
        }
    }
}
