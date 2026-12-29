//! Moves bots from 1.x, once. `docs/rust-redesign/import.md` has the procedure.
//! Accounts and permissions of bots are parts of identity and access.
//!
//! **Nothing starts by itself.** No revision is deployed, so a program that the
//! old server ran stands still until a person deploys it. The report names each
//! of them. Tokens go on working, and nothing about them is ever reported.
use super::store::language_name;
use crate::{
    Result,
    import::{Import, Ms, Old, Reference, Target, Whole, from_hex},
    people::store_bot_name,
};
use aulora_api::{
    Id,
    bots::{Language, McpScope, Status},
};
use aulora_crypto::{Context, Keyring, is_sealed, scope};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

const FEATURE: &str = "bots";
const BOTS: &str = "bots";
const ENV_LOST: &str = "its variables couldn't be read, as in 1.x, and have to be set again";
const BAD_TOKEN: &str = "the digest of its token is damaged";

fn context(scope: &'static str, bot: &str) -> Context {
    Context::new(scope).record(bot)
}

/// The text of a value, which 1.x also used if it wasn't sealed.
fn open(keys: &Keyring, context: &Context, value: &str) -> Option<String> {
    if is_sealed(value) {
        keys.open_string(context, value).ok()
    } else {
        Some(value.to_owned())
    }
}

/// The digest of a token and its last characters: both or neither.
type Token = (Option<Vec<u8>>, Option<String>);

/// `None` if the digest isn't one.
pub(crate) fn token(hash: Option<&str>, last: Option<&str>) -> Option<Token> {
    let Some(hash) = hash else {
        return Some((None, None));
    };
    Some((Some(from_hex(hash)?), Some(last.unwrap_or("").to_owned())))
}

pub(super) struct Bots;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BotRow {
    user_id: String,
    name: String,
    description: Option<String>,
    language: Language,
    enabled: bool,
    created_by: String,
    created_at: Ms,
    revision: Whole,
    token_hash: Option<String>,
    token_last4: Option<String>,
    /// Only a bot that the old server's runner has started has one.
    hosted_token_hash: Option<String>,
    env_ciphertext: Option<String>,
    status: Status,
    status_at: Ms,
}

impl BotRow {
    fn description(&self) -> Option<&str> {
        self.description.as_deref().filter(|text| !text.is_empty())
    }

    /// Whether the old server ran it when it was frozen.
    fn was_hosted(&self) -> bool {
        self.enabled && (self.hosted_token_hash.is_some() || self.status != Status::Stopped)
    }

    /// The sealed variables, if 2.0 can read them. With others nobody could
    /// save or deploy the bot any more.
    fn env(&self, keys: &Keyring, bot: &str) -> Option<&str> {
        let sealed = self.env_ciphertext.as_deref()?;
        let text = open(keys, &context(scope::BOT_ENV, bot), sealed)?;
        let readable = serde_json::from_str::<BTreeMap<String, String>>(&text).is_ok();
        readable.then_some(sealed)
    }
}

impl Import for Bots {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = BOTS;
    /// A bot's profile gets its name here, whoever else writes profiles.
    const AFTER: &'static [(&'static str, &'static str)] =
        &[("identity", "bots"), ("people", "members")];
    type Row = BotRow;

