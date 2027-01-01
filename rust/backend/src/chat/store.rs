//! Reads messages and builds what one reader sees of them.
use super::hook::Posted;
use crate::{Error, Result, State, stored_id};
use aulora_api::{
    Id,
    chat::{Anchor, Mentions, Message, Quote, Reaction, Replies, System, Window},
};
use aulora_crypto::{Context, scope};
use sqlx::{AssertSqlSafe, FromRow, PgConnection, Row, postgres::PgRow};
use std::collections::{HashMap, HashSet};

/// People on one message that a reader gets by name. Someone who mentions more
/// still reaches them all.
const SHOWN_PEOPLE: usize = 100;
const COLUMNS: &str = "m.id, m.channel_id, m.seq, m.author_id, m.created_at, m.body, m.thread_id,
    m.reply_to, m.attachments, m.mention_users, m.mention_roles, m.mention_channels,
    m.mention_categories, m.mention_everyone, m.mention_here, m.edited_at, m.deleted_at,
    m.pinned_at, m.system_kind, m.system_target, m.reply_count, m.last_reply_at, m.repliers";

pub(super) struct Stored {
    pub id: String,
    pub channel: String,
    pub seq: i64,
    pub author: String,
    pub at: i64,
    body: Option<String>,
    pub thread: Option<String>,
    reply_to: Option<String>,
    attachments: Vec<String>,
    users: Vec<String>,
    roles: Vec<String>,
    channels: Vec<String>,
    categories: Vec<String>,
    everyone: bool,
    here: bool,
    edited_at: Option<i64>,
    pub deleted_at: Option<i64>,
    pub pinned_at: Option<i64>,
    pub system_kind: Option<String>,
    system_target: Option<String>,
    reply_count: i32,
    last_reply_at: Option<i64>,
    repliers: Vec<String>,
}

impl FromRow<'_, PgRow> for Stored {
    fn from_row(row: &PgRow) -> sqlx::Result<Self> {
        Ok(Self {
            id: row.try_get("id")?,
            channel: row.try_get("channel_id")?,
            seq: row.try_get("seq")?,
            author: row.try_get("author_id")?,
            at: row.try_get("created_at")?,
            body: row.try_get("body")?,
            thread: row.try_get("thread_id")?,
            reply_to: row.try_get("reply_to")?,
            attachments: row.try_get("attachments")?,
            users: row.try_get("mention_users")?,
            roles: row.try_get("mention_roles")?,
            channels: row.try_get("mention_channels")?,
            categories: row.try_get("mention_categories")?,
            everyone: row.try_get("mention_everyone")?,
            here: row.try_get("mention_here")?,
            edited_at: row.try_get("edited_at")?,
            deleted_at: row.try_get("deleted_at")?,
            pinned_at: row.try_get("pinned_at")?,
            system_kind: row.try_get("system_kind")?,
            system_target: row.try_get("system_target")?,
            reply_count: row.try_get("reply_count")?,
            last_reply_at: row.try_get("last_reply_at")?,
            repliers: row.try_get("repliers")?,
        })
    }
}

fn ids(list: Vec<String>) -> Result<Vec<Id>> {
    list.into_iter().map(stored_id).collect()
}

fn system(kind: Option<String>, target: Option<String>) -> Result<Option<System>> {
    let target = target.map(stored_id).transpose()?;
    Ok(kind.map(|kind| System { kind, target }))
}

