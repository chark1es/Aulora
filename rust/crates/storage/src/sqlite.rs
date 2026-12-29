//! SQLite for desktop, iOS and Android. One directory, one database and one
//! process per account.
use crate::{
    Account, Error, Result,
    backend::{Address, Backend, Cell, CommitError, Range, Table, Tag, Write},
    private,
};
use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, Row, TransactionBehavior, params,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Version of the tables below, kept in `user_version`. The store versions
/// its records separately.
const LAYOUT: i32 = 1;
const TABLES: &str = "
    BEGIN EXCLUSIVE;
    CREATE TABLE cells(
        id INTEGER PRIMARY KEY,
        scope BLOB NOT NULL,
        tbl INTEGER NOT NULL,
        key BLOB NOT NULL,
        position INTEGER NOT NULL,
        value BLOB NOT NULL,
        UNIQUE(scope, tbl, key)
    ) STRICT;
    CREATE INDEX cells_in_order ON cells(scope, tbl, position, key);
    PRAGMA user_version = 1;
    COMMIT;";

/// This file says that nobody may read the store any more, and that it has to go.
const DENIED: &str = "denied";

/// Called before each durable step. Tests fail or kill the process here.
pub type StepHook = Box<dyn FnMut(&'static str) -> std::io::Result<()> + Send>;

/// Keeps every other process out while a store is open.
///
/// On Unix a process that this one starts holds a copy of the open file until
/// it runs its own program. The system releases the lock once every copy is
/// closed, or at once when any copy unlocks it. So unlock instead of only
/// closing the file, or a store can't be opened again while a helper starts.
struct Lock(fs::File);

impl Lock {
    fn acquire(path: &Path) -> Result<Self> {
        let file = private::file(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(fs::TryLockError::WouldBlock) => Err(Error::InUse),
            Err(fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the file is the fallback.
        let _ = self.0.unlock();
    }
}

pub struct SqliteBackend {
    dir: PathBuf,
    db: Option<Connection>,
    blocked: bool,
    hook: Option<StepHook>,
    // Declared last, so the database closes before another process may enter.
    _lock: Lock,
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        // SQLite's own text can name the file.
        match error.sqlite_error() {
            Some(cause) if cause.code == ErrorCode::DatabaseBusy => Self::InUse,
            Some(cause)
                if matches!(
                    cause.code,
                    ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase
                ) =>
            {
                Self::Damaged("database file")
            }
            Some(cause) => Self::Storage(format!("SQLite error {}", cause.extended_code)),
            None => Self::Storage("unexpected SQLite result".into()),
        }
    }
}

fn cell(row: &Row<'_>) -> rusqlite::Result<Cell> {
    Ok(Cell {
        key: row.get(0)?,
        position: row.get(1)?,
        value: row.get(2)?,
    })
}

impl SqliteBackend {
    /// Opens the account's directory under `root`, which belongs to Aulora.
    /// Fails with [`Error::InUse`] while another process has it open.
    pub fn open(root: &Path, account: &Account) -> Result<Self> {
        Self::enter(root.join(account.storage_name()), false)
    }

    /// Opens a store only to clear it with [`crate::Store::clear`], even when
    /// the file is damaged or was written by a newer version.
    pub fn open_to_clear(root: &Path, account: &Account) -> Result<Self> {
        Self::enter(root.join(account.storage_name()), true)
    }

    /// Marks a store, so that nobody reads it any more and a later start finishes clearing it,
    /// see [`SqliteBackend::marked`]. It needs no lock and waits for nothing that the store does.
    /// Without a store there is nothing to mark.
    pub fn mark(root: &Path, account: &Account) -> Result<()> {
        let dir = root.join(account.storage_name());
        if !dir.try_exists()? {
            return Ok(());
        }
        private::file(&dir.join(DENIED))?.sync_all()?;
        private::sync_directory(&dir)
    }

    /// The [`Account::storage_name`] of every store that is marked and still there.
    pub fn marked(root: &Path) -> Vec<String> {
        let dirs = fs::read_dir(root).into_iter().flatten().flatten();
        let marked = dirs.filter(|dir| dir.path().join(DENIED).try_exists().unwrap_or(false));
        marked
            .filter_map(|dir| dir.file_name().into_string().ok())
            .collect()
    }

    /// Opens one of those to clear it with [`crate::Store::clear_marked`]. Nobody knows any more
    /// whose it was.
    pub fn open_marked(root: &Path, name: &str) -> Result<Self> {
        Self::enter(root.join(name), true)
    }

    fn enter(dir: PathBuf, clear: bool) -> Result<Self> {
        private::directory(&dir)?;
        let lock = Lock::acquire(&dir.join("lock"))?;
        let file = dir.join("store.db");
        // An empty file is what a failed erase leaves when it can write no
        // marker. A crash during creation also leaves one and loses nothing.
        let emptied = file.try_exists()? && fs::metadata(&file)?.len() == 0;
        let mut backend = Self {
            blocked: clear || emptied || dir.join(DENIED).try_exists()?,
            dir,
            db: None,
            hook: None,
            _lock: lock,
        };
        match backend.connect() {
            Ok(db) => backend.db = Some(db),
            // Blocked records are never read, so they only have to go away.
            Err(_) if backend.blocked => backend.truncate()?,
            Err(error) => return Err(error),
        }
        Ok(backend)
    }

    /// Whether the store with this [`Account::storage_name`] still has something, for an app
    /// that keeps more beside it. False after signing out. Also true if that can't be told,
    /// so that nothing is deleted by mistake.
    pub fn holds(root: &Path, name: &str) -> bool {
        let dir = root.join(name);
        let denied = dir.join(DENIED).try_exists().unwrap_or(false);
        let is_there = match fs::metadata(dir.join("store.db")) {
            Ok(file) => file.len() > 0,
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        };
        is_there && !denied
    }

    #[doc(hidden)]
    pub fn set_step_hook(&mut self, hook: StepHook) {
        self.hook = Some(hook);
    }

    fn step(&mut self, name: &'static str) -> Result<()> {
        match &mut self.hook {
            Some(hook) => Ok(hook(name)?),
            None => Ok(()),
        }
    }

    fn connect(&self) -> Result<Connection> {
        let path = self.dir.join("store.db");
        // SQLite gives its journal the database's permissions.
        drop(private::file(&path)?);
        let db = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        // Nothing here changes the file, so a newer layout stays untouched.
        db.execute_batch(
            "PRAGMA locking_mode = EXCLUSIVE;
             PRAGMA trusted_schema = OFF;
             PRAGMA cell_size_check = ON;
             PRAGMA temp_store = MEMORY;",
        )?;
        let layout: i32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if layout > LAYOUT {
            return Err(Error::NewerSchema {
                found: layout.unsigned_abs(),
                supported: LAYOUT.unsigned_abs(),
            });
        }
        // One connection owns the file, so the log needs no shared memory.
        // FULL syncs the log on every commit. On Apple systems fullfsync also
        // empties the drive's cache.
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA fullfsync = ON;
             PRAGMA checkpoint_fullfsync = ON;
             PRAGMA secure_delete = ON;",
        )?;
        if layout == 0 {
            db.execute_batch(TABLES)?;
            private::sync_directory(&self.dir)?;
        }
        Ok(db)
    }

    fn db(&self) -> Result<&Connection> {
        self.db.as_ref().ok_or(Error::Denied)
    }

    fn files(&self) -> [PathBuf; 3] {
        ["store.db", "store.db-wal", "store.db-journal"].map(|name| self.dir.join(name))
    }

    /// Empties the files in place, which can work when nothing else does.
    fn truncate(&mut self) -> Result<()> {
        self.db = None;
        self.step("truncate")?;
        for path in self.files() {
            match fs::File::options().write(true).truncate(true).open(path) {
                Ok(file) => file.sync_all()?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    fn delete_all(&mut self) -> Result<()> {
        self.step("erase")?;
        if self.db.is_none() {
            self.db = Some(self.connect()?);
        }
        self.db()?.execute("DELETE FROM cells", [])?;
        self.scrub()
    }

    fn apply(&mut self, writes: &[Write]) -> Result<(), CommitError> {
        let rejected = |error: rusqlite::Error| CommitError::Rejected(error.into());
        let db = self
            .db
            .as_mut()
            .ok_or(CommitError::Rejected(Error::Denied))?;
        let transaction = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(rejected)?;
        for write in writes {
            match write {
                Write::Put {
                    at,
                    position,
                    value,
                } => transaction
                    .prepare_cached(
                        "INSERT INTO cells(scope, tbl, key, position, value)
                         VALUES (?1, ?2, ?3, ?4, ?5)
                         ON CONFLICT(scope, tbl, key)
                         DO UPDATE SET position = excluded.position, value = excluded.value",
                    )
                    .and_then(|mut insert| {
                        insert.execute(params![at.scope, at.table.0, at.key, position, value])
                    }),
                Write::Delete(at) => transaction
                    .prepare_cached("DELETE FROM cells WHERE scope = ?1 AND tbl = ?2 AND key = ?3")
                    .and_then(|mut delete| delete.execute(params![at.scope, at.table.0, at.key])),
                Write::DeleteScope(scope) => transaction
                    .prepare_cached("DELETE FROM cells WHERE scope = ?1")
                    .and_then(|mut delete| delete.execute(params![scope])),
            }
            .map_err(rejected)?;
        }
        if let Some(hook) = &mut self.hook {
            hook("commit").map_err(|error| CommitError::Rejected(error.into()))?;
        }
        // The log may already hold the commit when its sync reports an error.
        transaction
            .commit()
            .map_err(|error| CommitError::Uncertain(error.into()))
    }
}

impl Backend for SqliteBackend {
    fn get(&self, at: &Address) -> Result<Option<Cell>> {
        Ok(self
            .db()?
            .prepare_cached(
                "SELECT key, position, value FROM cells
                 WHERE scope = ?1 AND tbl = ?2 AND key = ?3",
            )?
            .query_row(params![at.scope, at.table.0, at.key], cell)
            .optional()?)
    }

    fn list(&self, table: Table, scope: &Tag, range: Range) -> Result<Vec<Cell>> {
        // Row values let the index seek straight to the first cell.
        let sql = if range.descending {
            "SELECT key, position, value FROM cells
             WHERE scope = ?1 AND tbl = ?2 AND (position, key) < (?3, ?4)
             ORDER BY position DESC, key DESC LIMIT ?5"
        } else {
            "SELECT key, position, value FROM cells
             WHERE scope = ?1 AND tbl = ?2 AND (position, key) > (?3, ?4)
             ORDER BY position, key LIMIT ?5"
        };
        let limit = i64::try_from(range.limit).unwrap_or(i64::MAX);
        // One byte longer than any key, or shorter than all of them.
        let (position, key) = match range.from {
            Some((position, key)) => (position, key.to_vec()),
            None if range.descending => (i64::MAX, vec![255; 17]),
            None => (i64::MIN, vec![]),
        };
        let mut query = self.db()?.prepare_cached(sql)?;
        let rows = query.query_map(params![scope, table.0, position, key, limit], cell)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn commit(&mut self, writes: &[Write]) -> Result<(), CommitError> {
        self.apply(writes)?;
        self.step("committed").map_err(CommitError::Uncertain)
    }

    fn scrub(&mut self) -> Result<()> {
        self.step("scrub")?;
        // secure_delete already zeroed freed pages. This drops the old log.
        let busy: i64 = self
            .db()?
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        if busy == 0 {
            Ok(())
        } else {
            Err(Error::Storage("the log is busy".into()))
        }
    }

    fn durable(&self) -> bool {
        true
    }

    fn blocked(&self) -> bool {
        self.blocked
    }

    fn block(&mut self) -> Result<()> {
        self.blocked = true;
        self.step("marker")?;
        // The name alone blocks the store, whatever happens to its content.
        let marker = private::file(&self.dir.join(DENIED))?;
        self.step("marker sync")?;
        marker.sync_all()?;
        private::sync_directory(&self.dir)
    }

    fn erase(&mut self) -> Result<()> {
        let erased = self.delete_all();
        if erased.is_err() {
            self.truncate()?;
        }
        erased
    }

    fn release(&mut self) -> Result<()> {
        if self.db.is_none() {
            self.db = Some(self.connect()?);
        }
        let cells: i64 = self
            .db()?
            .query_row("SELECT count(*) FROM cells", [], |row| row.get(0))?;
        if cells != 0 {
            return Err(Error::ClearFailed);
        }
        self.step("release")?;
        delete(&self.dir.join(DENIED))?;
        private::sync_directory(&self.dir)?;
        self.blocked = false;
        Ok(())
    }

    fn remove(&mut self) -> Result<()> {
        self.step("remove")?;
        if let Some(db) = self.db.take() {
            db.close().map_err(|(_, error)| error)?;
        }
        for path in self.files() {
            delete(&path)?;
        }
        private::sync_directory(&self.dir)?;
        self.step("unmark")?;
        // The empty lock file stays. Deleting it could let two processes in.
        delete(&self.dir.join(DENIED))?;
        private::sync_directory(&self.dir)
    }
}

fn delete(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_that_was_cleared_holds_nothing() -> Result<()> {
        let root = std::env::temp_dir().join(format!("aulora-holds-{}", std::process::id()));
        let account = Account::new("https://fixture.test", "mira")?;
        let name = account.storage_name();
        assert!(!SqliteBackend::holds(&root, &name));
        drop(SqliteBackend::open(&root, &account)?);
        assert!(SqliteBackend::holds(&root, &name));
        // The app ended after the mark, and before the rest was deleted.
        let mut store = SqliteBackend::open(&root, &account)?;
        store.block()?;
        assert!(!SqliteBackend::holds(&root, &name));
        store.remove()?;
        assert!(!SqliteBackend::holds(&root, &name));
        drop(store);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_store_is_marked_while_it_is_open_and_found_by_its_mark() -> Result<()> {
        let root = std::env::temp_dir().join(format!("aulora-marked-{}", std::process::id()));
        let account = |id| Account::new("https://fixture.test", id);
        let (mira, theo) = (account("mira")?, account("theo")?);
        // There is nothing yet, and a mark doesn't make anything.
        SqliteBackend::mark(&root, &mira)?;
        assert!(!root.exists() && SqliteBackend::marked(&root).is_empty());
        let open = SqliteBackend::open(&root, &mira)?;
        drop(SqliteBackend::open(&root, &theo)?);
        SqliteBackend::mark(&root, &mira)?;
        let name = mira.storage_name();
        assert_eq!(SqliteBackend::marked(&root), std::slice::from_ref(&name));
        assert!(!SqliteBackend::holds(&root, &name));
        // Whoever has it open is done first.
        let early = SqliteBackend::open_marked(&root, &name);
        assert!(matches!(early, Err(Error::InUse)));
        drop(open);
        SqliteBackend::open_marked(&root, &name)?.remove()?;
        assert!(SqliteBackend::marked(&root).is_empty());
        assert!(SqliteBackend::holds(&root, &theo.storage_name()));
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_copy_of_the_lock_file_does_not_keep_a_closed_store_locked() -> Result<()> {
        let root = std::env::temp_dir().join(format!("aulora-lock-{}", std::process::id()));
        let account = Account::new("https://fixture.test", "mira")?;
        let store = SqliteBackend::open(&root, &account)?;
        let copy = store._lock.0.try_clone()?;
        // A real child keeps the copy, as one does for a moment after a fork.
        #[cfg(unix)]
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .stdin(copy)
            .spawn()?;
        // While the store is open, it's refused every time. A refusal must not
        // release the lock either.
        for _ in 0..2 {
            let second = SqliteBackend::open(&root, &account);
            assert!(matches!(second, Err(Error::InUse)));
        }
        drop(store);
        let again = SqliteBackend::open(&root, &account);
        #[cfg(unix)]
        let running = child.try_wait().unwrap().is_none();
        #[cfg(unix)]
        child.kill().unwrap();
        #[cfg(unix)]
        child.wait().unwrap();
        #[cfg(unix)]
        assert!(running, "the child ended too early");
        #[cfg(not(unix))]
        drop(copy);
        // The new owner is protected, whatever happens to the old copies.
        let again = again?;
        let third = SqliteBackend::open(&root, &account);
        assert!(matches!(third, Err(Error::InUse)));
        drop(again);
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
