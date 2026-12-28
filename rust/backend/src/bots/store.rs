//! Bots as they are stored, together with what access knows about them.
use crate::{Error, Result, access::Permissions, stored_id};
use aulora_api::{
    Code, Id,
    bots::{Author, Bot, Language, Status},
};
use sqlx::{FromRow, PgConnection, Row, postgres::PgRow};
use std::collections::HashSet;

const SELECT: &str = "SELECT b.id, b.user_id, b.name, b.description, v.language,
        u.disabled_at IS NULL AS enabled, coalesce(m.bot_grants, 0) AS grants,
        coalesce(m.bot_scoped, false) AS scoped,
        ARRAY(SELECT channel_id FROM bot_channels c WHERE c.user_id = b.user_id
            ORDER BY channel_id) AS channels,
        b.token_hint, b.created_by, b.created_at, b.revision, b.deployed, b.status,
        b.status_message, b.status_at,
        b.stands_still AND u.disabled_at IS NULL AS stands_still
     FROM bots b JOIN users u ON u.id = b.user_id
     JOIN bot_revisions v ON v.bot_id = b.id AND v.revision = b.revision
     LEFT JOIN members m ON m.user_id = b.user_id
     WHERE b.deleted_at IS NULL";

struct Stored(Bot);

/// A stored value that the code doesn't know.
fn unknown(column: &str) -> sqlx::Error {
    sqlx::Error::Decode(format!("a bot's {column} is malformed").into())
}

pub(super) fn language(name: &str) -> Option<Language> {
    match name {
        "typescript" => Some(Language::Typescript),
        "python" => Some(Language::Python),
        _ => None,
    }
}
pub(super) fn language_name(language: Language) -> &'static str {
    match language {
        Language::Typescript => "typescript",
        Language::Python => "python",
    }
}
pub(super) fn status(name: &str) -> Option<Status> {
    match name {
        "stopped" => Some(Status::Stopped),
        "starting" => Some(Status::Starting),
        "running" => Some(Status::Running),
        "crashed" => Some(Status::Crashed),
        _ => None,
    }
}

impl FromRow<'_, PgRow> for Stored {
    fn from_row(row: &PgRow) -> sqlx::Result<Self> {
        let id = |column: &str| -> sqlx::Result<Id> {
            Id::new(row.try_get::<String, _>(column)?).ok_or_else(|| unknown(column))
        };
        let channels: Vec<String> = row.try_get("channels")?;
        let channels = channels
            .into_iter()
            .map(Id::new)
            .collect::<Option<Vec<_>>>();
        let channels = channels.ok_or_else(|| unknown("channels"))?;
        let scoped: bool = row.try_get("scoped")?;
        Ok(Self(Bot {
            id: id("id")?,
            user: id("user_id")?,
            name: row.try_get("name")?,
            description: row.try_get("description")?,
            language: language(row.try_get("language")?).ok_or_else(|| unknown("language"))?,
            enabled: row.try_get("enabled")?,
            grants: Permissions::from_bits(row.try_get::<i64, _>("grants")? as u64),
            channels: scoped.then_some(channels),
            token_hint: row.try_get("token_hint")?,
            created_by: id("created_by")?,
            created_at: row.try_get("created_at")?,
            revision: row.try_get("revision")?,
            deployed: row.try_get("deployed")?,
            status: status(row.try_get("status")?).ok_or_else(|| unknown("status"))?,
            status_message: row.try_get("status_message")?,
            status_at: row.try_get("status_at")?,
            stands_still: row.try_get("stands_still")?,
        }))
    }
}

