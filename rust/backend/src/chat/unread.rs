//! What someone has read, and what they haven't. Only the mark is stored. The
//! counts are read from the messages each time, so an edit, a deletion or a
//! lost right can't leave a wrong number behind.
use super::mentions::names;
use crate::{
    Answer, Ctx, Error, Handle, Result, View,
    access::{
        Permission, Permissions, Scope, allowed, readable_channels, require, visible_channels,
    },
    notifications, stored_id,
};
use aulora_api::{
    Id,
    chat::{Head, Heads, MAX_CHANNELS, MAX_COUNT, MarkRead, ReadMark, Unread, UnreadCounts},
};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::HashSet;

/// Reading marks and counts ask for both, as 1.x did for the first.
const COUNTED: [Permission; 2] = [Permission::ViewChannel, Permission::ReadHistory];

pub(super) fn counted(permissions: Permissions) -> bool {
    COUNTED
        .iter()
        .all(|permission| permissions.has(*permission))
}

/// Refuses whoever has no counts in this channel.
pub(super) async fn counts(db: &mut PgConnection, user: &Id, channel: &Id, now: i64) -> Result<()> {
    let scope = Scope::Channel(channel.clone());
    let member = allowed(db, user, Permission::ReadHistory, &scope, now).await?;
    if counted(member.permissions) {
        Ok(())
    } else {
        Err(Error::denied())
    }
}

/// Tells the other devices of the same account.
pub(super) fn told(ctx: &mut Ctx, user: &Id, kind: &'static str, mark: Option<ReadMark>) {
    let data = mark.map_or_else(|| json!({}), |mark| json!({"id": mark.id, "seq": mark.seq}));
    ctx.emit(format!("user:{user}"), kind, data);
}

/// Up to where someone has read. Zero if they never did.
pub(super) async fn mark(db: &mut PgConnection, user: &Id, channel: &Id) -> Result<i64> {
    let seq =
        sqlx::query_scalar("SELECT seq FROM read_states WHERE user_id = $1 AND channel_id = $2")
            .bind(user.as_str())
            .bind(channel.as_str())
            .fetch_optional(db)
            .await?;
    Ok(seq.unwrap_or(0))
}

impl Handle for MarkRead {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let scope = Scope::Channel(self.channel.clone());
        let member = require(ctx.db(), &user, Permission::ReadHistory, &scope, now).await?;
        if !counted(member.permissions) {
            return Err(Error::denied());
        }
        // Never past the last message, or the next ones would count as read.
        // Never back either, because an older device may still report.
        let seq: Option<i64> = sqlx::query_scalar(
            "INSERT INTO read_states AS r (user_id, channel_id, seq)
             SELECT $1, channel_id, least($3, last_seq) FROM chat_channels
             WHERE channel_id = $2 AND $3 > 0
             ON CONFLICT (user_id, channel_id) DO UPDATE SET seq = excluded.seq
             WHERE r.seq < excluded.seq RETURNING seq",
        )
        .bind(user.as_str())
        .bind(self.channel.as_str())
        .bind(self.seq)
        .fetch_optional(ctx.db())
        .await?;
        if let Some(seq) = seq {
            let mark = ReadMark {
                id: self.channel,
                seq,
            };
            told(ctx, &user, "read", Some(mark));
            notifications::read(ctx).await?;
        }
        Ok(())
    }
}

type Row = (
    String,
    i64,
    i64,
    i64,
    i64,
    i64,
    Option<i64>,
    Option<i64>,
    Option<String>,
    i64,
);

