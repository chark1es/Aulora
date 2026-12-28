//! A stand-in until the access package merges, with its agreed signatures. An
//! account that nobody admitted can do nothing yet, and the only owner is the
//! person who claimed the server.
use crate::{Ctx, Error, Result};
use aulora_api::Id;
use sqlx::PgConnection;

/// As in 1.x, an invite is needed to join and not to have an account.
pub(crate) async fn may_register(_: &mut PgConnection, _email: &str, _now: i64) -> Result<()> {
    Ok(())
}

pub(crate) async fn account_created(
    _: &mut Ctx,
    _user: &Id,
    _email: &str,
    _email_verified: bool,
    _groups: &[String],
) -> Result<()> {
    Ok(())
}

pub(crate) async fn email_changed(
    _: &mut Ctx,
    _user: &Id,
    _email: &str,
    _verified: bool,
) -> Result<()> {
    Ok(())
}

/// The identity package records who claimed the server.
pub(crate) async fn claim_owner(_: &mut Ctx, _user: &Id) -> Result<()> {
    Ok(())
}

pub(crate) async fn account_deleted(ctx: &mut Ctx, user: &Id) -> Result<()> {
    let now = ctx.now;
    match require_owner(ctx.db(), user, now).await {
        Ok(()) => Err(Error::conflict(
            "You're the only owner. Make someone else an owner first.",
        )),
        Err(_) => Ok(()),
    }
}

pub(crate) async fn require_owner(db: &mut PgConnection, user: &Id, _now: i64) -> Result<()> {
    sqlx::query("SELECT 1 FROM setup WHERE owner_id = $1")
        .bind(user.as_str())
        .fetch_optional(db)
        .await?
        .map(|_| ())
        .ok_or_else(Error::denied)
}
