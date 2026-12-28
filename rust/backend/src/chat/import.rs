//! Moves chat from 1.x, once. `docs/rust-redesign/import.md` has the procedure.
//!
//! A message can name another one that comes later in the export, and has its place
//! only once its whole channel is here. So all of them wait in `message_imports`.
//! Then [`Messages::part`] writes some channels at a time into `messages`, each message
//! once and complete, in a transaction that also takes them off the waiting table.
//!
//! **The plans of these statements can't rely on statistics.** The tables have just
//! been filled, and the server's role may not be allowed to analyze them.
use super::store::emoji_context;
use crate::{
    Result, State,
    import::{Check, Import, Ms, Old, Part, Reference, Target},
};
use aulora_api::Id;
use aulora_crypto::{Context, Keyring, is_sealed};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, SqlSafeStr as _, SqlStr, types::Json};
use std::collections::{HashMap, HashSet};

const FEATURE: &str = "chat";
const MESSAGES: &str = "messages";
const THREAD_GONE: &str = "the first message of its thread is gone, so it stands in the channel";
const QUOTE_GONE: &str = "the message that it quotes is gone";
/// Convex adds fractions to its times, and orders by them. No float of this
/// size has a finer one.
const STEPS: f64 = 4096.0;
/// Messages that are connected in one transaction, unless a single channel has more.
const PART: u64 = 20_000;

/// Someone whose account 1.x deleted has a row in `users` because of what they
/// wrote. Nothing personal is stored for them.
const PRESENT: &str = "NOT EXISTS (SELECT 1 FROM import_rows f WHERE f.feature = 'import'
    AND f.source = 'former' AND f.id = u.id)";

/// What `message_mentions` has to hold for these messages.
fn named(messages: &str) -> String {
    format!(
        "SELECT n.message_id, u.id AS user_id, n.channel_id, n.seq, n.thread_id
         FROM (SELECT id AS message_id, author_id, channel_id, seq,
                coalesce(thread_id, id) AS thread_id, unnest(mention_users) AS person
            FROM messages {messages}) n
         JOIN users u ON u.id = n.person WHERE u.id <> n.author_id AND {PRESENT}"
    )
}

/// Several small channels together, and a large one alone. The largest come first.
fn parts(channels: Vec<(String, u64)>) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for (channel, rows) in channels {
        match parts.last_mut() {
            Some(part) if part.rows + rows <= PART => {
                part.of.push(channel);
                part.rows += rows;
            }
            _ => parts.push(Part {
                of: vec![channel],
                rows,
            }),
        }
    }
    parts
}