/// The counts of channels that the caller has already checked, in their order.
/// Each count stops at [`MAX_COUNT`] and reads only what isn't read yet.
///
/// `@everyone` counts for those who were there: in the workspace, and in the
/// channel if it is private.
pub(super) async fn load(
    db: &mut PgConnection,
    user: &Id,
    channels: &[String],
) -> Result<Vec<Unread>> {
    sqlx::query_as::<_, Row>(
        "SELECT c.id, r.seq,
            (SELECT count(*) FROM (SELECT 1 FROM messages m
                WHERE m.channel_id = c.id AND m.seq > r.seq AND m.thread_id IS NULL
                AND m.deleted_at IS NULL AND m.system_kind IS NULL AND m.author_id <> $1
                LIMIT $3) x),
            (SELECT count(*) FROM (SELECT 1 FROM message_mentions n
                WHERE n.user_id = $1 AND n.channel_id = c.id AND n.seq > r.seq
                AND n.thread_id = n.message_id LIMIT $3) x),
            (SELECT count(*) FROM (SELECT 1 FROM messages m
                WHERE m.channel_id = c.id AND m.seq > r.seq AND m.author_id <> $1
                AND (m.mention_everyone OR m.mention_here) AND m.deleted_at IS NULL
                AND m.created_at >= j.at AND NOT EXISTS (SELECT 1 FROM message_mentions n
                    WHERE n.message_id = m.id AND n.user_id = $1) LIMIT $3) x),
            (SELECT count(*) FROM (SELECT 1 FROM thread_participants p
                JOIN messages m ON m.id = p.thread_id AND m.reply_count > 0
                WHERE p.user_id = $1 AND p.channel_id = c.id AND p.following
                AND p.mentioned_seq > p.seen_seq LIMIT $3) x),
            last.created_at, last.seq, last.author_id,
            coalesce((SELECT head FROM stream_heads WHERE stream = 'activity:' || c.id), 0)
         FROM unnest($2::text[]) WITH ORDINALITY AS w(id, place)
         JOIN channels c ON c.id = w.id
         CROSS JOIN LATERAL (SELECT coalesce((SELECT seq FROM read_states
            WHERE user_id = $1 AND channel_id = c.id), 0) AS seq) r
         CROSS JOIN LATERAL (SELECT coalesce(greatest(
            (SELECT joined_at FROM members WHERE user_id = $1),
            CASE WHEN c.private OR c.dm_key IS NOT NULL THEN (SELECT joined_at
                FROM channel_members WHERE channel_id = c.id AND user_id = $1) END), 0) AS at) j
         LEFT JOIN LATERAL (SELECT m.created_at, m.seq, m.author_id FROM messages m
            WHERE m.channel_id = c.id AND m.thread_id IS NULL AND m.deleted_at IS NULL
            AND m.system_kind IS NULL ORDER BY m.seq DESC LIMIT 1) last ON true
         ORDER BY w.place",
    )
    .bind(user.as_str())
    .bind(channels)
    .bind(i64::from(MAX_COUNT))
    .fetch_all(db)
    .await?
    .into_iter()
    .map(
        |(channel, read, unread, named, mass, threads, last_at, last_seq, last_author, cursor)| {
            // None of them is above the limit of the query.
            let small = |count: i64| u32::try_from(count).unwrap_or(MAX_COUNT).min(MAX_COUNT);
            Ok(Unread {
                channel: stored_id(channel)?,
                read,
                unread: small(unread),
                mentions: small(named + mass),
                mass_mentions: small(mass),
                threads: small(threads),
                last_at,
                last_seq,
                last_author: last_author.map(stored_id).transpose()?,
                cursor,
            })
        },
    )
    .collect()
}

impl Answer for Heads {
    async fn run(self, view: &mut View) -> Result<Vec<Head>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let channels = readable_channels(view.db(), &user, now).await?;
        sqlx::query_as::<_, (String, i64)>(
            "SELECT w.id, coalesce(h.head, 0) FROM unnest($1::text[]) AS w(id)
             LEFT JOIN stream_heads h ON h.stream = 'chat:' || w.id",
        )
        .bind(names(&channels))
        .fetch_all(view.db())
        .await?
        .into_iter()
        .map(|(channel, head)| {
            let channel = stored_id(channel)?;
            Ok(Head { channel, head })
        })
        .collect()
    }
}

impl Answer for UnreadCounts {
    async fn run(self, view: &mut View) -> Result<Vec<Unread>> {
        if self.channels.len() > MAX_CHANNELS {
            return Err(Error::invalid("That's too many channels at once."));
        }
        let (user, now) = (view.caller.user.clone(), view.now);
        let seen: HashSet<Id> = visible_channels(view.db(), &user, now)
            .await?
            .into_iter()
            .filter(|(_, permissions)| counted(*permissions))
            .map(|(channel, _)| channel)
            .collect();
        let mut wanted = Vec::new();
        for channel in self.channels {
            if seen.contains(&channel) && !wanted.contains(&channel) {
                wanted.push(channel);
            }
        }
        load(view.db(), &user, &names(&wanted)).await
    }
}
