//! One thread, and the list of threads that someone follows.
use super::{
    channel_of,
    history::limit,
    mentions::names,
    reads,
    store::{self, Line, Stored},
    unread::told,
};
use crate::{
    Answer, Ctx, Error, Handle, Result, View,
    access::{Permission, Scope, readable_channels, require},
    notifications,
};
use aulora_api::{
    Id,
    access::Cursor,
    chat::{
        FollowThread, Followed, GetLooseReplies, GetThread, LooseReplies, SeeThread, SeeThreads,
        ThreadCursor, ThreadPage, ThreadView, Threads,
    },
};
use sqlx::PgConnection;
use std::collections::HashMap;

const PAGE: usize = 50;
/// How many messages of a channel are looked through for replies.
const LOOK_BACK: i64 = 1_000;

impl Answer for GetThread {
    async fn run(self, view: &mut View) -> Result<ThreadView> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let channel = channel_of(view.db(), &self.thread).await?;
        reads(view.db(), &user, &channel, now).await?;
        let root = Stored::one(view.db(), &self.thread).await?;
        // The first message can be deleted. What others replied stays.
        let root = root
            .filter(|root| root.thread.is_none())
            .ok_or_else(Error::not_found)?;
        let line = Line::Thread(&self.thread);
        let limit = limit(self.limit);
        let replies = store::window(&state, view.db(), &user, &line, self.from, limit).await?;
        let mut root = store::messages(&state, view.db(), &user, vec![root]).await?;
        let following: Option<bool> = sqlx::query_scalar(
            "SELECT following FROM thread_participants WHERE thread_id = $1 AND user_id = $2",
        )
        .bind(self.thread.as_str())
        .bind(user.as_str())
        .fetch_optional(view.db())
        .await?;
        Ok(ThreadView {
            root: root.pop().ok_or_else(Error::not_found)?,
            replies,
            following: following.unwrap_or(false),
        })
    }
}

type Row = (String, i64, bool, bool);

impl Answer for Threads {
    async fn run(self, view: &mut View) -> Result<ThreadPage> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        // Asked again each time. Someone who can't read a channel any more
        // doesn't find its threads here either.
        let readable = readable_channels(view.db(), &user, now).await?;
        let before = self.before.map(|c| (c.mentioned, c.last.at, c.last.id));
        let (mentioned, at, id) = match before {
            Some((mentioned, at, id)) => (Some(mentioned), Some(at), Some(id)),
            None => (None, None, None),
        };
        let mut rows = sqlx::query_as::<_, Row>(
            "SELECT id, last_reply_at, mentioned, replied FROM (
                SELECT m.id, coalesce(m.last_reply_at, m.created_at) AS last_reply_at,
                    p.mentioned_seq > p.seen_seq AS mentioned, p.replied
                FROM thread_participants p JOIN messages m ON m.id = p.thread_id
                WHERE p.user_id = $1 AND p.following AND m.reply_count > 0
                    AND m.channel_id = ANY($2)
             ) mine WHERE $3::boolean IS NULL OR (mentioned, last_reply_at, id) < ($3, $4, $5)
             ORDER BY mentioned DESC, last_reply_at DESC, id DESC LIMIT $6",
        )
        .bind(user.as_str())
        .bind(names(&readable))
        .bind(mentioned)
        .bind(at)
        .bind(id)
        .bind(PAGE as i64 + 1)
        .fetch_all(view.db())
        .await?;
        let more = rows.len() > PAGE;
        rows.truncate(PAGE);
        let next = rows
            .last()
            .filter(|_| more)
            .map(|(id, at, mentioned, _)| ThreadCursor {
                mentioned: *mentioned,
                last: Cursor {
                    at: *at,
                    id: id.clone(),
                },
            });
        let wanted: Vec<String> = rows.iter().map(|row| row.0.clone()).collect();
        let roots = Stored::many(view.db(), &wanted).await?;
        let roots = store::messages(&state, view.db(), &user, roots).await?;
        let mut roots: HashMap<String, _> = roots
            .into_iter()
            .map(|root| (root.id.to_string(), root))
            .collect();
        let items = rows.into_iter().filter_map(|(id, _, mentioned, replied)| {
            Some(Followed {
                root: roots.remove(&id)?,
                mentioned,
                replied,
            })
        });
        Ok(ThreadPage {
            items: items.collect(),
            next,
        })
    }
}

