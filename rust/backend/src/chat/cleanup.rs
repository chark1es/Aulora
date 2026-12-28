//! What goes when an account or a whole channel goes. Both can be large, so
//! jobs do it in steps, and each step is safe to repeat.
use super::{
    hook::{self, Happening},
    message_changed,
};
use crate::{Cleanup, Ctx, Job, Result, Run, stored_id};
use aulora_api::Id;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const REACTIONS: i64 = 100;
const MESSAGES: i64 = 500;
const ROWS: i64 = 5_000;

/// Repeats a deletion until nothing is left.
async fn drain(run: &Run, sql: &'static str, key: &Id) -> Result<()> {
    loop {
        let done = sqlx::query(sql)
            .bind(key.as_str())
            .bind(ROWS)
            .execute(run.state.pool())
            .await?;
        if done.rows_affected() < ROWS as u64 {
            return Ok(());
        }
    }
}

/// What someone wrote stays, because it is part of what others said around it.
/// Their reactions and marks go, as in 1.x.
pub(super) struct Personal;
impl Cleanup for Personal {
    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        let now = ctx.now;
        let job = Forget { user: user.clone() };
        ctx.enqueue(&job, Some(user.as_str()), now).await
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Forget {
    user: Id,
}

impl Forget {
    /// Returns false once there are no more reactions.
    async fn reactions(&self, run: &Run) -> Result<bool> {
        let mut ctx = run.begin().await?;
        let found: Vec<(String, String)> = sqlx::query_as(
            "SELECT m.id, m.channel_id FROM reactions r
             JOIN reaction_emojis e ON e.id = r.emoji_id JOIN messages m ON m.id = e.message_id
             WHERE r.user_id = $1 LIMIT $2",
        )
        .bind(self.user.as_str())
        .bind(REACTIONS)
        .fetch_all(ctx.db())
        .await?;
        if found.is_empty() {
            return Ok(false);
        }
        let found: BTreeSet<(String, String)> = found.into_iter().collect();
        let messages: Vec<String> = found.iter().map(|(id, _)| id.clone()).collect();
        // Whoever reacts takes the same locks.
        sqlx::query("SELECT 1 FROM messages WHERE id = ANY($1) ORDER BY id FOR NO KEY UPDATE")
            .bind(&messages)
            .execute(ctx.db())
            .await?;
        sqlx::query(
            "DELETE FROM reactions r USING reaction_emojis e
             WHERE e.id = r.emoji_id AND r.user_id = $1 AND e.message_id = ANY($2)",
        )
        .bind(self.user.as_str())
        .bind(&messages)
        .execute(ctx.db())
        .await?;
        sqlx::query(
            "DELETE FROM reaction_emojis e WHERE e.message_id = ANY($1)
             AND NOT EXISTS (SELECT 1 FROM reactions r WHERE r.emoji_id = e.id)",
        )
        .bind(&messages)
        .execute(ctx.db())
        .await?;
        for (message, channel) in &found {
            let (channel, message) = (stored_id(channel.clone())?, stored_id(message.clone())?);
            message_changed(&mut ctx, &channel, &message);
        }
        ctx.commit().await?;
        Ok(true)
    }
}

impl Job for Forget {
    const KIND: &'static str = "chat.forget";

    async fn run(self, run: &Run) -> Result<()> {
        while self.reactions(run).await? {}
        for sql in [
            "DELETE FROM thread_participants WHERE ctid = ANY(ARRAY(
                SELECT ctid FROM thread_participants WHERE user_id = $1 LIMIT $2))",
            "DELETE FROM read_states WHERE ctid = ANY(ARRAY(
                SELECT ctid FROM read_states WHERE user_id = $1 LIMIT $2))",
        ] {
            drain(run, sql, &self.user).await?;
        }
        Ok(())
    }
}

/// Call this in the command that deletes a channel. From its commit on, nobody
/// can read the messages. A job then removes them.
#[allow(dead_code)] // Nothing deletes channels yet, in 1.x neither.
pub(crate) async fn channel_deleted(ctx: &mut Ctx, channel: &Id) -> Result<()> {
    let now = ctx.now;
    let job = Purge {
        channel: channel.clone(),
    };
    ctx.enqueue(&job, Some(channel.as_str()), now).await
}

#[derive(Serialize, Deserialize)]
pub(super) struct Purge {
    channel: Id,
}

impl Purge {
    /// Returns false once there are no more messages. Newest first, so that a
    /// reply never outlives the message that it belongs to.
    async fn messages(&self, run: &Run) -> Result<bool> {
        let mut ctx = run.begin().await?;
        let found: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM messages WHERE channel_id = $1 ORDER BY seq DESC LIMIT $2",
        )
        .bind(self.channel.as_str())
        .bind(MESSAGES)
        .fetch_all(ctx.db())
        .await?;
        if found.is_empty() {
            return Ok(false);
        }
        sqlx::query("DELETE FROM messages WHERE id = ANY($1)")
            .bind(&found)
            .execute(ctx.db())
            .await?;
        let messages = found.into_iter().map(stored_id);
        let messages = messages.collect::<Result<Vec<_>>>()?;
        let what = Happening::Deleted {
            channel: &self.channel,
            messages: &messages,
        };
        hook::tell(&mut ctx, what).await?;
        ctx.commit().await?;
        Ok(true)
    }
}

impl Job for Purge {
    const KIND: &'static str = "chat.purge";

    async fn run(self, run: &Run) -> Result<()> {
        while self.messages(run).await? {}
        for sql in [
            "DELETE FROM read_states WHERE ctid = ANY(ARRAY(
                SELECT ctid FROM read_states WHERE channel_id = $1 LIMIT $2))",
            "DELETE FROM chat_channels WHERE ctid = ANY(ARRAY(
                SELECT ctid FROM chat_channels WHERE channel_id = $1 LIMIT $2))",
        ] {
            drain(run, sql, &self.channel).await?;
        }
        Ok(())
    }
}
