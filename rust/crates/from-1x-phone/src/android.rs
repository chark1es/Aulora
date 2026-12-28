//! SQLite itself reads the store, and not Android's own classes: those end with an error at a
//! value of more than two megabytes.
use std::{io, path::Path, time::Duration};

use rusqlite::{Connection, ErrorCode, OpenFlags, params};

use crate::{
    ACTIVE, DRAFT, Entries, OUTBOX, PROFILES, Problem, SIGN_INS, SOUNDS, VOICE, is_wanted,
};

impl From<rusqlite::Error> for Problem {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => Self::Damaged,
            // Its words can name a file, and never what is in it.
            _ => Self::NotNow(io::Error::other(error)),
        }
    }
}

/// Nothing if there is no store. It may write, because 1.x can have been ended in the middle of
/// something, and then SQLite has to tidy up first.
fn open(path: &Path) -> Result<Option<Connection>, Problem> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let store = Connection::open_with_flags(path, flags)?;
    store.busy_timeout(Duration::from_secs(5))?;
    let tables: i64 = store.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'catalystLocalStorage'",
        [],
        |row| row.get(0),
    )?;
    // 1.x makes the table when it first keeps something.
    Ok((tables > 0).then_some(store))
}

pub fn read(path: &Path) -> Result<Option<Entries>, Problem> {
    let Some(store) = open(path)? else {
        return Ok(None);
    };
    let mut all = store.prepare(
        "SELECT CAST(key AS BLOB), CAST(value AS BLOB) FROM catalystLocalStorage
         WHERE key IN (?1, ?2, ?3, ?4) OR key GLOB ?5 OR key GLOB ?6 ORDER BY key",
    )?;
    let (outbox, draft) = (format!("{OUTBOX}*"), format!("{DRAFT}*"));
    let rows = all.query_map(
        params![PROFILES, ACTIVE, VOICE, SOUNDS, outbox, draft],
        |row| {
            // Half a character, which JavaScript allows, costs only itself.
            let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
            Ok((text(row.get(0)?), text(row.get(1)?)))
        },
    )?;
    let mut entries = rows.collect::<rusqlite::Result<Entries>>()?;
    entries.retain(|(key, _)| is_wanted(key));
    Ok(Some(entries))
}

pub fn forget(path: &Path) -> Result<(), Problem> {
    let Some(store) = open(path)? else {
        return Ok(());
    };
    store.pragma_update(None, "secure_delete", true)?;
    store.execute(
        "DELETE FROM catalystLocalStorage WHERE key GLOB ?1",
        params![format!("{SIGN_INS}*")],
    )?;
    // Each new token took the place of an older one, which is still in a page that nobody uses.
    store.execute_batch("VACUUM")?;
    // The first number says whether something else kept it from finishing.
    let busy: i64 = store.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    if busy != 0 {
        return Err(Problem::NotNow(io::ErrorKind::ResourceBusy.into()));
    }
    Ok(())
}