pub(super) fn seal(state: &State, channel: &Id, body: &str) -> Result<String> {
    let sealed = state
        .keys()
        .seal_string(&Context::message(channel.as_str()), body);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

/// An emoji is bound to its message, as in 1.x.
pub(super) fn emoji_context(message: &str) -> Context {
    Context::new(scope::REACTION).record(message)
}

/// `None` if it can't be opened. One damaged text, or one under a lost key, must
/// not hide the rest of a channel.
pub(super) fn open(state: &State, context: &Context, sealed: &str) -> Option<String> {
    match state.keys().open_string(context, sealed) {
        Ok(text) => Some(text),
        Err(e) => {
            eprintln!("a stored message or reaction can't be opened: {e}");
            None
        }
    }
}

impl Stored {
    /// It doesn't check who asks.
    pub async fn one(db: &mut PgConnection, message: &Id) -> Result<Option<Self>> {
        let sql = format!("SELECT {COLUMNS} FROM messages m WHERE m.id = $1");
        Ok(sqlx::query_as(AssertSqlSafe(sql))
            .bind(message.as_str())
            .fetch_optional(db)
            .await?)
    }

    /// The same, and nobody else changes the message until the command ends.
    /// Lock a reply before the first message of its thread. Someone may still
    /// quote it meanwhile, which needs only its ID.
    pub async fn lock(db: &mut PgConnection, message: &Id) -> Result<Self> {
        let sql = format!("SELECT {COLUMNS} FROM messages m WHERE m.id = $1 FOR NO KEY UPDATE");
        sqlx::query_as(AssertSqlSafe(sql))
            .bind(message.as_str())
            .fetch_optional(db)
            .await?
            .ok_or_else(Error::not_found)
    }

    /// In no particular order. Missing ones are left out.
    pub async fn many(db: &mut PgConnection, messages: &[String]) -> Result<Vec<Self>> {
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!("SELECT {COLUMNS} FROM messages m WHERE m.id = ANY($1)");
        Ok(sqlx::query_as(AssertSqlSafe(sql))
            .bind(messages)
            .fetch_all(db)
            .await?)
    }

    /// Replies too, newest first.
    pub async fn everything(
        db: &mut PgConnection,
        channel: &Id,
        before: i64,
        limit: i64,
    ) -> Result<Vec<Self>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM messages m WHERE m.channel_id = $1 AND m.seq < $2
             ORDER BY m.seq DESC LIMIT $3"
        );
        Ok(sqlx::query_as(AssertSqlSafe(sql))
            .bind(channel.as_str())
            .bind(before)
            .bind(limit)
            .fetch_all(db)
            .await?)
    }

    /// Replies of others in threads that this person neither follows nor left, newest first.
    pub async fn loose(
        db: &mut PgConnection,
        user: &Id,
        channel: &Id,
        after: i64,
        limit: i64,
    ) -> Result<Vec<Self>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM messages m WHERE m.channel_id = $1 AND m.seq > $2
             AND m.thread_id IS NOT NULL AND m.author_id <> $3
             AND m.deleted_at IS NULL AND m.system_kind IS NULL
             AND NOT EXISTS (SELECT FROM thread_participants p
                WHERE p.thread_id = m.thread_id AND p.user_id = $3)
             ORDER BY m.seq DESC LIMIT $4"
        );
        Ok(sqlx::query_as(AssertSqlSafe(sql))
            .bind(channel.as_str())
            .bind(after)
            .bind(user.as_str())
            .bind(limit)
            .fetch_all(db)
            .await?)
    }

    /// The newest pin first.
    pub async fn pinned(
        db: &mut PgConnection,
        channel: &Id,
        before: (Option<i64>, Option<String>),
        limit: i64,
    ) -> Result<Vec<Self>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM messages m WHERE m.channel_id = $1 AND m.pinned_at IS NOT NULL
             AND ($2::bigint IS NULL OR (m.pinned_at, m.id) < ($2, $3))
             ORDER BY m.pinned_at DESC, m.id DESC LIMIT $4"
        );
        Ok(sqlx::query_as(AssertSqlSafe(sql))
            .bind(channel.as_str())
            .bind(before.0)
            .bind(before.1)
            .bind(limit)
            .fetch_all(db)
            .await?)
    }

    /// Which text it has: see [`Message::revision`].
    pub fn revision(&self) -> i64 {
        self.edited_at.unwrap_or(0)
    }
    /// Whether it has just this text.
    pub fn says(&self, state: &State, body: &str) -> bool {
        let context = Context::message(self.channel.as_str());
        let sealed = self.body.as_deref();
        sealed
            .and_then(|sealed| open(state, &context, sealed))
            .as_deref()
            == Some(body)
    }
    pub fn has_attachments(&self) -> bool {
        !self.attachments.is_empty()
    }
    pub fn has_replies(&self) -> bool {
        self.reply_count > 0
    }

    pub fn posted(self, state: &State, people: Vec<String>) -> Result<Posted> {
        let body = self
            .body
            .and_then(|sealed| open(state, &Context::message(self.channel.as_str()), &sealed));
        Ok(Posted {
            id: stored_id(self.id)?,
            channel: stored_id(self.channel)?,
            seq: self.seq,
            at: self.at,
            author: stored_id(self.author)?,
            body: body.unwrap_or_default(),
            thread: self.thread.map(stored_id).transpose()?,
            reply_to: self.reply_to.map(stored_id).transpose()?,
            attachments: ids(self.attachments)?,
            people: ids(people)?,
            channels: ids(self.channels)?,
            categories: ids(self.categories)?,
            everyone: self.everyone,
            here: self.here,
            system: system(self.system_kind, self.system_target)?,
        })
    }
}