/// Numbers the messages of these channels, connects them and writes them. Returns each
/// one that named something that is gone, and whether that was its thread or its quote.
///
/// **Messages are joined by their ID alone,** and the channel is compared afterwards.
/// Postgres knows that `mine` is sorted by channel. If the channel were part of the join,
/// it could merge by that, and compare each message of a channel with each other one.
///
/// A message without a thread or quote looks for itself there. With nothing to look for,
/// all of them would be alike, and a join that hashes them couldn't put any on disk.
/// `nextval` only counts, once for each row that comes out of the sort.
const PLACE: &str = "WITH mine AS MATERIALIZED (
        SELECT id, channel_id, author_id, created_at, deleted_at, thread, quote,
            row_number() OVER (PARTITION BY channel_id ORDER BY place, id) AS seq
        FROM message_imports WHERE channel_id = ANY($1)
    ), linked AS MATERIALIZED (
        SELECT m.id, m.channel_id, m.author_id, m.created_at, m.deleted_at, m.seq,
            m.thread IS NOT NULL AS in_thread, m.quote IS NOT NULL AS quotes,
            CASE WHEN m.thread IS NOT NULL AND t.channel_id = m.channel_id
                AND t.thread IS NULL THEN t.id END AS thread_id,
            CASE WHEN m.quote IS NOT NULL AND q.channel_id = m.channel_id
                THEN q.id END AS reply_to
        FROM mine m
        LEFT JOIN mine t ON t.id = coalesce(m.thread, m.id)
        LEFT JOIN mine q ON q.id = coalesce(m.quote, m.id)
    ), repliers AS (
        -- 1.x also counted replies that were deleted later.
        SELECT thread_id, author_id, count(*) AS count, max(created_at) AS last, max(seq) AS seq
        FROM linked WHERE thread_id IS NOT NULL AND deleted_at IS NULL
        GROUP BY thread_id, author_id
    ), threads AS (
        SELECT thread_id, sum(count)::integer AS count, max(last) AS last,
            (array_agg(author_id ORDER BY seq DESC))[1:4] AS people
        FROM repliers GROUP BY thread_id
    ), stored AS (
        INSERT INTO messages (id, channel_id, seq, author_id, created_at, body, thread_id,
            reply_to, attachments, mention_users, mention_channels, mention_categories,
            mention_everyone, mention_here, edited_at, deleted_at, pinned_at, system_kind,
            system_target, reply_count, last_reply_at, repliers)
        SELECT i.id, i.channel_id, l.seq + 0 * nextval('message_imports_written'),
            i.author_id, i.created_at, i.body, l.thread_id, l.reply_to, i.attachments,
            i.mention_users, i.mention_channels, i.mention_categories, i.mention_everyone,
            i.mention_here, i.edited_at, i.deleted_at, i.pinned_at, i.system_kind,
            i.system_target, coalesce(t.count, 0), t.last, coalesce(t.people, '{}')
        FROM message_imports i JOIN linked l ON l.id = i.id
        LEFT JOIN threads t ON t.thread_id = i.id
        WHERE i.channel_id = ANY($1)
        ORDER BY i.channel_id, l.seq
    )
    SELECT id, in_thread AND thread_id IS NULL, quotes AND reply_to IS NULL FROM linked
    WHERE (in_thread AND thread_id IS NULL) OR (quotes AND reply_to IS NULL)";

/// The IDs that 2.0 can read, each once and in their order.
fn ids(list: &[String]) -> Vec<&str> {
    let mut seen = HashSet::new();
    list.iter()
        .map(String::as_str)
        .filter(|id| Id::new(*id).is_some() && seen.insert(*id))
        .collect()
}

pub(super) struct Messages;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MessageRow {
    /// With its fraction.
    #[serde(rename = "_creationTime")]
    time: f64,
    channel_id: String,
    author_id: String,
    ciphertext: String,
    thread_root_id: Option<String>,
    reply_to_id: Option<String>,
    #[serde(default)]
    attachment_ids: Vec<String>,
    #[serde(default)]
    mention_user_ids: Vec<String>,
    /// Whom the author named, if `mention_user_ids` also has everyone whom
    /// `@everyone` reached.
    broadcast_direct_user_ids: Option<Vec<String>>,
    #[serde(default)]
    mention_channel_ids: Vec<String>,
    #[serde(default)]
    mention_category_ids: Vec<String>,
    mention_everyone: Option<bool>,
    mention_here: Option<bool>,
    edited_at: Option<Ms>,
    deleted_at: Option<Ms>,
    pinned_at: Option<Ms>,
    system_kind: Option<String>,
    system_target_id: Option<String>,
}

