//! A ban also holds for somebody who deletes their account. Nothing names them any more,
//! so the ban keeps a keyed digest of each way in that the account had.
use super::{account::normal_email, codes::CodeKey};
use crate::{Ctx, Error, Result};
use anyhow::anyhow;
use aulora_api::{Code, Id};
use sqlx::PgConnection;

/// An address, or an account at a provider.
pub(crate) struct Way(String);

impl Way {
    pub(crate) fn address(email: &str) -> Self {
        Self(format!("address\n{}", normal_email(email)))
    }
    pub(crate) fn identity(issuer: &str, subject: &str) -> Self {
        Self(format!("identity\n{issuer}\n{subject}"))
    }
}

pub(super) fn banned() -> Error {
    Error::new(Code::Denied, "You're banned from this workspace.")
}

/// Call this before a way in goes away from an account, with the account or alone. If
/// somebody is banned, it belongs to the ban from then on. Otherwise nothing is kept.
///
/// Take [`change`](super::change) before, or a ban at the same moment can miss it.
pub(crate) async fn keep_out(ctx: &mut Ctx, user: &Id, ways: &[Way]) -> Result<()> {
    let (state, now) = (ctx.state.clone(), ctx.now);
    let banned = sqlx::query(
        "SELECT 1 FROM bans WHERE user_id = $1 AND (expires_at IS NULL OR expires_at > $2)
         FOR KEY SHARE",
    )
    .bind(user.as_str())
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    if banned.is_none() || ways.is_empty() {
        return Ok(());
    }
    let key = CodeKey::load_or_make(state.keys(), ctx.db()).await?;
    sqlx::query("INSERT INTO ban_marks SELECT $1, unnest($2::bytea[]) ON CONFLICT DO NOTHING")
        .bind(user.as_str())
        .bind(marks(&key, ways))
        .execute(ctx.db())
        .await?;
    Ok(())
}

/// Refuses a way in that belongs to a ban, unless it is this account's own. Ask only once
/// they have proven that it is theirs. Before that, the answer would tell strangers whose
/// address is banned.
///
/// If the key is lost, this fails and lets nobody in by mistake. That only concerns servers
/// that have such a ban, and lifting it helps.
pub(crate) async fn refuse_banned(ctx: &mut Ctx, user: Option<&Id>, ways: &[Way]) -> Result<()> {
    let (state, now) = (ctx.state.clone(), ctx.now);
    if ways.is_empty() || !any(ctx.db(), now).await? {
        return Ok(());
    }
    let key = CodeKey::load(state.keys(), ctx.db())
        .await?
        .ok_or_else(|| anyhow!("the secret of the bans is missing"))?;
    let found: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM ban_marks m JOIN bans b ON b.user_id = m.user_id
         WHERE m.mark = ANY($1) AND (b.expires_at IS NULL OR b.expires_at > $2)
            AND m.user_id IS DISTINCT FROM $3)",
    )
    .bind(marks(&key, ways))
    .bind(now)
    .bind(user.map(Id::as_str))
    .fetch_one(ctx.db())
    .await?;
    if found { Err(banned()) } else { Ok(()) }
}

async fn any(db: &mut PgConnection, now: i64) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM ban_marks m JOIN bans b ON b.user_id = m.user_id
         WHERE b.expires_at IS NULL OR b.expires_at > $1)",
    )
    .bind(now)
    .fetch_one(db)
    .await?)
}

fn marks(key: &CodeKey, ways: &[Way]) -> Vec<Vec<u8>> {
    ways.iter().map(|way| key.ban_mark(&way.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_the_same_however_it_is_typed() {
        let one = Way::address(" Mira@Example.com ").0;
        assert_eq!(one, Way::address("mira@example.com").0);
        assert_ne!(one, Way::address("mira@example.org").0);
        // An ID at a provider counts exactly, and never as an address.
        let identity = |subject: &str| Way::identity("https://idp.example", subject).0;
        assert_ne!(identity("Ab"), identity("ab"));
        assert_ne!(Way::identity("a", "b").0, Way::address("a\nb").0);
    }
}