/// The timeline of a channel without its threads, or one thread.
pub(super) enum Line<'a> {
    Channel(&'a Id),
    Thread(&'a Id),
}

/// Up to `limit` messages on one side of a place, nearest first, and whether
/// there are more. With a limit of zero only the second is of interest.
async fn side(
    db: &mut PgConnection,
    line: &Line<'_>,
    older: bool,
    from: i64,
    limit: usize,
) -> Result<(Vec<Stored>, bool)> {
    let (scope, id) = match line {
        Line::Channel(id) => ("m.channel_id = $1 AND m.thread_id IS NULL", id),
        Line::Thread(id) => ("m.thread_id = $1", id),
    };
    let (compare, order) = if older { ("<", "DESC") } else { (">", "ASC") };
    let sql = format!(
        "SELECT {COLUMNS} FROM messages m WHERE {scope} AND m.seq {compare} $2
         ORDER BY m.seq {order} LIMIT $3"
    );
    let mut rows: Vec<Stored> = sqlx::query_as(AssertSqlSafe(sql))
        .bind(id.as_str())
        .bind(from)
        .bind(limit as i64 + 1)
        .fetch_all(db)
        .await?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    Ok((rows, more))
}

/// It doesn't check whether the reader may see the line.
pub(super) async fn window(
    state: &State,
    db: &mut PgConnection,
    reader: &Id,
    line: &Line<'_>,
    from: Anchor,
    limit: usize,
) -> Result<Window> {
    let (before, after) = match from {
        Anchor::Oldest => ((i64::MIN, 0), (i64::MIN, limit)),
        Anchor::Newest => ((i64::MAX, limit), (i64::MAX, 0)),
        Anchor::Before(seq) => ((seq, limit), (seq.saturating_sub(1), 0)),
        Anchor::After(seq) => ((seq.saturating_add(1), 0), (seq, limit)),
        Anchor::Around(seq) => {
            let half = limit / 2;
            ((seq, half), (seq.saturating_sub(1), limit - half))
        }
    };
    let (mut rows, older) = side(db, line, true, before.0, before.1).await?;
    let (following, newer) = side(db, line, false, after.0, after.1).await?;
    rows.reverse();
    rows.extend(following);
    Ok(Window {
        messages: messages(state, db, reader, rows).await?,
        older,
        newer,
    })
}

type ReactionRow = (String, String, i64, bool, Vec<String>);

/// The messages as this reader sees them, in the same order. The number of
/// queries doesn't grow with the messages.
pub(super) async fn messages(
    state: &State,
    db: &mut PgConnection,
    reader: &Id,
    rows: Vec<Stored>,
) -> Result<Vec<Message>> {
    let shown: Vec<String> = rows
        .iter()
        .filter(|row| row.deleted_at.is_none())
        .map(|row| row.id.clone())
        .collect();
    if shown.is_empty() {
        let nothing = Around::default();
        return rows
            .into_iter()
            .map(|row| row.show(state, &nothing))
            .collect();
    }
    let around = Around {
        quotes: quotes(state, db, &rows).await?,
        naming: sqlx::query_scalar::<_, String>(
            "SELECT message_id FROM message_mentions WHERE user_id = $1 AND message_id = ANY($2)",
        )
        .bind(reader.as_str())
        .bind(&shown)
        .fetch_all(&mut *db)
        .await?
        .into_iter()
        .collect(),
        reactions: reactions(state, db, reader, &shown).await?,
    };
    rows.into_iter()
        .map(|row| row.show(state, &around))
        .collect()
}

/// These messages as `reader` sees them, in no particular order. It doesn't check
/// whether they may read them.
pub(crate) async fn messages_for(
    state: &State,
    db: &mut PgConnection,
    reader: &Id,
    wanted: &[String],
) -> Result<Vec<Message>> {
    let rows = Stored::many(db, wanted).await?;
    messages(state, db, reader, rows).await
}

/// What belongs to the messages of one batch, by message.
#[derive(Default)]
struct Around {
    quotes: HashMap<String, Quote>,
    naming: HashSet<String>,
    reactions: HashMap<String, Vec<Reaction>>,
}

async fn quotes(
    state: &State,
    db: &mut PgConnection,
    rows: &[Stored],
) -> Result<HashMap<String, Quote>> {
    let wanted: Vec<&str> = rows
        .iter()
        .filter_map(|row| row.reply_to.as_deref())
        .collect();
    if wanted.is_empty() {
        return Ok(HashMap::new());
    }
    sqlx::query_as::<_, (String, String, String, Option<String>)>(
        "SELECT id, channel_id, author_id, body FROM messages WHERE id = ANY($1)",
    )
    .bind(wanted)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(id, channel, author, body)| {
        let body = body.and_then(|sealed| open(state, &Context::message(channel), &sealed));
        let quote = Quote {
            id: stored_id(id.clone())?,
            author: stored_id(author)?,
            excerpt: body.map(|text| text.chars().take(Quote::EXCERPT).collect()),
        };
        Ok((id, quote))
    })
    .collect()
}

