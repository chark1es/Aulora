//! SQLite itself reads the store, and not Android's own classes: those end with an error at a
//! value of more than two megabytes.
use std::{io, path::Path, time::Duration};

use rusqlite::{Connection, ErrorCode, OpenFlags, params};

use crate::{Entries, Problem};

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

/// The value of a key that isn't wanted stays where it is.
pub fn read(path: &Path, wanted: fn(&str) -> bool) -> Result<Option<Entries>, Problem> {
    let Some(store) = open(path)? else {
        return Ok(None);
    };
    let mut all = store.prepare(
        "SELECT CAST(key AS BLOB), CAST(value AS BLOB) FROM catalystLocalStorage ORDER BY key",
    )?;
    let rows = all.query_map([], |row| {
        let key = text(row.get(0)?);
        let value = if wanted(&key) {
            text(row.get(1)?)
        } else {
            String::new()
        };
        Ok((key, value))
    })?;
    let mut entries = rows.collect::<rusqlite::Result<Entries>>()?;
    entries.retain(|(key, _)| wanted(key));
    Ok(Some(entries))
}

/// Half a character, which JavaScript allows, costs only itself.
fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Removes every key that `goes`, and puts other values under the `new` ones, in one step.
pub fn change(
    path: &Path,
    goes: &dyn Fn(&str) -> bool,
    new: &[(&str, String)],
) -> Result<(), Problem> {
    let Some(store) = open(path)? else {
        return Ok(());
    };
    store.pragma_update(None, "secure_delete", true)?;
    let mut rows = vec![];
    {
        let mut all = store.prepare("SELECT rowid, CAST(key AS BLOB) FROM catalystLocalStorage")?;
        let found = all.query_map([], |row| Ok((row.get::<_, i64>(0)?, text(row.get(1)?))))?;
        for row in found {
            let (row, key) = row?;
            if goes(&key) {
                rows.push(row);
            }
        }
    }
    // It ends without any change if one of them fails.
    let all = store.unchecked_transaction()?;
    for row in rows {
        all.execute(
            "DELETE FROM catalystLocalStorage WHERE rowid = ?1",
            params![row],
        )?;
    }
    for (key, value) in new {
        all.execute(
            "UPDATE catalystLocalStorage SET value = ?2 WHERE key = ?1",
            params![key, value],
        )?;
    }
    all.commit()?;
    // An older value can still be in a page that nobody uses.
    store.execute_batch("VACUUM")?;
    // The first number says whether something else kept it from finishing.
    let busy: i64 = store.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    if busy != 0 {
        return Err(Problem::NotNow(io::ErrorKind::ResourceBusy.into()));
    }
    Ok(())
}
