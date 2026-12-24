use crate::{
    Error,
    rules::{
        proof::Bound,
        pull::{Content, Pair},
    },
};
use sqlx::{PgConnection, Row, postgres::PgRow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    Active,
    /// No push until what is owed is done. Pulls go on.
    Blocked,
    /// Nothing moves.
    Stopped,
}

impl LinkState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Blocked => "blocked",
            Self::Stopped => "stopped",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Link {
    pub id: String,
    pub file: String,
    pub drive_file: String,
    pub grant: String,
    pub reference: String,
    pub holder: String,
    pub grant_revoked: bool,
    pub drive_id: Option<String>,
    pub audience: String,
    pub state: LinkState,
    pub reason: Option<String>,
    pub notice: Option<String>,
    pub pair: Pair,
    pub generation: i64,
    pub lease_until: i64,
}

impl Link {
    /// The log its changes come through: the grant's own, or the shared drive's.
    pub fn log(&self) -> &str {
        self.drive_id.as_deref().unwrap_or("user")
    }

    pub fn shared(&self) -> bool {
        self.drive_id.is_some()
    }
}

fn link(row: &PgRow) -> Result<Link, sqlx::Error> {
    let state: String = row.try_get("status")?;
    Ok(Link {
        id: row.try_get("id")?,
        file: row.try_get("file_id")?,
        drive_file: row.try_get("drive_file_id")?,
        grant: row.try_get("grant_id")?,
        reference: row.try_get("reference")?,
        holder: row.try_get("member")?,
        grant_revoked: row.try_get("revoked")?,
        drive_id: row.try_get("drive_id")?,
        audience: row.try_get("audience")?,
        state: match state.as_str() {
            "active" => LinkState::Active,
            "blocked" => LinkState::Blocked,
            _ => LinkState::Stopped,
        },
        reason: row.try_get("reason")?,
        notice: row.try_get("notice")?,
        pair: Pair {
            revision: row.try_get("pair_revision")?,
            drive_revision: row.try_get("pair_drive_revision")?,
            content: Content {
                md5: row.try_get("pair_md5")?,
                size: row.try_get::<i64, _>("pair_size")? as u64,
                sha: row.try_get("pair_sha")?,
            },
        },
        generation: row.try_get("generation")?,
        lease_until: row.try_get("lease_until")?,
    })
}

const LINK: &str = "SELECT l.*, g.reference, g.member, g.revoked FROM drive_links l
    JOIN drive_grants g ON g.id=l.grant_id WHERE l.id=$1";

pub(crate) async fn load_link(db: &mut PgConnection, id: &str) -> Result<Link, Error> {
    let row = sqlx::query(LINK)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(Error::Invalid("unknown link"))?;
    Ok(link(&row)?)
}

/// Lock the link row (position 5 in the lock order) and check the claim. Never
/// `FOR UPDATE`: that also stops the foreign-key check of whoever inserts a job
/// for the link, who may hold the very job this transaction queues next.
pub(crate) async fn lock_link(
    db: &mut PgConnection,
    id: &str,
    generation: i64,
) -> Result<Link, Error> {
    let row = sqlx::query(&format!("{LINK} FOR NO KEY UPDATE OF l"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(Error::Invalid("unknown link"))?;
    let link = link(&row)?;
    if link.generation != generation {
        return Err(Error::Stale);
    }
    Ok(link)
}

/// Move the common pair. Only the caller knows that both sides hold the bytes.
pub(crate) async fn set_pair(
    db: &mut PgConnection,
    link: &str,
    pair: &Pair,
    bound: Bound,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_links SET pair_revision=$2, pair_drive_revision=$3, pair_md5=$4,
         pair_size=$5, pair_seq=$6, pair_sha=$7,
         pair_version=$8 WHERE id=$1",
    )
    .bind(link)
    .bind(pair.revision)
    .bind(&pair.drive_revision)
    .bind(&pair.content.md5)
    .bind(pair.content.size as i64)
    .bind(bound.seq)
    .bind(&pair.content.sha)
    .bind(bound.version)
    .execute(db)
    .await?;
    Ok(())
}

/// Block or stop a link. A stopped link stays stopped, and keeps its reason; a
/// block is remembered through a stop, so that lifting one leaves the other.
pub(crate) async fn halt(
    db: &mut PgConnection,
    link: &str,
    state: LinkState,
    reason: &str,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_links l SET
         blocked_by=CASE WHEN $2='blocked' THEN coalesce(blocked_by,$3) ELSE blocked_by END,
         status=CASE WHEN worse THEN $2 ELSE status END,
         reason=CASE WHEN worse THEN $3 ELSE reason END
         FROM (SELECT id AS link, status='active' OR (status='blocked' AND $2='stopped') AS worse
               FROM drive_links WHERE id=$1 FOR NO KEY UPDATE) now WHERE l.id=now.link",
    )
    .bind(link)
    .bind(state.as_str())
    .bind(reason)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn set_notice(
    db: &mut PgConnection,
    link: &str,
    notice: Option<&str>,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_links SET notice=$2 WHERE id=$1")
        .bind(link)
        .bind(notice)
        .execute(db)
        .await?;
    Ok(())
}
