//! Writing messages: what people send, and what other features post.
use super::{
    archived, counts_changed, hold,
    hook::{self, Happening, Posted},
    mentions::{self, Named, names},
    message_changed, next_place, store,
};
use crate::{
    Ctx, Error, Handle, Result,
    access::{Permission, Scope, require},
    limit,
};
use aulora_api::{
    Code, Id,
    chat::{MAX_ATTACHMENTS, MAX_BODY, SendMessage, Sent, System},
};
use sqlx::PgConnection;
use std::collections::HashSet;

/// A text can be empty if something is attached. Only a new message is held to
/// the number of attachments.
pub(super) fn check_body(body: &str, attached: bool) -> Result<()> {
    if body.encode_utf16().count() > MAX_BODY {
        return Err(Error::invalid(format!(
            "A message can have at most {MAX_BODY} characters."
        )));
    }
    let blank = body.chars().all(|c| c.is_whitespace() || c == '\u{feff}');
    if blank && !attached {
        return Err(Error::invalid("A message can't be empty."));
    }
    Ok(())
}

/// 30 messages in 10 seconds, unless the operator says otherwise.
async fn throttle(ctx: &mut Ctx, author: &Id) -> Result<()> {
    let state = ctx.state.clone();
    let setting = |name: &str, default: u32| {
        let value = state.env().get(name);
        let value = value.and_then(|value| value.parse::<u32>().ok());
        value.filter(|value| *value > 0).unwrap_or(default)
    };
    let count = setting("SEND_RATE_LIMIT", 30);
    let window = setting("SEND_RATE_WINDOW_MS", 10_000);
    let per_minute = u64::from(count) * 60_000 / u64::from(window);
    let per_minute = u32::try_from(per_minute).unwrap_or(u32::MAX).max(1);
    let now = ctx.now;
    limit::take(
        ctx.db(),
        now,
        &format!("chat.send:{author}"),
        count,
        per_minute,
    )
    .await
}

fn denied(message: &str) -> Error {
    Error::new(Code::Denied, message)
}

impl Handle for SendMessage {
    async fn run(self, ctx: &mut Ctx) -> Result<Sent> {
        let author = ctx.user()?;
        send(ctx, &author, self).await
    }
}

/// Sends a message with the rights of `author`, checked here. Bots that aren't
/// signed in themselves can use this.
pub(crate) async fn send(ctx: &mut Ctx, author: &Id, message: SendMessage) -> Result<Sent> {
    let SendMessage {
        channel,
        body,
        thread,
        reply_to,
        attachments,
        mentions,
    } = message;
    let now = ctx.now;
    let scope = Scope::Channel(channel.clone());
    let member = require(ctx.db(), author, Permission::SendMessages, &scope, now).await?;
    check_body(&body, !attachments.is_empty())?;
    if !attachments.is_empty() {
        hook::takes_attachments(&ctx.state)?;
        if !member.has(Permission::AttachFiles) {
            return Err(denied("You can't attach files here."));
        }
        if attachments.len() > MAX_ATTACHMENTS {
            return Err(Error::invalid(format!(
                "A message can have at most {MAX_ATTACHMENTS} attachments."
            )));
        }
        if attachments.iter().collect::<HashSet<_>>().len() != attachments.len() {
            return Err(Error::invalid("An attachment is listed twice."));
        }
    }
    if thread.is_some() && !member.has(Permission::SendInThreads) {
        return Err(denied("You can't reply in threads here."));
    }
    throttle(ctx, author).await?;
    let named =
        mentions::resolve(ctx, &member, &channel, &body, thread.is_some(), mentions).await?;
    if let Some(id) = &thread {
        hold(ctx.db(), &channel).await?;
        let root = store::Stored::lock(ctx.db(), id).await?;
        if root.channel != channel.as_str() || root.deleted_at.is_some() {
            return Err(Error::not_found());
        }
        if root.thread.is_some() {
            return Err(Error::invalid("A reply can't have a thread of its own."));
        }
        if !root.has_replies() && !member.has(Permission::CreateThreads) {
            return Err(denied("You can't start threads here."));
        }
    }
    if let Some(id) = &reply_to {
        sqlx::query("SELECT 1 FROM messages WHERE id = $1 AND channel_id = $2")
            .bind(id.as_str())
            .bind(channel.as_str())
            .fetch_optional(ctx.db())
            .await?
            .ok_or_else(Error::not_found)?;
    }
    let draft = Draft {
        author: author.clone(),
        channel,
        body,
        thread,
        reply_to,
        attachments,
        named,
        system: None,
    };
    write(ctx, draft).await
}

