//! Whoever made the secret of a webhook knows its address, wherever they are. So it stops in the
//! transaction in which they stop being a member or lose the channel.
use crate::{
    Cleanup, Ctx, Result,
    access::{audit, members_among, visible_channels},
    stored_id,
};
use aulora_api::Id;
use serde_json::json;
use sqlx::PgConnection;
use std::collections::HashSet;

pub(super) struct Holders;

impl Cleanup for Holders {
    async fn left(ctx: &mut Ctx, user: &Id) -> Result<()> {
        let held = held_by(ctx.db(), user).await?;
        let all = held.into_iter().map(|(webhook, ..)| webhook).collect();
        stop(ctx, all, user).await
    }

    async fn access(ctx: &mut Ctx, user: Option<&Id>) -> Result<()> {
        look_again(ctx, user, false).await
    }
}

/// Every webhook whose secret they made, with its channel and whether they saw that.
async fn held_by(db: &mut PgConnection, user: &Id) -> Result<Vec<(Id, Id, Option<bool>)>> {
    sqlx::query_as::<_, (String, String, Option<bool>)>(
        "SELECT id, channel_id, token_sees FROM webhooks
         WHERE token_by = $1 AND token_hash IS NOT NULL ORDER BY id FOR UPDATE",
    )
    .bind(user.as_str())
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(webhook, channel, sees)| Ok((stored_id(webhook)?, stored_id(channel)?, sees)))
    .collect()
}

/// With `unseen` only for those whose place nobody has looked at yet, such as after an update.
pub(crate) async fn look_again(ctx: &mut Ctx, user: Option<&Id>, unseen: bool) -> Result<()> {
    let now = ctx.now;
    let people: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT token_by FROM webhooks WHERE token_hash IS NOT NULL
         AND token_by IS NOT NULL AND ($1::text IS NULL OR token_by = $1)
         AND (NOT $2 OR token_sees IS NULL) ORDER BY token_by",
    )
    .bind(user.map(Id::as_str))
    .bind(unseen)
    .fetch_all(ctx.db())
    .await?;
    for person in people {
        let is_member = !members_among(ctx.db(), std::slice::from_ref(&person), now)
            .await?
            .is_empty();
        let person = stored_id(person)?;
        let seen: HashSet<Id> = visible_channels(ctx.db(), &person, now)
            .await?
            .into_iter()
            .map(|(channel, _)| channel)
            .collect();
        let mut over = Vec::new();
        for (webhook, channel, saw) in held_by(ctx.db(), &person).await? {
            let sees = seen.contains(&channel);
            if !is_member || (saw == Some(true) && !sees) {
                over.push(webhook);
            } else if saw != Some(sees) {
                sqlx::query("UPDATE webhooks SET token_sees = $2 WHERE id = $1")
                    .bind(webhook.as_str())
                    .bind(sees)
                    .execute(ctx.db())
                    .await?;
            }
        }
        stop(ctx, over, &person).await?;
    }
    Ok(())
}

async fn stop(ctx: &mut Ctx, over: Vec<Id>, user: &Id) -> Result<()> {
    let now = ctx.now;
    for webhook in over {
        sqlx::query(
            "UPDATE webhooks SET token_hash = NULL, token_hint = NULL, token_lost_at = $2
             WHERE id = $1",
        )
        .bind(webhook.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        let metadata = json!({"user": user});
        audit(ctx, "webhook.token.revoke", Some(&webhook), metadata).await?;
    }
    Ok(())
}
