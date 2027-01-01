//! Messages in channels and conversations. The README beside this file has the
//! rules and what other features may call.
mod broadcast;
mod change;
mod cleanup;
mod history;
mod hook;
mod import;
mod mentions;
mod react;
mod send;
mod store;
mod stream;
#[cfg(test)]
mod tests;
mod threads;
mod unread;

#[allow(unused_imports)] // For the features that attach to messages.
pub(crate) use cleanup::channel_deleted;
pub(crate) use hook::HookEntry;
pub use hook::{Happening, MessageHook, Posted};
pub(crate) use threads::followers;
#[allow(unused_imports)] // The same.
pub(crate) use {
    hook::recall,
    send::{Post, post, send},
    store::messages_for,
};

use crate::{
    Ctx, Error, Module, Result,
    access::{self, Permission, Permissions, Scope, allowed},
    stored_id,
};
use aulora_api::{Code, Id, chat as api};
use aulora_crypto::scope;
use serde_json::json;
use sqlx::PgConnection;
use std::collections::HashMap;

pub fn module() -> Module {
    Module::new()
        .migration(400, "chat", include_str!("../../migrations/0400_chat.sql"))
        .migration(
            401,
            "message imports",
            include_str!("../../migrations/0401_message_imports.sql"),
        )
        .migration(
            402,
            "message imports written",
            include_str!("../../migrations/0402_message_imports_written.sql"),
        )
        .sealed("messages", "body", scope::MESSAGE, "channel_id")
        .sealed("reaction_emojis", "emoji", scope::REACTION, "message_id")
        .stream::<stream::Chat>()
        .stream::<stream::Activity>()
        .job::<cleanup::Forget>()
        .job::<cleanup::Purge>()
        .cleanup::<cleanup::Personal>()
        .command::<api::SendMessage>()
        .command::<api::Correct>()
        .command::<api::Delete>()
        .command::<api::Pin>()
        .command::<api::React>()
        .command::<api::MarkRead>()
        .command::<api::SeeThreads>()
        .command::<api::SeeThread>()
        .command::<api::FollowThread>()
        .query::<api::History>()
        .query::<api::GetThread>()
        .query::<api::Locate>()
        .query::<api::MessagesById>()
        .query::<api::Archive>()
        .query::<api::Heads>()
        .query::<api::Pins>()
        .query::<api::Reactors>()
        .query::<api::UnreadCounts>()
        .query::<api::Threads>()
        .query::<api::GetLooseReplies>()
        .import::<import::Messages>()
        .import::<import::Participants>()
        .import::<import::Reactions>()
        .import::<import::ReadStates>()
        .import_check::<import::Places>()
}

/// The feed with the content of a channel.
fn chat_stream(channel: &Id) -> String {
    format!("chat:{channel}")
}
/// The feed with its counts alone.
fn activity_stream(channel: &Id) -> String {
    format!("activity:{channel}")
}

/// Everyone who follows the channel reads the message again. Another feature
/// calls this when something that it shows with a message has changed.
pub(crate) fn message_changed(ctx: &mut Ctx, channel: &Id, message: &Id) {
    ctx.emit(chat_stream(channel), "message", json!({"id": message}));
}

fn counts_changed(ctx: &mut Ctx, channel: &Id) {
    ctx.emit(activity_stream(channel), "activity", json!({}));
}

fn archived() -> Error {
    Error::new(Code::Denied, "This channel is archived. Restore it first.")
}

/// Only one command at a time writes new messages in a channel. Take this before
/// locking a message, if a new one follows.
async fn hold(db: &mut PgConnection, channel: &Id) -> Result<()> {
    sqlx::query(
        "INSERT INTO chat_channels AS c (channel_id, last_seq, last_at) VALUES ($1, 0, 0)
         ON CONFLICT (channel_id) DO UPDATE SET last_seq = c.last_seq",
    )
    .bind(channel.as_str())
    .execute(db)
    .await?;
    Ok(())
}

/// The place and the time of the next message. The place is given out under a
/// lock, so whoever has read up to one has seen everything before it.
async fn next_place(db: &mut PgConnection, channel: &Id, now: i64) -> Result<(i64, i64)> {
    Ok(sqlx::query_as(
        "INSERT INTO chat_channels AS c (channel_id, last_seq, last_at) VALUES ($1, 1, $2)
         ON CONFLICT (channel_id) DO UPDATE
            SET last_seq = c.last_seq + 1, last_at = greatest(c.last_at, $2)
         RETURNING last_seq, last_at",
    )
    .bind(channel.as_str())
    .bind(now)
    .fetch_one(db)
    .await?)
}

/// The channel that a message is in, before anyone knows whether the caller may
/// see it. Check that next. A message never moves.
async fn channel_of(db: &mut PgConnection, message: &Id) -> Result<Id> {
    let channel = sqlx::query_scalar("SELECT channel_id FROM messages WHERE id = $1")
        .bind(message.as_str())
        .fetch_optional(db)
        .await?
        .ok_or_else(Error::not_found)?;
    stored_id(channel)
}

/// Which of these channels someone may read, and hears of in the way that `enough` asks for.
/// It agrees with [`reads`], and with `unread::counts`. For more than a few channels this
/// asks once for all that they see, instead of four times for each.
async fn may_follow(
    db: &mut PgConnection,
    user: &Id,
    keys: &[String],
    now: i64,
    enough: fn(Permissions) -> bool,
) -> Result<Vec<bool>> {
    let seen: HashMap<Id, Permissions> = access::visible_channels(db, user, now)
        .await?
        .into_iter()
        .collect();
    let may = |key: &String| {
        let permissions = Id::new(key.as_str()).and_then(|id| seen.get(&id).copied());
        permissions.is_some_and(|own| own.has(Permission::ReadHistory) && enough(own))
    };
    Ok(keys.iter().map(may).collect())
}

/// Refuses a query or stream of someone who can't read the channel now.
async fn reads(db: &mut PgConnection, user: &Id, channel: &Id, now: i64) -> Result<()> {
    let scope = Scope::Channel(channel.clone());
    allowed(db, user, Permission::ReadHistory, &scope, now).await?;
    Ok(())
}