/// The accounts of those bots that are in a private channel or a conversation
/// without this person. Nobody reads there without being in it, not even an owner.
async fn beyond(db: &mut PgConnection, user: &Id, bots: Vec<&Bot>) -> Result<HashSet<String>> {
    let bots: Vec<String> = bots.into_iter().map(|bot| bot.user.to_string()).collect();
    let found: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT b.user_id FROM channel_members b JOIN channels c ON c.id = b.channel_id
         WHERE b.user_id = ANY($1) AND (c.private OR c.dm_key IS NOT NULL) AND NOT EXISTS (
            SELECT 1 FROM channel_members m WHERE m.channel_id = c.id AND m.user_id = $2)",
    )
    .bind(bots)
    .bind(user.as_str())
    .fetch_all(db)
    .await?;
    Ok(found.into_iter().collect())
}

/// Whoever has a bot's token, writes its code or reads what it prints also reads what
/// the bot reads. So they have to be in every private place that it is in.
pub(super) async fn within_reach(db: &mut PgConnection, user: &Id, bot: &Bot) -> Result<()> {
    if beyond(db, user, vec![bot]).await?.is_empty() {
        return Ok(());
    }
    Err(Error::new(
        Code::Denied,
        "This bot is in a private channel or a conversation that you aren't in. With its token, \
         its code or its log you could read what is written there. You can still switch it off, \
         revoke its token or delete it.",
    ))
}

/// Takes out what a program said when it crashed, if [`within_reach`] would refuse its
/// log. It can quote a message.
pub(super) async fn discreet(db: &mut PgConnection, user: &Id, bots: &mut [Bot]) -> Result<()> {
    let said: Vec<&Bot> = bots
        .iter()
        .filter(|bot| bot.status_message.is_some())
        .collect();
    if said.is_empty() {
        return Ok(());
    }
    let beyond = beyond(db, user, said).await?;
    for bot in bots {
        if bot.status_message.is_some() && beyond.contains(bot.user.as_str()) {
            bot.status_message = Some(
                "What it said isn't shown, because it is in a private channel or a conversation \
                 that you aren't in."
                    .into(),
            );
        }
    }
    Ok(())
}

/// All of them as this person may see them, oldest first. There are never many.
pub(super) async fn list(db: &mut PgConnection, user: &Id) -> Result<Vec<Bot>> {
    let sql = format!("{SELECT} ORDER BY b.created_at, b.id");
    let rows: Vec<Stored> = sqlx::query_as(&sql).fetch_all(&mut *db).await?;
    let mut bots: Vec<Bot> = rows.into_iter().map(|row| row.0).collect();
    discreet(db, user, &mut bots).await?;
    Ok(bots)
}

pub(super) async fn find(db: &mut PgConnection, bot: &Id) -> Result<Bot> {
    let sql = format!("{SELECT} AND b.id = $1");
    let row: Option<Stored> = sqlx::query_as(&sql)
        .bind(bot.as_str())
        .fetch_optional(db)
        .await?;
    row.map(|row| row.0).ok_or_else(Error::not_found)
}

/// The same, and nobody else changes the bot until the command ends.
pub(super) async fn lock(db: &mut PgConnection, bot: &Id) -> Result<Bot> {
    sqlx::query("SELECT 1 FROM bots WHERE id = $1 AND deleted_at IS NULL FOR UPDATE")
        .bind(bot.as_str())
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(Error::not_found)?;
    find(db, bot).await
}

/// The bot behind an account, if it is one.
pub(super) async fn by_user(db: &mut PgConnection, user: &Id) -> Result<Option<(Id, String)>> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT id, name FROM bots WHERE user_id = $1 AND deleted_at IS NULL")
            .bind(user.as_str())
            .fetch_optional(db)
            .await?;
    row.map(|(id, name)| Ok((stored_id(id)?, name))).transpose()
}

pub(super) async fn names(db: &mut PgConnection) -> Result<Vec<Author>> {
    sqlx::query_as::<_, (String, String)>(
        "SELECT user_id, name FROM bots ORDER BY created_at DESC, id LIMIT 1000",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(user, name)| {
        Ok(Author {
            user: stored_id(user)?,
            name,
        })
    })
    .collect()
}
