use crate::{
    Error,
    rules::pull::{Content, Pair},
    store::{self, Divergence},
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
    /// The grant was disconnected or the link has ended: Drive is asked nothing more
    /// for it.
    pub cut_off: bool,
    pub ended: bool,
    pub drive_id: Option<String>,
    pub audience: String,
    /// The worst of the open halts.
    pub state: LinkState,
    pub pair: Pair,
    /// The version that confirmed the pair's Drive revision as head.
    pub pair_version: i64,
    pub generation: i64,
    pub lease_until: i64,
    /// For a conflicted copy: the link of its original.
    pub copy_of: Option<String>,
    /// The holder's address in Drive.
    pub address: String,
    /// Open while the sides differ and nobody's resolution has reached Drive.
    pub divergence: Option<Divergence>,
}

impl Link {
    /// Drive's side as Aulora last had it, and the version that confirmed it: the
    /// common pair, or while the sides differ the tip of Drive's own branch.
    pub fn against(&self) -> (&Pair, i64) {
        match &self.divergence {
            None => (&self.pair, self.pair_version),
            Some(d) => match &d.delivered {
                Some((pair, version)) => (pair, *version),
                None => (&d.side, d.version),
            },
        }
    }

    /// The log its changes come through: the grant's own, or the shared drive's.
    pub fn log(&self) -> &str {
        self.drive_id.as_deref().unwrap_or("user")
    }

    pub fn shared(&self) -> bool {
        self.drive_id.is_some()
    }
}

fn link(row: &PgRow) -> Result<Link, sqlx::Error> {
    let state: String = row.try_get("state")?;
    Ok(Link {
        id: row.try_get("id")?,
        file: row.try_get("file_id")?,
        drive_file: row.try_get("drive_file_id")?,
        grant: row.try_get("grant_id")?,
        reference: row.try_get("reference")?,
        holder: row.try_get("member")?,
        cut_off: row.try_get("cut_off")?,
        ended: row.try_get::<Option<i64>, _>("ended_at")?.is_some(),
        drive_id: row.try_get("drive_id")?,
        audience: row.try_get("audience")?,
        state: match state.as_str() {
            "active" => LinkState::Active,
            "blocked" => LinkState::Blocked,
            _ => LinkState::Stopped,
        },
        pair: Pair {
            revision: row.try_get("pair_revision")?,
            drive_revision: row.try_get("pair_drive_revision")?,
            content: Content {
                md5: row.try_get("pair_md5")?,
                size: row.try_get::<i64, _>("pair_size")? as u64,
                sha: row.try_get("pair_sha")?,
            },
        },
        pair_version: row.try_get("pair_version")?,
        generation: row.try_get("generation")?,
        lease_until: row.try_get("lease_until")?,
        copy_of: row.try_get("copy_of")?,
        address: row.try_get("address")?,
        divergence: None,
    })
}

const LINK: &str = "SELECT l.*, drive_state(l.id) AS state, g.reference, g.member, g.address,
      g.revoked OR l.ended_at IS NOT NULL AS cut_off
    FROM drive_links l JOIN drive_grants g ON g.id=l.grant_id WHERE l.id=$1";

pub(crate) async fn find_link(db: &mut PgConnection, id: &str) -> Result<Option<Link>, Error> {
    let row = sqlx::query(LINK).bind(id).fetch_optional(&mut *db).await?;
    let Some(row) = row else { return Ok(None) };
    let divergence = store::divergence(db, id).await?;
    let link = link(&row)?;
    Ok(Some(Link { divergence, ..link }))
}

pub(crate) async fn load_link(db: &mut PgConnection, id: &str) -> Result<Link, Error> {
    let found = find_link(db, id).await?;
    found.ok_or(Error::Invalid("unknown link"))
}

/// Lock the link row (position 5 in the lock order) and check the claim. Never
/// `FOR UPDATE`: that also stops the foreign-key check of whoever inserts a job
/// for the link, who may hold the very job this transaction queues next.
pub(crate) async fn lock_link(
    db: &mut PgConnection,
    id: &str,
    generation: i64,
) -> Result<Link, Error> {
    super::lock_ledger(db, id).await?;
    // A statement of its own: one that waited for the lock would still see the
    // grant and the halts as they were before it.
    let link = load_link(db, id).await?;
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
    version: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_links SET pair_revision=$2, pair_drive_revision=$3, pair_md5=$4,
         pair_size=$5, pair_sha=$6, pair_version=$7 WHERE id=$1",
    )
    .bind(link)
    .bind(pair.revision)
    .bind(&pair.drive_revision)
    .bind(&pair.content.md5)
    .bind(pair.content.size as i64)
    .bind(&pair.content.sha)
    .bind(version)
    .execute(db)
    .await?;
    Ok(())
}

/// Open a reason why the link does not go on, unless it is open already.
pub(crate) async fn halt(
    db: &mut PgConnection,
    link: &str,
    state: LinkState,
    reason: &str,
    at: i64,
) -> Result<(), Error> {
    // The import's transaction has one snapshot, taken before it gets the
    // link's lock. Changing the row makes it start again.
    sqlx::query("UPDATE drive_links SET generation=generation WHERE id=$1")
        .bind(link)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "INSERT INTO drive_halts(link_id,state,reason,at) VALUES ($1,$2,$3,$4)
         ON CONFLICT (link_id,reason) WHERE closed_at IS NULL DO NOTHING",
    )
    .bind(link)
    .bind(state.as_str())
    .bind(reason)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// Close one reason, and no other. Says whether it was open.
pub(crate) async fn lift(
    db: &mut PgConnection,
    link: &str,
    reason: &str,
    at: i64,
) -> Result<bool, Error> {
    let closed = sqlx::query(
        "UPDATE drive_halts SET closed_at=$3 WHERE link_id=$1 AND reason=$2 AND closed_at IS NULL",
    )
    .bind(link)
    .bind(reason)
    .bind(at)
    .execute(db)
    .await?;
    Ok(closed.rows_affected() > 0)
}

/// Close every open reason that begins like this.
pub(crate) async fn lift_those(
    db: &mut PgConnection,
    link: &str,
    beginning: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_halts SET closed_at=$3
         WHERE link_id=$1 AND starts_with(reason,$2) AND closed_at IS NULL",
    )
    .bind(link)
    .bind(beginning)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}
