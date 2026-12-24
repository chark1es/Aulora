use crate::{
    Error,
    rules::{
        session::{self, Event, Sends, State},
        watch::Watched,
    },
};
use sqlx::{PgConnection, Row, postgres::PgRow};
use std::ops::Range;

#[derive(Clone, Debug)]
pub(crate) struct Session {
    pub id: String,
    pub link: String,
    pub operation: String,
    pub uri: Vec<u8>,
    pub md5: String,
    pub size: u64,
    pub state: State,
    pub completion_known: bool,
    pub floor_seq: i64,
    pub boundary_revision: Option<String>,
    pub boundary_seq: Option<i64>,
    pub boundary_version: Option<i64>,
    pub payload_at: Option<i64>,
    pub status_at: Option<i64>,
    pub sends: Sends,
    pub resumes: i32,
    pub full_until: Option<i64>,
    pub retired: bool,
    pub created_at: i64,
}

impl Session {
    pub fn watched(&self) -> Watched {
        Watched {
            session: self.id.clone(),
            operation: self.operation.clone(),
            md5: self.md5.clone(),
            size: self.size,
            floor_seq: self.floor_seq,
            retired: self.retired,
        }
    }
}

fn session(row: &PgRow) -> Result<Session, sqlx::Error> {
    let range: Option<i64> = row.try_get("range_received")?;
    let range_at: Option<i64> = row.try_get("range_at")?;
    Ok(Session {
        id: row.try_get("id")?,
        link: row.try_get("link_id")?,
        operation: row.try_get("operation")?,
        uri: row.try_get("uri")?,
        md5: row.try_get("md5")?,
        size: row.try_get::<i64, _>("size")? as u64,
        state: State::parse(row.try_get("state")?).unwrap_or(State::Outstanding),
        completion_known: row.try_get("completion_known")?,
        floor_seq: row.try_get("floor_seq")?,
        boundary_revision: row.try_get("boundary_drive_revision")?,
        boundary_seq: row.try_get("boundary_seq")?,
        boundary_version: row.try_get("boundary_version")?,
        payload_at: row.try_get("payload_at")?,
        status_at: row.try_get("status_at")?,
        sends: Sends {
            payload_until: row.try_get("payload_until")?,
            prior_lease_until: row.try_get("prior_lease_until")?,
            range: range.zip(range_at).map(|(r, at)| (r as u64, at)),
            sent_since_range: row.try_get("sent_since_range")?,
        },
        resumes: row.try_get("resumes")?,
        full_until: row.try_get("full_until")?,
        retired: row.try_get("retired")?,
        created_at: row.try_get("created_at")?,
    })
}

pub(crate) struct NewSession<'a> {
    pub id: &'a str,
    pub link: &'a str,
    pub operation: &'a str,
    pub uri: &'a [u8],
    pub md5: &'a str,
    pub size: u64,
    pub at: i64,
}

pub(crate) async fn insert_session(
    db: &mut PgConnection,
    new: NewSession<'_>,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_sessions(id,link_id,operation,uri,md5,size,state,created_at,floor_seq)
         VALUES ($1,$2,$3,$4,$5,$6,'active',$7,
         (SELECT coalesce(max(seq),0) FROM drive_observations WHERE link_id=$2))",
    )
    .bind(new.id)
    .bind(new.link)
    .bind(new.operation)
    .bind(new.uri)
    .bind(new.md5)
    .bind(new.size as i64)
    .bind(new.at)
    .execute(&mut *db)
    .await?;
    sqlx::query("UPDATE drive_pushes SET session_id=$2 WHERE operation=$1")
        .bind(new.operation)
        .bind(new.id)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) async fn load_session(db: &mut PgConnection, id: &str) -> Result<Session, Error> {
    let row = sqlx::query("SELECT * FROM drive_sessions WHERE id=$1")
        .bind(id)
        .fetch_one(db)
        .await?;
    Ok(session(&row)?)
}