    async fn store(to: &mut Target, rows: Vec<Old<BotRow>>) -> Result<()> {
        let keys = to.keys();
        for Old { id, row, .. } in rows {
            let revision = i64::from(row.revision.0);
            if Id::new(row.created_by.as_str()).is_none() || revision < 1 {
                to.reject(&id, "its creator or revision is damaged");
                continue;
            }
            let token = token(row.token_hash.as_deref(), row.token_last4.as_deref());
            let Some((hash, hint)) = token else {
                to.reject(&id, BAD_TOKEN);
                continue;
            };
            let env = match row.env(&keys, &id) {
                Some(sealed) => {
                    let context = context(scope::BOT_ENV, &id);
                    Some(to.sealed(&id, "its variables", &context, sealed.to_owned())?)
                }
                None => None,
            };
            if env.is_none() && row.env_ciphertext.is_some() {
                to.unresolved(&id, ENV_LOST);
            }
            sqlx::query(
                "INSERT INTO bots (id, user_id, name, description, created_by, created_at,
                    revision, token_hash, token_hint, status_at, stands_still)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
            )
            .bind(&id)
            .bind(&row.user_id)
            .bind(&row.name)
            .bind(row.description())
            .bind(&row.created_by)
            .bind(row.created_at.0)
            .bind(revision)
            .bind(hash)
            .bind(hint)
            .bind(row.status_at.0)
            .bind(row.was_hosted())
            .execute(to.db())
            .await?;
            // 1.x didn't know who made the token either.
            if row.token_hash.is_some() {
                sqlx::query(
                    "INSERT INTO bot_holders (bot_id, held, user_id) VALUES ($1, 'token', $2)",
                )
                .bind(&id)
                .bind(&row.created_by)
                .execute(to.db())
                .await?;
            }
            // 1.x didn't know who made the newest state, or when.
            sqlx::query(
                "INSERT INTO bot_revisions (bot_id, revision, language, env, author, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(&id)
            .bind(revision)
            .bind(language_name(row.language))
            .bind(env)
            .bind(&row.created_by)
            .bind(row.created_at.0)
            .execute(to.db())
            .await?;
            store_bot_name(to.db(), &row.user_id, &row.name).await?;
            if row.was_hosted() {
                let what = format!(
                    "\"{}\" ran on the old server and stands still in 2.0, which runs no bots yet. \
                     Run its program elsewhere with the bot's token. A server with a bot runner \
                     goes on once a person deploys revision {revision}",
                    row.name
                );
                to.noted(&id, what);
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<BotRow>>) -> Result<()> {
        let keys = to.keys();
        for Old { id, row, .. } in rows {
            let stored: Option<(Option<String>, Value)> = sqlx::query_as(
                "SELECT v.env, jsonb_build_object('user', b.user_id, 'name', b.name,
                    'shown', p.bot_name, 'description', b.description, 'by', b.created_by,
                    'at', b.created_at, 'revision', b.revision, 'language', v.language,
                    'token', encode(b.token_hash, 'hex'), 'hint', b.token_hint,
                    'since', b.status_at, 'status', b.status, 'still', b.stands_still,
                    'runs', b.deployed IS NOT NULL OR b.hosted_hash IS NOT NULL,
                    'deleted', b.deleted_at)
                 FROM bots b JOIN bot_revisions v ON v.bot_id = b.id AND v.revision = b.revision
                 LEFT JOIN profiles p ON p.user_id = b.user_id WHERE b.id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let Some((env, stored)) = stored else {
                to.differs(&id, "the bot is missing");
                continue;
            };
            let hint = row.token_last4.as_deref().unwrap_or("");
            let expected = json!({
                "user": row.user_id,
                "name": row.name,
                "shown": row.name,
                "description": row.description(),
                "by": row.created_by,
                "at": row.created_at.0,
                "revision": row.revision.0,
                "language": language_name(row.language),
                "token": row.token_hash.as_ref().map(|hash| hash.to_ascii_lowercase()),
                "hint": row.token_hash.as_ref().map(|_| hint),
                "since": row.status_at.0,
                "status": "stopped",
                "still": row.was_hosted(),
                "runs": false,
                "deleted": null,
            });
            if stored != expected {
                to.differs(&id, "the bot isn't the same");
            }
            let old = row.env(&keys, &id);
            if !to.same_sealed(&context(scope::BOT_ENV, &id), old, env.as_deref()) {
                to.differs(&id, "the bot's variables aren't the same");
            }
        }
        Ok(())
    }
}

pub(super) struct Files;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FileRow {
    bot_id: String,
    path: String,
    content_ciphertext: String,
}

impl Import for Files {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "botFiles";
    const REFERENCES: &'static [Reference] = &[Reference::needs("botId", FEATURE, BOTS)];
    type Row = FileRow;

    async fn store(to: &mut Target, rows: Vec<Old<FileRow>>) -> Result<()> {
        let keys = to.keys();
        for Old { id, row, .. } in rows {
            let context = context(scope::BOT_FILE, &row.bot_id);
            let Some(text) = open(&keys, &context, &row.content_ciphertext) else {
                to.reject(&id, "this file of a bot can't be opened");
                continue;
            };
            let sealed = to.sealed(&id, "its content", &context, row.content_ciphertext)?;
            sqlx::query(
                "INSERT INTO bot_files (id, bot_id, path, content, bytes, since)
                 SELECT $1, id, $3, $4, $5, revision FROM bots WHERE id = $2",
            )
            .bind(&id)
            .bind(&row.bot_id)
            .bind(&row.path)
            .bind(sealed)
            .bind(i32::try_from(text.len()).unwrap_or(i32::MAX))
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<FileRow>>) -> Result<()> {
        type Stored = (String, String, String, i32, bool);
        let keys = to.keys();
        for Old { id, row, .. } in rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT f.bot_id, f.path, f.content, f.bytes,
                    f.until IS NULL AND f.since = b.revision
                 FROM bot_files f JOIN bots b ON b.id = f.bot_id WHERE f.id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let context = context(scope::BOT_FILE, &row.bot_id);
            let old = open(&keys, &context, &row.content_ciphertext);
            let same = stored.is_some_and(|(bot, path, content, bytes, newest)| {
                (bot, path) == (row.bot_id, row.path)
                    && newest
                    && old.is_some_and(|old| usize::try_from(bytes) == Ok(old.len()))
                    && to.same_sealed(&context, Some(&row.content_ciphertext), Some(&content))
            });
            if !same {
                to.differs(&id, "the file isn't the same");
            }
        }
        Ok(())
    }
}

pub(super) struct Logs;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LogRow {
    bot_id: String,
    stream: String,
    text_ciphertext: String,
    at: Ms,
}

impl Import for Logs {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "botLogs";
    const REFERENCES: &'static [Reference] = &[Reference::needs("botId", FEATURE, BOTS)];
    type Row = LogRow;

    async fn store(to: &mut Target, mut rows: Vec<Old<LogRow>>) -> Result<()> {
        let keys = to.keys();
        rows.sort_by_key(|line| (line.row.at, line.created_at));
        for Old { id, row, .. } in rows {
            let context = context(scope::BOT_LOG, &row.bot_id);
            if open(&keys, &context, &row.text_ciphertext).is_none() {
                to.leave(&id, "this line can't be opened, as in 1.x");
                continue;
            }
            let sealed = to.sealed(&id, "its text", &context, row.text_ciphertext)?;
            sqlx::query("INSERT INTO bot_logs (bot_id, stream, line, at) VALUES ($1, $2, $3, $4)")
                .bind(&row.bot_id)
                .bind(&row.stream)
                .bind(sealed)
                .bind(row.at.0)
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    /// The export has no order that one could rely on, and lines are shown in
    /// the order in which they were stored.
    async fn finish(to: &mut Target) -> Result<()> {
        sqlx::query(
            "WITH stored AS (DELETE FROM bot_logs RETURNING n, bot_id, stream, line, at)
             INSERT INTO bot_logs (bot_id, stream, line, at)
             SELECT bot_id, stream, line, at FROM stored ORDER BY at, n",
        )
        .execute(to.db())
        .await?;
        Ok(())
    }

    /// Lines have no ID of their own here. There are at most a few hundred for
    /// each bot.
    async fn compare(to: &mut Target, rows: Vec<Old<LogRow>>) -> Result<()> {
        let bots: Vec<&str> = rows.iter().map(|line| line.row.bot_id.as_str()).collect();
        let stored: Vec<(String, i64, String, String)> =
            sqlx::query_as("SELECT bot_id, at, stream, line FROM bot_logs WHERE bot_id = ANY($1)")
                .bind(bots)
                .fetch_all(to.db())
                .await?;
        let mut lines: HashMap<(String, i64), Vec<(String, String)>> = HashMap::new();
        for (bot, at, stream, line) in stored {
            lines.entry((bot, at)).or_default().push((stream, line));
        }
        for Old { id, row, .. } in rows {
            let context = context(scope::BOT_LOG, &row.bot_id);
            let old = Some(row.text_ciphertext.as_str());
            let candidates = lines.get(&(row.bot_id, row.at.0));
            let found = candidates.into_iter().flatten().any(|(stream, line)| {
                *stream == row.stream && to.same_sealed(&context, old, Some(line))
            });
            if !found {
                to.differs(&id, "the line is missing in the log");
            }
        }
        Ok(())
    }
}

pub(super) struct Tokens;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TokenRow {
    name: String,
    token_hash: String,
    token_last4: String,
    scope: McpScope,
    /// Missing for every bot.
    bot_ids: Option<Vec<String>>,
    created_by: String,
    created_at: Ms,
    expires_at: Ms,
    last_used_at: Option<Ms>,
}

impl TokenRow {
    fn scope(&self) -> &'static str {
        match self.scope {
            McpScope::Read => "read",
            McpScope::Write => "write",
        }
    }
}

impl Import for Tokens {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "botMcpTokens";
    const REFERENCES: &'static [Reference] = &[
        Reference::may("botIds", FEATURE, BOTS),
        Reference::needs_person("createdBy"),
    ];
    type Row = TokenRow;

    async fn store(to: &mut Target, rows: Vec<Old<TokenRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            if row.expires_at.0 <= to.now() {
                to.leave(&id, "it has expired");
                continue;
            }
            // Without its bots it must not turn into one for all of them.
            if row.bot_ids.as_ref().is_some_and(Vec::is_empty) {
                to.leave(&id, "none of its bots is left");
                continue;
            }
            let Some(hash) = from_hex(&row.token_hash) else {
                to.reject(&id, BAD_TOKEN);
                continue;
            };
            sqlx::query(
                "INSERT INTO mcp_tokens (id, name, token_hash, token_hint, scope, bots,
                    created_by, created_at, expires_at, last_used_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            )
            .bind(&id)
            .bind(&row.name)
            .bind(hash)
            .bind(&row.token_last4)
            .bind(row.scope())
            .bind(&row.bot_ids)
            .bind(&row.created_by)
            .bind(row.created_at.0)
            .bind(row.expires_at.0)
            .bind(row.last_used_at.map(|at| at.0))
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<TokenRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<Value> = sqlx::query_scalar(
                "SELECT to_jsonb(t) - 'token_hash' || jsonb_build_object('token',
                    encode(token_hash, 'hex')) FROM mcp_tokens t WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let expected = json!({
                "id": id,
                "name": row.name,
                "token": row.token_hash.to_ascii_lowercase(),
                "token_hint": row.token_last4,
                "scope": row.scope(),
                "bots": row.bot_ids,
                "created_by": row.created_by,
                "created_at": row.created_at.0,
                "expires_at": row.expires_at.0,
                "last_used_at": row.last_used_at.map(|at| at.0),
            });
            if stored != Some(expected) {
                to.differs(&id, "the token isn't the same");
            }
        }
        Ok(())
    }
}
