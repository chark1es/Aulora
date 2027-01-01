//! Editing, deleting and pinning.
use super::{
    archived, channel_of, counts_changed, hold,
    hook::{self, Happening},
    message_changed,
    send::{check_body, write_line},
    store::{self, Stored},
};
use crate::{
    Ctx, Error, Handle, Result,
    access::{Member, Permission, Scope, audit, participates, require},
};
use aulora_api::{
    Id,
    chat::{Correct, Delete, Pin, System},
};
use serde_json::json;
use sqlx::PgConnection;

/// Lets the author through, and whoever manages messages. The message is locked
/// afterwards. Also returns whether it is the caller's own.
async fn touch(ctx: &mut Ctx, message: &Id) -> Result<(Id, Member, Stored, bool)> {
    let (user, now) = (ctx.user()?, ctx.now);
    let channel = channel_of(ctx.db(), message).await?;
    let scope = Scope::Channel(channel.clone());
    let member = require(ctx.db(), &user, Permission::ViewChannel, &scope, now).await?;
    participates(&member, now)?;
    let found = Stored::lock(ctx.db(), message).await?;
    let own = found.author == user.as_str();
    if !own && !member.has(Permission::ManageMessages) {
        return Err(Error::denied());
    }
    Ok((channel, member, found, own))
}

/// What a moderator did to someone else's message.
async fn note(ctx: &mut Ctx, action: &str, message: &Id, found: &Stored) -> Result<()> {
    let metadata = json!({"author": found.author, "channel": found.channel});
    audit(ctx, action, Some(message), metadata).await
}

impl Handle for Correct {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (channel, member, found, own) = touch(ctx, &self.message).await?;
        if member.is_archived() {
            return Err(archived());
        }
        if found.deleted_at.is_some() {
            return Err(Error::conflict("That message was deleted."));
        }
        if found.system_kind.is_some() {
            return Err(Error::invalid("That line can't be edited."));
        }
        check_body(&self.body, found.has_attachments())?;
        if self.seen.is_some_and(|seen| seen != found.revision()) {
            // The same words twice, such as after an answer that got lost.
            if found.says(&ctx.state, &self.body) {
                return Ok(());
            }
            return Err(Error::conflict(
                "This message was changed somewhere else meanwhile.",
            ));
        }
        let sealed = store::seal(&ctx.state, &channel, &self.body)?;
        // Two edits at the same moment are two revisions.
        let now = ctx.now.max(found.revision() + 1);
        sqlx::query("UPDATE messages SET body = $2, edited_at = $3 WHERE id = $1")
            .bind(self.message.as_str())
            .bind(sealed)
            .bind(now)
            .execute(ctx.db())
            .await?;
        message_changed(ctx, &channel, &self.message);
        if found.has_replies() {
            // It stands in lists of threads, also of those who don't have the channel open.
            counts_changed(ctx, &channel);
        }
        if !own {
            note(ctx, "message.edit", &self.message, &found).await?;
        }
        let what = Happening::Edited {
            channel: &channel,
            message: &self.message,
            body: &self.body,
        };
        hook::tell(ctx, what).await
    }
}

impl Handle for Delete {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (channel, _, found, own) = touch(ctx, &self.message).await?;
        if found.deleted_at.is_some() {
            return Ok(());
        }
        let root = found.thread.clone().map(crate::stored_id).transpose()?;
        if let Some(root) = &root {
            // A statement of its own, so that what follows sees every reply
            // that was added or deleted while this waited.
            Stored::lock(ctx.db(), root).await?;
        }
        let now = ctx.now;
        clear(ctx.db(), &self.message, now).await?;
        let thread = root.as_ref().unwrap_or(&self.message);
        forget_mentions(ctx.db(), &self.message, thread).await?;
        message_changed(ctx, &channel, &self.message);
        if let Some(root) = &root {
            shrink_thread(ctx.db(), root).await?;
            message_changed(ctx, &channel, root);
        }
        counts_changed(ctx, &channel);
        if !own {
            note(ctx, "message.delete", &self.message, &found).await?;
        }
        let what = Happening::Deleted {
            channel: &channel,
            messages: std::slice::from_ref(&self.message),
        };
        hook::tell(ctx, what).await
    }
}