impl MessageRow {
    /// What the author wrote, or nothing if it was deleted: 1.x hid all of it
    /// from everyone.
    fn kept<'a>(&self, list: &'a [String]) -> Vec<&'a str> {
        if self.deleted_at.is_some() {
            Vec::new()
        } else {
            ids(list)
        }
    }

    fn lists(&self) -> [&[String]; 4] {
        let direct = self.broadcast_direct_user_ids.as_ref();
        [
            &self.attachment_ids,
            direct.unwrap_or(&self.mention_user_ids),
            &self.mention_channel_ids,
            &self.mention_category_ids,
        ]
    }

    /// The columns that don't depend on another message, as 2.0 has them.
    fn columns(&self, created_at: i64) -> Value {
        let live = self.deleted_at.is_none();
        let time = |at: Option<Ms>| at.filter(|_| live).map(|at| at.0);
        let [attachments, users, channels, categories] = self.lists();
        let target = self.system_target_id.as_deref();
        json!({
            "channel_id": self.channel_id,
            "author_id": self.author_id,
            "created_at": created_at,
            "attachments": self.kept(attachments),
            "mention_users": self.kept(users),
            // 1.x put everyone with the role into the list of people.
            "mention_roles": [],
            "mention_channels": self.kept(channels),
            "mention_categories": self.kept(categories),
            "mention_everyone": live && self.mention_everyone == Some(true),
            "mention_here": live && self.mention_here == Some(true),
            "edited_at": time(self.edited_at),
            "deleted_at": self.deleted_at.map(|at| at.0),
            "pinned_at": time(self.pinned_at),
            "system_kind": self.system_kind,
            "system_target": target.filter(|id| self.system_kind.is_some() && Id::new(*id).is_some()),
        })
    }
}

