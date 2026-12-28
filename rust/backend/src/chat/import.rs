//! Moves chat from 1.x, once. `docs/rust-redesign/import.md` has the procedure.
//!
//! A message can name another one that comes later in the export. So all of them
//! are stored first, and [`Messages::finish`] connects and numbers them. Until
//! then three columns that it fills anyway hold what it needs:
//!
//! - `seq` is negative, and only there to be different within the channel.
//! - `last_reply_at` is the exact time, in steps of 1/4096 milliseconds.
//! - `repliers` is the first message of the thread and the quoted message, each
//!   empty if there is none.
use super::store::emoji_context;
use crate::{
    Result, State,
    import::{Check, Import, Ms, Old, Reference, Target},
};
use aulora_api::Id;
use aulora_crypto::{Context, Keyring, is_sealed};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const FEATURE: &str = "chat";
const MESSAGES: &str = "messages";
const THREAD_GONE: &str = "the first message of its thread is gone, so it stands in the channel";
const QUOTE_GONE: &str = "the message that it quotes is gone";
/// Convex adds fractions to its times, and orders by them. No float of this
/// size has a finer one.
const STEPS: f64 = 4096.0;

/// Someone whose account 1.x deleted has a row in `users` because of what they
/// wrote. Nothing personal is stored for them.
const PRESENT: &str = "NOT EXISTS (SELECT 1 FROM import_rows f WHERE f.feature = 'import'
    AND f.source = 'former' AND f.id = u.id)";