/// What another feature writes into a channel.
#[allow(dead_code)] // For webhooks, calls and meetings.
pub(crate) enum Post {
    /// A text of an author that isn't a member, such as a webhook. It names
    /// nobody, whatever it says.
    Text(String),
    /// A line that the clients draw from its kind and target.
    Line(System),
}

/// Posts without asking whether `author` may. The caller has done that. It only
/// refuses a channel that is gone or archived. `author` needs a row in `users`.
///
/// Call `access::require` before this if you need it at all, never after.
#[allow(dead_code)] // For webhooks, calls and meetings.
pub(crate) async fn post(ctx: &mut Ctx, author: &Id, channel: &Id, post: Post) -> Result<Sent> {
    // The channel can't be archived or removed until the commit.
    let closed: Option<bool> =
        sqlx::query_scalar("SELECT archived FROM channels WHERE id = $1 FOR SHARE")
            .bind(channel.as_str())
            .fetch_optional(ctx.db())
            .await?;
    match closed {
        None => return Err(Error::not_found()),
        Some(true) => return Err(archived()),
        Some(false) => {}
    }
    let (body, system) = match post {
        Post::Text(body) => {
            check_body(&body, false)?;
            (body, None)
        }
        Post::Line(system) => (String::new(), Some(system)),
    };
    write_line(ctx, author, channel, body, system).await
}

/// A message without mentions, thread or attachments.
pub(super) async fn write_line(
    ctx: &mut Ctx,
    author: &Id,
    channel: &Id,
    body: String,
    system: Option<System>,
) -> Result<Sent> {
    let draft = Draft {
        author: author.clone(),
        channel: channel.clone(),
        body,
        thread: None,
        reply_to: None,
        attachments: Vec::new(),
        named: Named::default(),
        system,
    };
    write(ctx, draft).await
}

struct Draft {
    author: Id,
    channel: Id,
    body: String,
    thread: Option<Id>,
    reply_to: Option<Id>,
    attachments: Vec<Id>,
    named: Named,
    system: Option<System>,
}

/// Stores a message that has been checked, and tells everyone.
async fn write(ctx: &mut Ctx, draft: Draft) -> Result<Sent> {
    let state = ctx.state.clone();
    let (id, now) = (ctx.new_id(), ctx.now);
    let (seq, at) = next_place(ctx.db(), &draft.channel, now).await?;
    let Named { shown, people } = draft.named;
    let sealed = store::seal(&state, &draft.channel, &draft.body)?;
    sqlx::query(
        "INSERT INTO messages (id, channel_id, seq, author_id, created_at, body, thread_id,
            reply_to, attachments, mention_users, mention_roles, mention_channels,
            mention_categories, mention_everyone, mention_here, system_kind, system_target)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
    )
    .bind(id.as_str())
    .bind(draft.channel.as_str())
    .bind(seq)
    .bind(draft.author.as_str())
    .bind(at)
    .bind(sealed)
    .bind(draft.thread.as_ref().map(Id::as_str))
    .bind(draft.reply_to.as_ref().map(Id::as_str))
    .bind(names(&draft.attachments))
    .bind(names(&shown.users))
    .bind(names(&shown.roles))
    .bind(names(&shown.channels))
    .bind(names(&shown.categories))
    .bind(shown.everyone)
    .bind(shown.here)
    .bind(draft.system.as_ref().map(|system| system.kind.as_str()))
    .bind(
        draft
            .system
            .as_ref()
            .and_then(|system| system.target.as_ref().map(Id::as_str)),
    )
    .execute(ctx.db())
    .await?;
    if !people.is_empty() {
        sqlx::query(
            "INSERT INTO message_mentions (message_id, user_id, channel_id, seq, thread_id)
             SELECT $1, u, $2, $3, $4 FROM unnest($5::text[]) u",
        )
        .bind(id.as_str())
        .bind(draft.channel.as_str())
        .bind(seq)
        .bind(draft.thread.as_ref().unwrap_or(&id).as_str())
        .bind(&people)
        .execute(ctx.db())
        .await?;
    }
    message_changed(ctx, &draft.channel, &id);
    if let Some(root) = &draft.thread {
        extend_thread(ctx.db(), root, &draft.channel, &draft.author, &id, at).await?;
        message_changed(ctx, &draft.channel, root);
    }
    counts_changed(ctx, &draft.channel);
    let people = people.into_iter().map(crate::stored_id);
    let posted = Posted {
        id: id.clone(),
        channel: draft.channel,
        seq,
        at,
        author: draft.author,
        body: draft.body,
        thread: draft.thread,
        reply_to: draft.reply_to,
        attachments: draft.attachments,
        people: people.collect::<Result<_>>()?,
        channels: shown.channels,
        categories: shown.categories,
        everyone: shown.everyone,
        here: shown.here,
        system: draft.system,
    };
    hook::tell(ctx, Happening::Posted(&posted)).await?;
    Ok(Sent { id, seq, at })
}