async fn reactions(
    state: &State,
    db: &mut PgConnection,
    reader: &Id,
    messages: &[String],
) -> Result<HashMap<String, Vec<Reaction>>> {
    let rows = sqlx::query_as::<_, ReactionRow>(
        "SELECT e.message_id, e.emoji, r.count, r.mine, r.users
         FROM reaction_emojis e CROSS JOIN LATERAL (
            SELECT count(*) AS count, coalesce(bool_or(user_id = $2), false) AS mine,
                coalesce((array_agg(user_id ORDER BY created_at, id))[1:3], '{}') AS users
            FROM reactions WHERE emoji_id = e.id
         ) r WHERE e.message_id = ANY($1) AND r.count > 0 ORDER BY e.created_at, e.id",
    )
    .bind(messages)
    .bind(reader.as_str())
    .fetch_all(db)
    .await?;
    let mut found: HashMap<String, Vec<Reaction>> = HashMap::new();
    for (message, sealed, count, mine, users) in rows {
        let Some(emoji) = open(state, &emoji_context(&message), &sealed) else {
            continue;
        };
        found.entry(message).or_default().push(Reaction {
            emoji,
            count: u32::try_from(count).unwrap_or(u32::MAX),
            mine,
            users: ids(users)?,
        });
    }
    Ok(found)
}

impl Stored {
    fn show(mut self, state: &State, around: &Around) -> Result<Message> {
        let body = self
            .body
            .and_then(|sealed| open(state, &Context::message(self.channel.as_str()), &sealed));
        self.users.truncate(SHOWN_PEOPLE);
        let replies = match self.last_reply_at {
            Some(last_at) if self.reply_count > 0 => Some(Replies {
                count: u32::try_from(self.reply_count).unwrap_or(0),
                last_at,
                people: ids(self.repliers)?,
            }),
            _ => None,
        };
        Ok(Message {
            channel: stored_id(self.channel)?,
            seq: self.seq,
            author: stored_id(self.author)?,
            at: self.at,
            body,
            thread: self.thread.map(stored_id).transpose()?,
            reply_to: self.reply_to.and_then(|id| around.quotes.get(&id).cloned()),
            attachments: ids(self.attachments)?,
            mentions: Mentions {
                users: ids(self.users)?,
                roles: ids(self.roles)?,
                channels: ids(self.channels)?,
                categories: ids(self.categories)?,
                everyone: self.everyone,
                here: self.here,
            },
            mentions_me: around.naming.contains(&self.id),
            reactions: around.reactions.get(&self.id).cloned().unwrap_or_default(),
            replies,
            edited_at: self.edited_at,
            deleted_at: self.deleted_at,
            pinned_at: self.pinned_at,
            system: system(self.system_kind, self.system_target)?,
            id: stored_id(self.id)?,
        })
    }
}