/// Leaves only the marker that says there was a message.
async fn clear(db: &mut PgConnection, message: &Id, now: i64) -> Result<()> {
    sqlx::query(
        "UPDATE messages SET body = NULL, deleted_at = $2, edited_at = NULL, pinned_at = NULL,
            reply_to = NULL, attachments = '{}', mention_users = '{}', mention_roles = '{}',
            mention_channels = '{}', mention_categories = '{}', mention_everyone = false,
            mention_here = false WHERE id = $1",
    )
    .bind(message.as_str())
    .bind(now)
    .execute(&mut *db)
    .await?;
    sqlx::query("DELETE FROM reaction_emojis WHERE message_id = $1")
        .bind(message.as_str())
        .execute(db)
        .await?;
    Ok(())
}

/// Whoever was named only here isn't named in the thread any more.
async fn forget_mentions(db: &mut PgConnection, message: &Id, thread: &Id) -> Result<()> {
    let named: Vec<String> =
        sqlx::query_scalar("DELETE FROM message_mentions WHERE message_id = $1 RETURNING user_id")
            .bind(message.as_str())
            .fetch_all(&mut *db)
            .await?;
    if named.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE thread_participants p SET mentioned_seq = coalesce(
            (SELECT max(seq) FROM message_mentions m
             WHERE m.thread_id = p.thread_id AND m.user_id = p.user_id), 0)
         WHERE p.thread_id = $1 AND p.user_id = ANY($2)",
    )
    .bind(thread.as_str())
    .bind(named)
    .execute(db)
    .await?;
    Ok(())
}

/// Takes a deleted reply out of what the first message says about its thread.
/// The caller has locked that message.
async fn shrink_thread(db: &mut PgConnection, root: &Id) -> Result<()> {
    sqlx::query(
        "UPDATE messages r SET reply_count = greatest(r.reply_count - 1, 0),
            last_reply_at = (SELECT max(created_at) FROM messages
                WHERE thread_id = r.id AND deleted_at IS NULL),
            repliers = ARRAY(SELECT author_id FROM messages
                WHERE thread_id = r.id AND deleted_at IS NULL
                GROUP BY author_id ORDER BY max(seq) DESC LIMIT 4)
         WHERE r.id = $1",
    )
    .bind(root.as_str())
    .execute(db)
    .await?;
    Ok(())
}

impl Handle for Pin {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let channel = channel_of(ctx.db(), &self.message).await?;
        let scope = Scope::Channel(channel.clone());
        let member = require(ctx.db(), &user, Permission::PinMessages, &scope, now).await?;
        if self.pinned && member.is_archived() {
            return Err(archived());
        }
        hold(ctx.db(), &channel).await?;
        let found = Stored::lock(ctx.db(), &self.message).await?;
        if found.pinned_at.is_some() == self.pinned {
            return Ok(());
        }
        if self.pinned && found.deleted_at.is_some() {
            return Err(Error::conflict("That message was deleted."));
        }
        if self.pinned && found.system_kind.is_some() {
            return Err(Error::invalid("That line can't be pinned."));
        }
        sqlx::query("UPDATE messages SET pinned_at = $2 WHERE id = $1")
            .bind(self.message.as_str())
            .bind(self.pinned.then_some(now))
            .execute(ctx.db())
            .await?;
        message_changed(ctx, &channel, &self.message);
        if self.pinned {
            // It says who and which. The text of the message isn't repeated.
            let line = System {
                kind: "pin".into(),
                target: Some(self.message),
            };
            write_line(ctx, &user, &channel, String::new(), Some(line)).await?;
        }
        Ok(())
    }
}