/// Counts a reply on the first message, and puts its author and everyone it
/// names on the thread's list. The first reply also brings those whom the first
/// message names, because before it there was no thread. A reply is the first
/// again after all others were deleted, so whoever has left the thread stays
/// away. An account that has been deleted since then never comes back this way.
async fn extend_thread(
    db: &mut PgConnection,
    root: &Id,
    channel: &Id,
    author: &Id,
    reply: &Id,
    at: i64,
) -> Result<()> {
    let count: i32 = sqlx::query_scalar(
        "UPDATE messages SET reply_count = reply_count + 1, last_reply_at = $3,
            repliers = (ARRAY[$2::text] || array_remove(repliers, $2::text))[1:4]
         WHERE id = $1 RETURNING reply_count",
    )
    .bind(root.as_str())
    .bind(author.as_str())
    .bind(at)
    .fetch_one(&mut *db)
    .await?;
    sqlx::query(
        "INSERT INTO thread_participants AS p
            (thread_id, user_id, channel_id, replied, mentioned_seq)
         SELECT $1, who.user_id, $2, bool_or(who.replied), max(who.seq) FROM (
            SELECT $3::text AS user_id, true AS replied, 0::bigint AS seq
            UNION ALL
            SELECT user_id, false, seq FROM message_mentions WHERE message_id = $4
         ) who JOIN users u ON u.id = who.user_id AND u.disabled_at IS NULL
         GROUP BY who.user_id ORDER BY who.user_id
         ON CONFLICT (thread_id, user_id) DO UPDATE SET following = true,
            replied = p.replied OR excluded.replied,
            mentioned_seq = greatest(p.mentioned_seq, excluded.mentioned_seq)",
    )
    .bind(root.as_str())
    .bind(channel.as_str())
    .bind(author.as_str())
    .bind(reply.as_str())
    .execute(&mut *db)
    .await?;
    if count == 1 {
        sqlx::query(
            "INSERT INTO thread_participants AS p (thread_id, user_id, channel_id, mentioned_seq)
             SELECT n.message_id, n.user_id, n.channel_id, n.seq FROM message_mentions n
             JOIN users u ON u.id = n.user_id AND u.disabled_at IS NULL
             WHERE n.message_id = $1 ORDER BY n.user_id
             ON CONFLICT (thread_id, user_id) DO UPDATE SET
                mentioned_seq = greatest(p.mentioned_seq, excluded.mentioned_seq)",
        )
        .bind(root.as_str())
        .execute(&mut *db)
        .await?;
    }
    // Whoever began the thread wants to know who answers. It is asked with every reply,
    // because one from 1.x doesn't have them. If they stopped following, that stays.
    sqlx::query(
        "INSERT INTO thread_participants (thread_id, user_id, channel_id)
         SELECT m.id, m.author_id, m.channel_id FROM messages m
         JOIN users u ON u.id = m.author_id AND u.disabled_at IS NULL
         WHERE m.id = $1 AND m.system_kind IS NULL
         ON CONFLICT DO NOTHING",
    )
    .bind(root.as_str())
    .execute(db)
    .await?;
    Ok(())
}