impl Import for Messages {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = MESSAGES;
    const WRITTEN: Option<&'static str> =
        Some("SELECT CASE WHEN is_called THEN last_value ELSE 0 END FROM message_imports_written");
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("channelId", "access", "channels"),
        Reference::person("authorId"),
    ];
    type Row = MessageRow;

    async fn store(to: &mut Target, rows: Vec<Old<MessageRow>>) -> Result<()> {
        let mut records = Vec::with_capacity(rows.len());
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let malformed = |list: &[String]| list.iter().any(|id| Id::new(id.as_str()).is_none());
            if row.deleted_at.is_none() && row.lists().into_iter().any(malformed) {
                to.unresolved(&id, "it names something that has no valid ID");
            }
            let mut record = row.columns(created_at);
            record["id"] = id.as_str().into();
            record["place"] = ((row.time * STEPS).round() as i64).into();
            // A deleted message quotes nothing, but still belongs to its thread.
            record["thread"] = json!(row.thread_root_id);
            record["quote"] = json!(row.reply_to_id.filter(|_| row.deleted_at.is_none()));
            if row.deleted_at.is_none() {
                let context = Context::message(row.channel_id.as_str());
                record["body"] = to.sealed(&id, "its text", &context, row.ciphertext)?.into();
            }
            records.push(record);
        }
        sqlx::query(
            "INSERT INTO message_imports (id, channel_id, place, thread, quote, author_id,
                created_at, body, attachments, mention_users, mention_channels,
                mention_categories, mention_everyone, mention_here, edited_at, deleted_at,
                pinned_at, system_kind, system_target)
             SELECT * FROM jsonb_to_recordset($1) AS r(id text, channel_id text, place bigint,
                thread text, quote text, author_id text, created_at bigint, body text,
                attachments text[], mention_users text[], mention_channels text[],
                mention_categories text[], mention_everyone boolean, mention_here boolean,
                edited_at bigint, deleted_at bigint, pinned_at bigint, system_kind text,
                system_target text)",
        )
        .bind(Value::Array(records))
        .execute(to.db())
        .await?;
        Ok(())
    }

    /// The channels that still wait.
    async fn parts(to: &mut Target) -> Result<Vec<Part>> {
        let channels: Vec<(String, i64)> = sqlx::query_as(
            "SELECT channel_id, count(*) FROM message_imports GROUP BY channel_id
             ORDER BY count(*) DESC, channel_id",
        )
        .fetch_all(to.db())
        .await?;
        let channels = channels.into_iter();
        Ok(parts(
            channels
                .map(|(channel, rows)| (channel, rows.unsigned_abs()))
                .collect(),
        ))
    }

    async fn part(to: &mut Target, part: Part) -> Result<()> {
        to.large_sets().await?;
        // Each statement is planned anew: a plan from when the tables were small would
        // read all of `messages` for each part.
        let lost: Vec<(String, bool, bool)> = sqlx::query_as(PLACE)
            .persistent(false)
            .bind(&part.of)
            .fetch_all(to.db())
            .await?;
        for (id, no_thread, no_quote) in lost {
            if no_thread {
                to.unresolved(&id, THREAD_GONE);
            }
            if no_quote {
                to.unresolved(&id, QUOTE_GONE);
            }
        }
        // 1.x kept a list of who takes part in a thread, but not from the beginning. All
        // of these count as seen, until [`Participants`] says otherwise.
        let people = format!(
            "WITH named AS (
                INSERT INTO message_mentions (message_id, user_id, channel_id, seq, thread_id)
                {} RETURNING user_id, channel_id, seq, thread_id
             ), replies AS MATERIALIZED (
                SELECT thread_id, channel_id, author_id FROM messages
                WHERE channel_id = ANY($1) AND thread_id IS NOT NULL
             )
             INSERT INTO thread_participants
                (thread_id, user_id, channel_id, replied, mentioned_seq, seen_seq)
             SELECT w.thread_id, u.id, w.channel_id, bool_or(w.replied), max(w.seq), max(w.seq)
             FROM (SELECT thread_id, channel_id, author_id AS user_id, true AS replied,
                    0::bigint AS seq FROM replies
                UNION ALL SELECT thread_id, channel_id, user_id, false, seq FROM named) w
             JOIN users u ON u.id = w.user_id
             WHERE {PRESENT} AND w.thread_id IN (SELECT thread_id FROM replies)
             GROUP BY w.thread_id, u.id, w.channel_id",
            named("WHERE channel_id = ANY($1)")
        );
        for sql in [
            AssertSqlSafe(people).into_sql_str(),
            SqlStr::from_static(
                "INSERT INTO chat_channels (channel_id, last_seq, last_at)
             SELECT channel_id, max(seq), max(created_at) FROM messages
             WHERE channel_id = ANY($1) GROUP BY channel_id",
            ),
            SqlStr::from_static("DELETE FROM message_imports WHERE channel_id = ANY($1)"),
        ] {
            sqlx::query(sql)
                .persistent(false)
                .bind(&part.of)
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    /// For the verification and the first hours of the server. If the role may not do
    /// this, Postgres skips it, and does it by itself a little later.
    async fn finish(to: &mut Target) -> Result<()> {
        sqlx::query("ANALYZE messages, message_mentions, thread_participants")
            .execute(to.db())
            .await?;
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<MessageRow>>) -> Result<()> {
        type Stored = (
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Value,
        );
        let wanted: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        // The rest, without what is compared here or in [`Places`].
        let stored: Vec<Stored> = sqlx::query_as(
            "SELECT id, body, thread_id, reply_to, to_jsonb(m) - ARRAY['id', 'seq', 'body',
                'thread_id', 'reply_to', 'reply_count', 'last_reply_at', 'repliers']
             FROM messages m WHERE id = ANY($1)",
        )
        .bind(&wanted)
        .fetch_all(to.db())
        .await?;
        let mut stored: HashMap<String, _> = stored
            .into_iter()
            .map(|(id, body, thread, reply, rest)| (id, (body, thread, reply, rest)))
            .collect();
        // The import said so when what a message named was gone.
        let told: Vec<(String, String)> = sqlx::query_as(
            "SELECT row_id, message FROM import_notes WHERE feature = $1 AND source = $2
             AND kind = 'unresolved' AND row_id = ANY($3)",
        )
        .bind(FEATURE)
        .bind(MESSAGES)
        .bind(&wanted)
        .fetch_all(to.db())
        .await?;
        let told: HashSet<(String, String)> = told.into_iter().collect();
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let Some((body, thread, reply, rest)) = stored.remove(&id) else {
                to.differs(&id, "the message is missing");
                continue;
            };
            if rest != row.columns(created_at) {
                to.differs(&id, "the message isn't the same");
            }
            let live = row.deleted_at.is_none();
            let old = live.then_some(row.ciphertext.as_str());
            let context = Context::message(row.channel_id.as_str());
            if !to.same_sealed(&context, old, body.as_deref()) {
                to.differs(&id, "its text isn't the same");
            }
            let gone = |why: &str| told.contains(&(id.clone(), why.to_owned()));
            let links = [
                (row.thread_root_id, thread, THREAD_GONE),
                (row.reply_to_id.filter(|_| live), reply, QUOTE_GONE),
            ];
            for (old, new, why) in links {
                if old != new && !(new.is_none() && gone(why)) {
                    to.differs(&id, "it belongs to another message");
                }
            }
        }
        Ok(())
    }
}

