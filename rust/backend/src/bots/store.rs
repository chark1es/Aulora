//! Bots as they are stored, together with what access knows about them.
use crate::{Error, Result, access::Permissions, stored_id};
use aulora_api::{
    Id,
    bots::{Author, Bot, Language, Lost, Status},
};
use sqlx::{AssertSqlSafe, FromRow, PgConnection, Row, postgres::PgRow};

const SELECT: &str = "SELECT b.id, b.user_id, b.name, b.description, v.language,
        u.disabled_at IS NULL AS enabled, coalesce(m.bot_grants, 0) AS grants,
        coalesce(m.bot_scoped, false) AS scoped,
        (SELECT count(*) FROM bot_channels c WHERE c.user_id = b.user_id) AS channels,
        b.token_hint, b.created_by, b.created_at, b.revision, b.deployed, b.status,
        b.status_message, b.status_at,
        (SELECT h.user_id FROM bot_holders h WHERE h.bot_id = b.id AND h.held = 'code'
            AND h.lost_at IS NULL AND b.deployed IS NOT NULL) AS deployed_by,
        b.stands_still AND u.disabled_at IS NULL AS stands_still,
        ARRAY(SELECT held FROM bot_holders h WHERE h.bot_id = b.id AND h.lost_at IS NOT NULL
            ORDER BY held DESC) AS lost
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
        let channels: i64 = row.try_get("channels")?;
        let scoped: bool = row.try_get("scoped")?;
        let deployed_by: Option<String> = row.try_get("deployed_by")?;
        Ok(Self(Bot {
            id: id("id")?,
            user: id("user_id")?,
            name: row.try_get("name")?,
            description: row.try_get("description")?,
            language: language(row.try_get("language")?).ok_or_else(|| unknown("language"))?,
            enabled: row.try_get("enabled")?,
            grants: Permissions::from_bits(row.try_get::<i64, _>("grants")? as u64),
            limited_to: scoped.then_some(u32::try_from(channels).unwrap_or(u32::MAX)),
            token_hint: row.try_get("token_hint")?,
            created_by: id("created_by")?,
            created_at: row.try_get("created_at")?,
            revision: row.try_get("revision")?,
            deployed: row.try_get("deployed")?,
            deployed_by: deployed_by.and_then(Id::new),
            status: status(row.try_get("status")?).ok_or_else(|| unknown("status"))?,
            status_message: row.try_get("status_message")?,
            status_at: row.try_get("status_at")?,
            stands_still: row.try_get("stands_still")?,
            lost: row
                .try_get::<Vec<String>, _>("lost")?
                .into_iter()
                .map(|held| match &*held {
                    "token" => Ok(Lost::Token),
                    "code" => Ok(Lost::Code),
                    _ => Err(unknown("holder")),
                })
                .collect::<sqlx::Result<_>>()?,
        }))
    }
}

/// All of them as this person may see them, oldest first. There are never many.
pub(super) async fn list(db: &mut PgConnection, user: &Id, now: i64) -> Result<Vec<Bot>> {
    let sql = format!("{SELECT} ORDER BY b.created_at, b.id");
    let rows: Vec<Stored> = sqlx::query_as(AssertSqlSafe(sql))
        .fetch_all(&mut *db)
        .await?;
    let mut bots: Vec<Bot> = rows.into_iter().map(|row| row.0).collect();
    super::reach::discreet(db, user, &mut bots, now).await?;
    Ok(bots)
}

pub(super) async fn find(db: &mut PgConnection, bot: &Id) -> Result<Bot> {
    let sql = format!("{SELECT} AND b.id = $1");
    let row: Option<Stored> = sqlx::query_as(AssertSqlSafe(sql))
        .bind(bot.as_str())
        .fetch_optional(db)
        .await?;
    row.map(|row| row.0).ok_or_else(Error::not_found)
}

/// Where a bot may be. `None` is every channel that its grants reach.
pub(super) async fn channels(db: &mut PgConnection, bot: &Bot) -> Result<Option<Vec<Id>>> {
    if bot.limited_to.is_none() {
        return Ok(None);
    }
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT channel_id FROM bot_channels WHERE user_id = $1 ORDER BY channel_id",
    )
    .bind(bot.user.as_str())
    .fetch_all(db)
    .await?;
    let ids = ids.into_iter().map(stored_id);
    ids.collect::<Result<_>>().map(Some)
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

/// What those of these accounts are called that are bots, or were.
pub(super) async fn names(db: &mut PgConnection, users: &[Id]) -> Result<Vec<Author>> {
    let users: Vec<&str> = users.iter().map(Id::as_str).collect();
    sqlx::query_as::<_, (String, String)>("SELECT user_id, name FROM bots WHERE user_id = ANY($1)")
        .bind(users)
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
