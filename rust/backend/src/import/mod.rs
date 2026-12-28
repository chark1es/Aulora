//! The one move from a frozen 1.x server into an empty 2.0 database.
//!
//! `aulora import <directory> --digest <sha256>` checks the export, then copies
//! it in small transactions. `aulora import --verify <directory>` reads the
//! export again and compares it with the database. Until that has passed, the
//! server refuses to start. `docs/rust-redesign/import.md` has the procedure and
//! shows how a feature adds its importer.
mod access;
mod check;
mod decisions;
mod fields;
mod identity;
mod meter;
mod push;
mod report;
mod run;
mod sealed;
mod source;
mod tables;
mod target;

pub use check::Problems;
pub(crate) use fields::from_hex;
pub use fields::{Mask, Ms, Whole};
pub(crate) use identity::oldest;
pub use report::Report;
pub use run::{Interrupted, run, verify};
pub use source::{Manifest, Source};
pub use target::{Check, Import, LARGE_SETS, Old, Part, Reference, Target, USER};
pub(crate) use target::{CheckEntry, Entry};

use crate::{Module, Settings, State};
use anyhow::{anyhow, bail};
use sqlx::PgPool;

/// The last 1.x release. Only its export may become a real server. M10 sets
/// this when that release exists.
pub const RELEASE: Option<(&str, &str)> = None;

/// Set to `1` to look at a rehearsal. Such a server runs no jobs.
const OPEN_REHEARSAL: &str = "AULORA_OPEN_REHEARSAL";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub revision: String,
}

#[derive(Clone, Debug)]
pub struct Options {
    /// SHA-256 of the manifest, as `bridge export` printed it.
    pub digest: String,
    /// Accepts any 1.x build and parts without an importer. The database can
    /// never become a real server.
    pub rehearsal: bool,
    /// Tests name a release of their own.
    pub release: Option<Release>,
    /// For tests: ends the run at this transaction, as a crash would. Even
    /// numbers end just before a commit, odd ones just after it.
    pub interrupt: Option<u32>,
}

impl Options {
    pub fn new(digest: impl Into<String>) -> Self {
        Self {
            digest: digest.into(),
            rehearsal: false,
            release: RELEASE.map(|(version, revision)| Release {
                version: version.into(),
                revision: revision.into(),
            }),
            interrupt: None,
        }
    }
}

pub fn module() -> Module {
    let module = Module::new()
        .migration(
            1800,
            "import",
            include_str!("../../migrations/1800_import.sql"),
        )
        .migration(
            1801,
            "import notes row",
            include_str!("../../migrations/1801_import_notes_row.sql"),
        );
    let module = access::importers(identity::importers(module));
    push::importers(module).import::<run::KeyVersions>()
}

/// How far an import has come.
#[derive(Clone, Copy, Debug)]
struct Progress {
    rehearsal: bool,
    finished: bool,
    verified: bool,
    opened: bool,
}

async fn progress(pool: &PgPool) -> anyhow::Result<Option<Progress>> {
    let row = sqlx::query_as::<_, (bool, bool, bool, bool)>(
        "SELECT rehearsal, finished_at IS NOT NULL, verified_at IS NOT NULL, opened_at IS NOT NULL
         FROM imports",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(rehearsal, finished, verified, opened)| Progress {
        rehearsal,
        finished,
        verified,
        opened,
    }))
}

/// The import that this database comes from, if any. A server without the import
/// feature has no such table.
async fn origin(pool: &PgPool) -> anyhow::Result<Option<Progress>> {
    let known: bool = sqlx::query_scalar("SELECT to_regclass('imports') IS NOT NULL")
        .fetch_one(pool)
        .await?;
    if known {
        progress(pool).await
    } else {
        Ok(None)
    }
}

/// Why a server on a rehearsal is held.
pub(crate) const REHEARSAL: &str = "it is a rehearsal of the move from 1.x";

/// Such a database has the real server's people and secrets, so whoever builds
/// a server on it, also to verify it, must reach nobody.
pub(crate) async fn is_rehearsal(pool: &PgPool) -> anyhow::Result<bool> {
    Ok(origin(pool).await?.is_some_and(|import| import.rehearsal))
}

/// Whether the operator means to look at a rehearsal.
fn wants_rehearsal(settings: &Settings) -> bool {
    settings.env.get(OPEN_REHEARSAL) == Some("1")
}

/// Why no server starts on this database, in words for the operator.
pub async fn refusal(pool: &PgPool, settings: &Settings) -> anyhow::Result<Option<String>> {
    Ok(may_start(pool, settings).await.err().map(|e| e.to_string()))
}

/// Refuses to build a server on half an import.
pub(crate) async fn may_start(pool: &PgPool, settings: &Settings) -> anyhow::Result<()> {
    let Some(progress) = origin(pool).await? else {
        return Ok(());
    };
    if !progress.finished {
        bail!(
            "the import from 1.x isn't finished. Run \"aulora import\" again with the same export. \
             The old server is still the real one"
        );
    }
    if !progress.verified {
        bail!(
            "the import from 1.x isn't verified. Run \"aulora import --verify <directory>\" first. \
             The old server is still the real one"
        );
    }
    // Somebody forgot --rehearsal. Such a server would write to everyone, while the old
    // one still runs. Once it was opened it is the real one, and must start again.
    if !progress.rehearsal && !progress.opened && wants_rehearsal(settings) {
        bail!(
            "{OPEN_REHEARSAL}=1 is set, but this import isn't a rehearsal. A server on it is the \
             real one, and sends mail and notifications to everybody. If this is the real move, \
             take {OPEN_REHEARSAL} out of the settings. If not, import into an empty database \
             again, with --rehearsal"
        );
    }
    if progress.rehearsal && !wants_rehearsal(settings) {
        bail!(
            "this database is a rehearsal and must not become the real server. Set \
             {OPEN_REHEARSAL}=1 to look at it, and import into an empty database for the real move"
        );
    }
    Ok(())
}

/// Marks that people can write from now on, so that the import can't run or be
/// verified any more. Call it before the server listens. Returns whether jobs
/// may run: a rehearsal must not reach anyone.
pub async fn open(state: &State) -> anyhow::Result<bool> {
    let rehearsal: Option<bool> = sqlx::query_scalar(
        "UPDATE imports SET opened_at = coalesce(opened_at, $1) WHERE verified_at IS NOT NULL
         RETURNING rehearsal",
    )
    .bind(state.now())
    .fetch_optional(state.pool())
    .await?;
    if rehearsal.is_none() && origin(state.pool()).await?.is_some() {
        // It was verified when this server began to start.
        bail!(
            "the import from 1.x is being verified again. Start the server once that is done. \
             The old server is still the real one"
        );
    }
    Ok(rehearsal != Some(true))
}

fn plain(e: crate::Error) -> anyhow::Error {
    anyhow!(e.detail())
}

/// The parts of 1.x tables that none of these features imports, as feature and
/// table.
pub fn missing(features: &[Module]) -> anyhow::Result<Vec<(&'static str, &'static str)>> {
    Ok(tables::Plan::new(features)?.missing)
}