/// Who takes part in a thread was worked out from the messages. What only 1.x
/// knew is whom a mention still waits for.
pub(super) struct Participants;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ParticipantRow {
    user_id: String,
    thread_root_id: String,
    mentioned: bool,
    participated: Option<bool>,
}

impl Import for Participants {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "threadParticipants";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("threadRootId", FEATURE, MESSAGES),
        Reference::needs_person("userId"),
    ];
    type Row = ParticipantRow;

    async fn store(to: &mut Target, rows: Vec<Old<ParticipantRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            // Someone whose replies were all deleted still follows the thread.
            let done = sqlx::query(
                "INSERT INTO thread_participants AS p (thread_id, user_id, channel_id, replied)
                 SELECT id, $2, channel_id, $3 FROM messages WHERE id = $1 AND thread_id IS NULL
                 ON CONFLICT (thread_id, user_id) DO UPDATE SET
                    replied = p.replied OR excluded.replied,
                    seen_seq = CASE WHEN $4 THEN 0 ELSE p.seen_seq END",
            )
            .bind(&row.thread_root_id)
            .bind(&row.user_id)
            .bind(row.participated == Some(true))
            .bind(row.mentioned)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.leave(&id, "the message that it names doesn't start a thread");
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ParticipantRow>>) -> Result<()> {
        let threads: Vec<&str> = rows.iter().map(|r| r.row.thread_root_id.as_str()).collect();
        let users: Vec<&str> = rows.iter().map(|r| r.row.user_id.as_str()).collect();
        // Each pair is looked up by itself. The people and the threads of a batch as two
        // lists would find every pair of them, and someone can be in very many threads.
        type Stored = Json<(bool, bool, i64)>;
        let stored: Vec<Option<Stored>> = sqlx::query_scalar(
            "SELECT (SELECT jsonb_build_array(p.following, p.replied, p.seen_seq)
                FROM thread_participants p
                WHERE p.thread_id = w.thread_id AND p.user_id = w.user_id)
             FROM unnest($1::text[], $2::text[]) WITH ORDINALITY AS w(thread_id, user_id, place)
             ORDER BY w.place",
        )
        .bind(threads)
        .bind(users)
        .fetch_all(to.db())
        .await?;
        for (Old { id, row, .. }, stored) in rows.into_iter().zip(stored) {
            let replied = row.participated == Some(true);
            let same = stored.is_some_and(|Json((following, by_reply, seen))| {
                following && (by_reply || !replied) && (seen == 0 || !row.mentioned)
            });
            if !same {
                to.differs(&id, "the thread isn't followed as before");
            }
        }
        Ok(())
    }
}

pub(super) struct Reactions;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReactionRow {
    message_id: String,
    user_id: String,
    emoji_ciphertext: String,
}

/// The emoji itself, which 1.x also showed if it wasn't sealed.
fn emoji(keys: &Keyring, message: &str, value: &str) -> Option<String> {
    if is_sealed(value) {
        keys.open_string(&emoji_context(message), value).ok()
    } else {
        Some(value.to_owned())
    }
}