/// What `message_mentions` has to hold.
fn named() -> String {
    format!(
        "SELECT m.id AS message_id, u.id AS user_id, m.channel_id, m.seq,
            coalesce(m.thread_id, m.id) AS thread_id
         FROM messages m CROSS JOIN LATERAL unnest(m.mention_users) AS n(id)
         JOIN users u ON u.id = n.id WHERE u.id <> m.author_id AND {PRESENT}"
    )
}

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
            record["time"] = ((row.time * STEPS).round() as i64).into();
            // A deleted message quotes nothing, but still belongs to its thread.
            let quoted = row.reply_to_id.filter(|_| row.deleted_at.is_none());
            record["names"] = json!([
                row.thread_root_id.unwrap_or_default(),
                quoted.unwrap_or_default()
            ]);
            if row.deleted_at.is_none() {
                let context = Context::message(row.channel_id.as_str());
                record["body"] = to.sealed(&id, "its text", &context, row.ciphertext)?.into();
            }
            records.push(record);
        }
        sqlx::query(
            "INSERT INTO messages (id, channel_id, seq, author_id, created_at, body, attachments,
                mention_users, mention_channels, mention_categories, mention_everyone,
                mention_here, edited_at, deleted_at, pinned_at, system_kind, system_target,
                last_reply_at, repliers)
             SELECT r.id, r.channel_id,
                least((SELECT min(seq) FROM messages m WHERE m.channel_id = r.channel_id), 0)
                    - row_number() OVER (PARTITION BY r.channel_id ORDER BY r.id),
                r.author_id, r.created_at, r.body, r.attachments, r.mention_users,
                r.mention_channels, r.mention_categories, r.mention_everyone, r.mention_here,
                r.edited_at, r.deleted_at, r.pinned_at, r.system_kind, r.system_target, r.time,
                r.names
             FROM jsonb_to_recordset($1) AS r(id text, channel_id text, author_id text,
                created_at bigint, body text, attachments text[], mention_users text[],
                mention_channels text[], mention_categories text[], mention_everyone boolean,
                mention_here boolean, edited_at bigint, deleted_at bigint, pinned_at bigint,
                system_kind text, system_target text, \"time\" bigint, names text[])",
        )
        .bind(Value::Array(records))
        .execute(to.db())
        .await?;
        Ok(())
    }

    async fn finish(to: &mut Target) -> Result<()> {
        // The same conditions as in the update below, for the report.
        let lost: Vec<(String, bool)> = sqlx::query_as(
            "SELECT m.id, true FROM messages m WHERE m.repliers[1] <> '' AND NOT EXISTS (
                SELECT 1 FROM messages r WHERE r.id = m.repliers[1]
                AND r.channel_id = m.channel_id AND r.repliers[1] = '')
             UNION ALL
             SELECT m.id, false FROM messages m WHERE m.repliers[2] <> '' AND NOT EXISTS (
                SELECT 1 FROM messages q WHERE q.id = m.repliers[2]
                AND q.channel_id = m.channel_id)",
        )
        .fetch_all(to.db())
        .await?;
        for (id, thread) in lost {
            to.unresolved(&id, if thread { THREAD_GONE } else { QUOTE_GONE });
        }
        for sql in [
            // Every place so far is negative, so none is taken twice meanwhile.
            "UPDATE messages m SET seq = n.seq, last_reply_at = NULL, repliers = '{}',
                thread_id = (SELECT r.id FROM messages r WHERE r.id = m.repliers[1]
                    AND r.channel_id = m.channel_id AND r.repliers[1] = ''),
                reply_to = (SELECT q.id FROM messages q WHERE q.id = m.repliers[2]
                    AND q.channel_id = m.channel_id)
             FROM (SELECT id, row_number() OVER (PARTITION BY channel_id
                ORDER BY last_reply_at, id) AS seq FROM messages) n
             WHERE n.id = m.id",
            "INSERT INTO chat_channels (channel_id, last_seq, last_at)
             SELECT channel_id, max(seq), max(created_at) FROM messages GROUP BY channel_id",
            // 1.x also counted replies that were deleted later.
            "UPDATE messages r SET reply_count = t.count, last_reply_at = t.last,
                repliers = ARRAY(SELECT author_id FROM messages
                    WHERE thread_id = r.id AND deleted_at IS NULL
                    GROUP BY author_id ORDER BY max(seq) DESC LIMIT 4)
             FROM (SELECT thread_id, count(*)::integer AS count, max(created_at) AS last
                FROM messages WHERE thread_id IS NOT NULL AND deleted_at IS NULL
                GROUP BY thread_id) t
             WHERE t.thread_id = r.id",
        ] {
            sqlx::query(sql).execute(to.db()).await?;
        }
        let sql = format!(
            "INSERT INTO message_mentions (message_id, user_id, channel_id, seq, thread_id)
             {}",
            named()
        );
        sqlx::query(&sql).execute(to.db()).await?;
        // 1.x kept a list of who takes part, but not from the beginning. All of
        // these count as seen, until [`Participants`] says otherwise.
        let sql = format!(
            "INSERT INTO thread_participants
                (thread_id, user_id, channel_id, replied, mentioned_seq, seen_seq)
             SELECT r.id, u.id, r.channel_id, bool_or(w.replied), max(w.seq), max(w.seq)
             FROM (SELECT thread_id, author_id AS user_id, true AS replied, 0::bigint AS seq
                    FROM messages WHERE thread_id IS NOT NULL
                UNION ALL SELECT thread_id, user_id, false, seq FROM message_mentions) w
             JOIN messages r ON r.id = w.thread_id JOIN users u ON u.id = w.user_id
             WHERE {PRESENT} AND EXISTS (SELECT 1 FROM messages p WHERE p.thread_id = r.id)
             GROUP BY r.id, u.id"
        );
        sqlx::query(&sql).execute(to.db()).await?;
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
            let old = Some(row.ciphertext.as_str()).filter(|_| live);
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
        let stored: Vec<(String, String, bool, bool, i64)> = sqlx::query_as(
            "SELECT thread_id, user_id, following, replied, seen_seq FROM thread_participants
             WHERE thread_id = ANY($1) AND user_id = ANY($2)",
        )
        .bind(threads)
        .bind(users)
        .fetch_all(to.db())
        .await?;
        let stored: HashMap<(String, String), _> = stored
            .into_iter()
            .map(|(thread, user, following, replied, seen)| {
                ((thread, user), (following, replied, seen))
            })
            .collect();
        for Old { id, row, .. } in rows {
            let replied = row.participated == Some(true);
            let same = stored.get(&(row.thread_root_id, row.user_id)).is_some_and(
                |(following, by_reply, seen)| {
                    *following && (*by_reply || !replied) && (*seen == 0 || !row.mentioned)
                },
            );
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
                .bind(&messages)
                .fetch_all(to.db())
                .await?;
        let live: HashSet<String> = live.into_iter().collect();
        // What earlier batches brought.
        let known: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id, message_id, emoji FROM reaction_emojis WHERE message_id = ANY($1)",
        )
        .bind(&messages)
        .fetch_all(to.db())
        .await?;
        let given: Vec<(String, String)> = sqlx::query_as(
            "SELECT r.emoji_id, r.user_id FROM reactions r
             JOIN reaction_emojis e ON e.id = r.emoji_id WHERE e.message_id = ANY($1)",
        )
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
        let stored: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT s.user_id, s.channel_id, m.id FROM read_states s
             JOIN messages m ON m.channel_id = s.channel_id AND m.seq = s.seq
             WHERE s.user_id = ANY($1) AND s.channel_id = ANY($2)",
        )
        .bind(users)
        .bind(channels)
        .fetch_all(to.db())
        .await?;
        let mut stored: HashMap<(String, String), String> = stored
            .into_iter()
            .map(|(user, channel, message)| ((user, channel), message))
            .collect();
        for Old { id, row, .. } in rows {
            let found = stored.remove(&(row.user_id, row.channel_id));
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
        let named = named();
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
            let wrong: Vec<String> = sqlx::query_scalar(sql).fetch_all(to.db()).await?;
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
