//! Two-way Drive sync, server side: links, the observation ledger, discovery
//! through Changes, pull, in-place push with proven commit (M0d slice 3a), and
//! the recovery of what a push displaced (3b). See the README for the design and
//! what is left to later slices.

mod disclosure;
mod drive;
mod engine;
pub mod rules;
mod store;

pub use disclosure::before_linking;
pub use drive::{
    Account, Call, Change, ChangePage, ChangesQuery, Chunk, CompletedFile, Drive, DriveError,
    Grant, Grantee, Head, Metadata, NewFile, Permission, PermissionPage, Reply, RevisionMeta,
    RevisionPage, Role, SessionUri, UploadReply,
};
#[cfg(feature = "synthetic")]
pub use engine::SyntheticDrive;
pub use engine::{
    Affected, Capture, CopyStatus, Delivery, Engine, GapNote, Ids, Inbox, LinkStatus, Notice,
    Outcome, Pick, Pins, Planted, Repicked, Setup, Time, Unreached, end_grants, grants_stop,
    links_of,
};
pub use store::{Ending, JobKind, LinkState, waiting_since};

#[cfg(feature = "standalone")]
use sqlx::PgPool;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("file log: {0}")]
    Files(#[from] aulora_files::Error),
    #[error("Drive: {0}")]
    Drive(#[from] DriveError),
    /// Another worker holds the link now. This one stops where it is.
    #[error("the claim is stale")]
    Stale,
    #[error("{0}")]
    Invalid(&'static str),
}

/// The sync tables. They go on top of the file log's.
pub const SCHEMA: &str = include_str!("../migrations/0001_sync.sql");

/// What ending a link needs, on top of [`SCHEMA`].
pub const ENDS: &str = include_str!("../migrations/0002_end.sql");

/// What telling a revision that is gone from one that can't be read needs, on top of [`ENDS`].
pub const MISSED: &str = include_str!("../migrations/0003_missed.sql");

/// What each send could know, and names of copies that are still to be given, on top of [`MISSED`].
pub const SENDS: &str = include_str!("../migrations/0004_sends_and_names.sql");

/// Apply the log's standalone schema and the sync tables, once.
#[cfg(feature = "standalone")]
pub async fn migrate(pool: &PgPool) -> Result<(), Error> {
    aulora_files::migrate(pool).await?;
    let mut tx = aulora_files::tx::read_committed(pool).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('aulora-sync-schema'))")
        .execute(&mut *tx)
        .await?;
    let applied = sqlx::query_scalar::<_, bool>("SELECT to_regclass('drive_links') IS NOT NULL")
        .fetch_one(&mut *tx)
        .await?;
    if !applied {
        sqlx::raw_sql(SCHEMA).execute(&mut *tx).await?;
    }
    let ends = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT FROM pg_attribute WHERE attrelid=to_regclass('drive_links')
         AND attname='ended_at' AND NOT attisdropped)",
    )
    .fetch_one(&mut *tx)
    .await?;
    if !ends {
        sqlx::raw_sql(ENDS).execute(&mut *tx).await?;
    }
    let missed = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT FROM pg_attribute WHERE attrelid=to_regclass('drive_revisions')
         AND attname='missed' AND NOT attisdropped)",
    )
    .fetch_one(&mut *tx)
    .await?;
    if !missed {
        sqlx::raw_sql(MISSED).execute(&mut *tx).await?;
    }
    let sends = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT FROM pg_attribute WHERE attrelid=to_regclass('drive_copies')
         AND attname='name_at' AND NOT attisdropped)",
    )
    .fetch_one(&mut *tx)
    .await?;
    if !sends {
        sqlx::raw_sql(SENDS).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
