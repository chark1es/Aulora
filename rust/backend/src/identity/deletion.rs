use super::{
    accounts::ways_in,
    factor::{self, Removal},
    sessions::{self, Which},
};
use crate::{Ctx, Handle, Result, access};
use aulora_api::{SessionOver, identity::DeleteAccount};

impl Handle for DeleteAccount {
    const REVOKES: bool = true;

    /// Works for anyone who is signed in, also if they never joined. What they
    /// wrote stays, because it is part of what others said around it.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        sessions::confirmed(ctx).await?;
        let user = ctx.user()?;
        // First, because it refuses for the last owner.
        access::account_deleted(ctx, &user).await?;
        // A ban must not end with the account.
        let ways = ways_in(ctx.db(), &user).await?;
        access::keep_out(ctx, &user, &ways).await?;
        sessions::end_replaced(ctx, &user, Which::All, Some(SessionOver::Ended)).await?;
        ctx.account_ended(&user).await?;
        factor::delete(ctx, &user, user.as_str(), Removal::Session).await?;
        sqlx::query(
            "DELETE FROM email_proofs WHERE user_id = $1
             OR email = (SELECT email FROM accounts WHERE user_id = $1)",
        )
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
        sqlx::query("DELETE FROM accounts WHERE user_id = $1")
            .bind(user.as_str())
            .execute(ctx.db())
            .await?;
        let now = ctx.now;
        sqlx::query("UPDATE users SET disabled_at = $2 WHERE id = $1")
            .bind(user.as_str())
            .bind(now)
            .execute(ctx.db())
            .await?;
        Ok(())
    }
}