impl Import for Reactions {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "reactions";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("messageId", FEATURE, MESSAGES),
        Reference::needs_person("userId"),
    ];
    type Row = ReactionRow;

    async fn store(to: &mut Target, rows: Vec<Old<ReactionRow>>) -> Result<()> {
        let messages: Vec<&str> = rows.iter().map(|r| r.row.message_id.as_str()).collect();
        let live: Vec<String> =
            sqlx::query_scalar("SELECT id FROM messages WHERE id = ANY($1) AND deleted_at IS NULL")
                .persistent(false)
                .bind(&messages)
                .fetch_all(to.db())
                .await?;
        let live: HashSet<String> = live.into_iter().collect();
        // What earlier batches brought. These tables grow with each batch, so the lookups
        // are planned anew.
        let known: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id, message_id, emoji FROM reaction_emojis WHERE message_id = ANY($1)",
        )
        .persistent(false)
        .bind(&messages)
        .fetch_all(to.db())
        .await?;
        let given: Vec<(String, String)> = sqlx::query_as(
            "SELECT r.emoji_id, r.user_id FROM reactions r
             JOIN reaction_emojis e ON e.id = r.emoji_id WHERE e.message_id = ANY($1)",
        )
        .persistent(false)
        .bind(&messages)
        .fetch_all(to.db())
        .await?;
        let mut given: HashSet<(String, String)> = given.into_iter().collect();
        let keys = to.keys();
        // By message and emoji, as they are when opened.
        let mut emojis: HashMap<(String, String), String> = known
            .into_iter()
            .filter_map(|(id, message, sealed)| {
                let emoji = emoji(&keys, &message, &sealed)?;
                Some(((message, emoji), id))
            })
            .collect();
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            if !live.contains(&row.message_id) {
                to.leave(&id, "its message was deleted");
                continue;
            }
            let Some(opened) = emoji(&keys, &row.message_id, &row.emoji_ciphertext) else {
                to.leave(&id, "its emoji can't be opened, as in 1.x");
                continue;
            };
            let key = (row.message_id, opened);
            let emoji_id = match emojis.get(&key) {
                Some(found) => found.clone(),
                None => {
                    let context = emoji_context(&key.0);
                    let sealed = to.sealed(&id, "its emoji", &context, row.emoji_ciphertext)?;
                    // The first reaction lends its ID, so that a run that was
                    // interrupted ends like any other.
                    sqlx::query("INSERT INTO reaction_emojis VALUES ($1, $2, $3, $4)")
                        .bind(&id)
                        .bind(&key.0)
                        .bind(sealed)
                        .bind(created_at)
                        .execute(to.db())
                        .await?;
                    emojis.insert(key, id.clone());
                    id.clone()
                }
            };
            if !given.insert((emoji_id.clone(), row.user_id.clone())) {
                to.leave(&id, "the same reaction is there already");
                continue;
            }
            sqlx::query("INSERT INTO reactions VALUES ($1, $2, $3, $4)")
                .bind(&id)
                .bind(emoji_id)
                .bind(row.user_id)
                .bind(created_at)
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    /// The export has no order that one could rely on, and the emojis on a
    /// message are shown in the order in which they came.
    async fn finish(to: &mut Target) -> Result<()> {
        sqlx::query(
            "UPDATE reaction_emojis e SET created_at = r.first
             FROM (SELECT emoji_id, min(created_at) AS first FROM reactions GROUP BY emoji_id) r
             WHERE r.emoji_id = e.id AND r.first <> e.created_at",
        )
        .execute(to.db())
        .await?;
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ReactionRow>>) -> Result<()> {
        type Stored = (String, String, String, i64, String);
        let wanted: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        let stored: Vec<Stored> = sqlx::query_as(
            "SELECT r.id, e.message_id, r.user_id, r.created_at, e.emoji FROM reactions r
             JOIN reaction_emojis e ON e.id = r.emoji_id WHERE r.id = ANY($1)",
        )
        .bind(wanted)
        .fetch_all(to.db())
        .await?;
        let mut stored: HashMap<String, _> = stored
            .into_iter()
            .map(|(id, message, user, at, emoji)| (id, (message, user, at, emoji)))
            .collect();
        let keys = to.keys();
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let same = stored
                .remove(&id)
                .is_some_and(|(message, user, at, sealed)| {
                    let new = emoji(&keys, &message, &sealed);
                    let old = emoji(&keys, &row.message_id, &row.emoji_ciphertext);
                    (message, user, at) == (row.message_id, row.user_id, created_at)
                        && new.is_some()
                        && new == old
                });
            if !same {
                to.differs(&id, "the reaction isn't the same");
            }
        }
        Ok(())
    }
}