/// Every session ever made for a link, oldest first: digests are permanent.
pub(crate) async fn link_sessions(
    db: &mut PgConnection,
    link: &str,
) -> Result<Vec<Session>, Error> {
    let rows = sqlx::query("SELECT * FROM drive_sessions WHERE link_id=$1 ORDER BY created_at,id")
        .bind(link)
        .fetch_all(db)
        .await?;
    Ok(rows.iter().map(session).collect::<Result<_, _>>()?)
}

/// Apply one of R0's transitions. A session that leaves `active` keeps the
/// common pair it left at: the boundary of every later inspection (R7).
pub(crate) async fn advance(db: &mut PgConnection, id: &str, event: Event) -> Result<State, Error> {
    let row = sqlx::query("SELECT * FROM drive_sessions WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_one(&mut *db)
        .await?;
    let from = session(&row)?.state;
    let to = session::next(from, event).ok_or(Error::Invalid("no such session transition"))?;
    sqlx::query(
        "UPDATE drive_sessions s SET state=$2,
         boundary_revision=coalesce(s.boundary_revision, l.pair_revision),
         boundary_drive_revision=coalesce(s.boundary_drive_revision, l.pair_drive_revision),
         boundary_seq=coalesce(s.boundary_seq, l.pair_seq),
         boundary_version=coalesce(s.boundary_version, l.pair_version),
         previous_head=coalesce(s.previous_head, (SELECT revision_id FROM drive_observations o
            WHERE o.link_id=l.id AND o.version IS NOT NULL ORDER BY o.seq DESC LIMIT 1))
         FROM drive_links l WHERE s.id=$1 AND l.id=s.link_id",
    )
    .bind(id)
    .bind(to.as_str())
    .execute(db)
    .await?;
    Ok(to)
}

/// Record a payload-bearing send before it is made (R0).
pub(crate) async fn record_payload(
    db: &mut PgConnection,
    id: &str,
    now: i64,
    until: i64,
    bytes: Range<u64>,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_sessions SET payload_at=$2, payload_until=$3, sent_since_range=true,
         payload_from=$4, payload_to=$5 WHERE id=$1",
    )
    .bind(id)
    .bind(now)
    .bind(until)
    .bind(bytes.start as i64)
    .bind(bytes.end as i64)
    .execute(db)
    .await?;
    Ok(())
}

/// Takeover: the dead worker's lease bounds what it may still have had on the
/// way (R7).
pub(crate) async fn record_prior_lease(
    db: &mut PgConnection,
    link: &str,
    lease_until: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_sessions SET prior_lease_until=$2
         WHERE link_id=$1 AND state IN ('active','outstanding')",
    )
    .bind(link)
    .bind(lease_until)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn record_range(
    db: &mut PgConnection,
    id: &str,
    received: u64,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_sessions SET range_received=$2, range_at=$3, sent_since_range=false
         WHERE id=$1",
    )
    .bind(id)
    .bind(received as i64)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// One of the session's columns that a step sets on its own.
pub(crate) enum Mark {
    Status(i64),
    Floor(i64),
    CompletionKnown,
    Resumed,
    FullUntil(i64),
    Retired,
    RetireOwed,
}

pub(crate) async fn mark_session(db: &mut PgConnection, id: &str, mark: Mark) -> Result<(), Error> {
    let (set, value) = match mark {
        Mark::Status(at) => ("status_at=$2", at),
        Mark::Floor(seq) => ("floor_seq=$2", seq),
        Mark::CompletionKnown => ("completion_known=true", 0),
        Mark::Resumed => ("resumes=resumes+1", 0),
        Mark::FullUntil(at) => ("full_until=coalesce(full_until,$2)", at),
        Mark::Retired => ("retired=true", 0),
        Mark::RetireOwed => ("retire_owed=true", 0),
    };
    // `set` is one of the literals above.
    let query = format!("UPDATE drive_sessions SET {set} WHERE id=$1 AND $2::bigint IS NOT NULL");
    sqlx::query(&query).bind(id).bind(value).execute(db).await?;
    Ok(())
}