impl Answer for GetLooseReplies {
    async fn run(self, view: &mut View) -> Result<LooseReplies> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        reads(view.db(), &user, &self.channel, now).await?;
        // First this, so that nothing can come between the two.
        let last: Option<i64> =
            sqlx::query_scalar("SELECT last_seq FROM chat_channels WHERE channel_id = $1")
                .bind(self.channel.as_str())
                .fetch_optional(view.db())
                .await?;
        let seq = last.unwrap_or(0);
        let Some(after) = self.after else {
            return Ok(LooseReplies {
                messages: vec![],
                seq,
            });
        };
        let after = after.max(seq - LOOK_BACK);
        let mut rows = Stored::loose(view.db(), &user, &self.channel, after, PAGE as i64).await?;
        rows.reverse();
        let seq = rows.last().map_or(seq, |row| row.seq.max(seq));
        Ok(LooseReplies {
            messages: store::messages(&state, view.db(), &user, rows).await?,
            seq,
        })
    }
}

/// Opens a command on a thread that the caller can read.
async fn enter(ctx: &mut Ctx, thread: &Id) -> Result<(Id, Id)> {
    let (user, now) = (ctx.user()?, ctx.now);
    let channel = channel_of(ctx.db(), thread).await?;
    let scope = Scope::Channel(channel.clone());
    require(ctx.db(), &user, Permission::ReadHistory, &scope, now).await?;
    Ok((user, channel))
}

impl Handle for SeeThreads {
    /// These marks are the caller's own and tell nobody anything, so this needs
    /// no right in the channels.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let user = ctx.user()?;
        let seen = sqlx::query(
            "UPDATE thread_participants p SET seen_seq = p.mentioned_seq FROM messages m
             WHERE p.user_id = $1 AND p.mentioned_seq > p.seen_seq
             AND m.id = p.thread_id AND m.last_reply_at <= $2",
        )
        .bind(user.as_str())
        .bind(self.until)
        .execute(ctx.db())
        .await?;
        if seen.rows_affected() > 0 {
            told(ctx, &user, "threads", None);
            notifications::read(ctx).await?;
        }
        Ok(())
    }
}

impl Handle for SeeThread {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, channel) = enter(ctx, &self.thread).await?;
        // Nobody can look ahead of what has been written.
        let seen = sqlx::query(
            "UPDATE thread_participants SET seen_seq = least($3,
                (SELECT last_seq FROM chat_channels WHERE channel_id = $4))
             WHERE thread_id = $1 AND user_id = $2 AND seen_seq < least($3,
                (SELECT last_seq FROM chat_channels WHERE channel_id = $4))",
        )
        .bind(self.thread.as_str())
        .bind(user.as_str())
        .bind(self.seq)
        .bind(channel.as_str())
        .execute(ctx.db())
        .await?;
        if seen.rows_affected() > 0 {
            told(ctx, &user, "threads", None);
            notifications::read(ctx).await?;
        }
        Ok(())
    }
}

impl Handle for FollowThread {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, _) = enter(ctx, &self.thread).await?;
        let done = sqlx::query(
            "INSERT INTO thread_participants (thread_id, user_id, channel_id, following)
             SELECT id, $2, channel_id, $3 FROM messages WHERE id = $1 AND thread_id IS NULL
             ON CONFLICT (thread_id, user_id) DO UPDATE SET following = $3",
        )
        .bind(self.thread.as_str())
        .bind(user.as_str())
        .bind(self.following)
        .execute(ctx.db())
        .await?;
        if done.rows_affected() == 0 {
            return Err(Error::not_found());
        }
        told(ctx, &user, "threads", None);
        Ok(())
    }
}

/// Whether each of these people follows a thread. Whoever has nothing to do with it isn't
/// among them.
pub(crate) async fn followers(
    db: &mut PgConnection,
    thread: &Id,
    people: &[String],
) -> Result<HashMap<String, bool>> {
    let users: Vec<(String, bool)> = sqlx::query_as(
        "SELECT user_id, following FROM thread_participants
         WHERE thread_id = $1 AND user_id = ANY($2)",
    )
    .bind(thread.as_str())
    .bind(people)
    .fetch_all(db)
    .await?;
    Ok(users.into_iter().collect())
}