pub(super) struct ReadStates;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReadRow {
    user_id: String,
    channel_id: String,
    last_read_message_id: Option<String>,
}

impl Import for ReadStates {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "readStates";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("channelId", "access", "channels"),
        Reference::needs_person("userId"),
        Reference::may("lastReadMessageId", FEATURE, MESSAGES),
    ];
    type Row = ReadRow;

    async fn store(to: &mut Target, rows: Vec<Old<ReadRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let Some(message) = row.last_read_message_id else {
                to.leave(&id, "it marks no message, so nothing there counts as read");
                continue;
            };
            let done = sqlx::query(
                "INSERT INTO read_states (user_id, channel_id, seq)
                 SELECT $1, channel_id, seq FROM messages WHERE id = $3 AND channel_id = $2
                 ON CONFLICT DO NOTHING",
            )
            .bind(&row.user_id)
            .bind(&row.channel_id)
            .bind(message)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.leave(
                    &id,
                    "its message is in another channel, or this person has a mark there already",
                );
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ReadRow>>) -> Result<()> {
        let users: Vec<&str> = rows.iter().map(|r| r.row.user_id.as_str()).collect();
        let channels: Vec<&str> = rows.iter().map(|r| r.row.channel_id.as_str()).collect();
        // Looked up one by one, and not as a join of marks with messages: Postgres could
        // merge that by channel alone, and read a whole channel for each mark in it.
        let stored: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT (SELECT m.id FROM messages m WHERE m.channel_id = w.channel_id AND m.seq =
                (SELECT s.seq FROM read_states s
                    WHERE s.user_id = w.user_id AND s.channel_id = w.channel_id))
             FROM unnest($1::text[], $2::text[]) WITH ORDINALITY AS w(user_id, channel_id, place)
             ORDER BY w.place",
        )
        .bind(users)
        .bind(channels)
        .fetch_all(to.db())
        .await?;
        for (Old { id, row, .. }, found) in rows.into_iter().zip(stored) {
            if found != row.last_read_message_id {
                to.differs(&id, "the mark isn't at the same message");
            }
        }
        Ok(())
    }
}

/// What follows from all messages together, worked out again.
pub(super) struct Places;

impl Check for Places {
    const FEATURE: &'static str = FEATURE;

    async fn run(_: &State, to: &mut Target) -> Result<String> {
        to.large_sets().await?;
        let named = named("");
        let named = format!(
            "SELECT DISTINCT message_id FROM (
                ({named} EXCEPT SELECT message_id, user_id, channel_id, seq, thread_id
                    FROM message_mentions)
                UNION ALL
                (SELECT message_id, user_id, channel_id, seq, thread_id FROM message_mentions
                    EXCEPT {named})
             ) x"
        );
        for (sql, what) in [
            (
                "SELECT DISTINCT channel_id FROM message_imports",
                "messages of this channel still wait for their place",
            ),
            (
                "SELECT coalesce(c.channel_id, m.channel_id) FROM chat_channels c
                 FULL JOIN (SELECT channel_id, count(*) AS count, min(seq) AS first,
                        max(seq) AS last, max(created_at) AS at
                    FROM messages GROUP BY channel_id) m ON m.channel_id = c.channel_id
                 WHERE c.last_seq IS DISTINCT FROM m.count OR m.last IS DISTINCT FROM m.count
                    OR m.first IS DISTINCT FROM 1 OR c.last_at IS DISTINCT FROM m.at",
                "the messages of this channel have gaps",
            ),
            (
                "SELECT id FROM (SELECT id, created_at, lag(created_at) OVER (
                    PARTITION BY channel_id ORDER BY seq) AS before FROM messages) x
                 WHERE created_at < before",
                "the message comes after a newer one",
            ),
            (
                "SELECT r.id FROM messages r LEFT JOIN (
                    SELECT thread_id, count(*) AS count, max(created_at) AS at FROM messages
                    WHERE thread_id IS NOT NULL AND deleted_at IS NULL GROUP BY thread_id
                 ) t ON t.thread_id = r.id
                 WHERE r.reply_count <> coalesce(t.count, 0)
                    OR r.last_reply_at IS DISTINCT FROM t.at",
                "its replies aren't counted right",
            ),
            (
                named.as_str(),
                "whom the message names isn't who is told about it",
            ),
        ] {
            // All of them are above.
            let wrong: Vec<String> = sqlx::query_scalar(AssertSqlSafe(sql))
                .fetch_all(to.db())
                .await?;
            for id in wrong {
                to.differs(&id, what);
            }
        }
        let (messages, channels): (i64, i64) =
            sqlx::query_as("SELECT count(*), count(DISTINCT channel_id) FROM messages")
                .fetch_one(to.db())
                .await?;
        Ok(format!(
            "The order, replies and mentions of {messages} messages in {channels} channels."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{import::LARGE_SETS, modules, support::server};

    /// Every join of [`PLACE`] has to find one message by its ID. With the channel in it,
    /// Postgres could merge by that alone, and need hours for one large channel.
    #[tokio::test(flavor = "multi_thread")]
    async fn messages_are_only_joined_by_their_id() {
        let Some(server) = server(modules()).await else {
            return;
        };
        for forced in ["enable_hashjoin", "enable_mergejoin"] {
            let mut tx = server.state.pool().begin().await.unwrap();
            for setting in LARGE_SETS {
                sqlx::query(setting).execute(&mut *tx).await.unwrap();
            }
            sqlx::query(AssertSqlSafe(format!("SET LOCAL {forced} = off")))
                .execute(&mut *tx)
                .await
                .unwrap();
            let plan: Vec<String> = sqlx::query_scalar(AssertSqlSafe(format!("EXPLAIN {PLACE}")))
                .bind(vec!["c1".to_owned()])
                .fetch_all(&mut *tx)
                .await
                .unwrap();
            let conditions = ["Hash Cond:", "Merge Cond:", "Join Filter:"];
            let joins: Vec<&String> = plan
                .iter()
                .filter(|line| conditions.iter().any(|name| line.contains(name)))
                .collect();
            assert_eq!(joins.len(), 4, "{plan:#?}");
            for join in joins {
                assert!(!join.contains("channel_id"), "{join}\n{plan:#?}");
            }
        }
        server.close().await;
    }

    #[test]
    fn small_channels_share_a_part_and_none_is_split() {
        let sizes = [PART * 9, PART, PART / 2, PART / 2, PART / 2, 3, 2];
        let channels = sizes.iter().enumerate();
        let channels = channels.map(|(n, rows)| (n.to_string(), *rows)).collect();
        let parts = parts(channels);
        let of: Vec<&[String]> = parts.iter().map(|part| part.of.as_slice()).collect();
        let expected: [&[&str]; 4] = [&["0"], &["1"], &["2", "3"], &["4", "5", "6"]];
        assert_eq!(of, expected);
        let rows: u64 = parts.iter().map(|part| part.rows).sum();
        assert_eq!(rows, sizes.iter().sum::<u64>());
    }
}
