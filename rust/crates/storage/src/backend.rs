//! The durable part of a store. A backend holds opaque cells and never sees
//! plaintext, keys or names. It exposes no paths or database types, so the web
//! client can supply its own.
use crate::Error;

/// Which kind of record a cell holds. Visible at rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Table(pub u8);

/// A keyed hash that stands in for a name.
pub type Tag = [u8; 16];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Address {
    pub table: Table,
    pub scope: Tag,
    pub key: Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub key: Tag,
    /// Sort order within its table and scope. Visible at rest.
    pub position: i64,
    pub value: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Write {
    Put {
        at: Address,
        position: i64,
        value: Vec<u8>,
    },
    Delete(Address),
    /// Deletes every table's cells in this scope.
    DeleteScope(Tag),
}

/// Cells come back in `(position, key)` order, starting after `from`.
#[derive(Clone, Copy, Debug)]
pub struct Range {
    pub from: Option<(i64, Tag)>,
    pub descending: bool,
    pub limit: usize,
}

impl Range {
    /// The first cells in ascending order.
    pub fn first(limit: usize) -> Self {
        Self {
            from: None,
            descending: false,
            limit,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitError {
    /// Nothing was stored.
    Rejected(Error),
    /// The commit started. It may or may not survive a restart.
    Uncertain(Error),
}

impl From<CommitError> for Error {
    fn from(error: CommitError) -> Self {
        match error {
            CommitError::Rejected(error) | CommitError::Uncertain(error) => error,
        }
    }
}

/// Writes for the caller to store. They cover everything that isn't confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    /// Report this back once the batch is durable.
    pub number: u64,
    /// Delete all of the account's cells first.
    pub clear: bool,
    pub writes: Vec<Write>,
}

/// `Send` in native code, where a store moves to its own thread. Browser
/// handles can't be sent, so nothing is required of them.
#[cfg(not(target_family = "wasm"))]
pub trait NativeSend: Send {}
#[cfg(not(target_family = "wasm"))]
impl<T: Send> NativeSend for T {}

/// `Send` in native code, where a store moves to its own thread. Browser
/// handles can't be sent, so nothing is required of them.
#[cfg(target_family = "wasm")]
pub trait NativeSend {}
#[cfg(target_family = "wasm")]
impl<T> NativeSend for T {}

/// One account's exclusive, transactional storage.
///
/// Sign-out and denial call `block`, then `erase`. A blocked backend stays
/// blocked across restarts until `release` or `remove` succeeds, so a crash
/// between any two steps can't bring the old records back.
pub trait Backend: NativeSend {
    fn get(&self, at: &Address) -> Result<Option<Cell>, Error>;

    fn list(&self, table: Table, scope: &Tag, range: Range) -> Result<Vec<Cell>, Error>;

    /// Applies every write in order, or none. After `Ok` they are readable
    /// here, and durable once `confirmed` reaches `latest`.
    fn commit(&mut self, writes: &[Write]) -> Result<(), CommitError>;

    /// Removes leftovers of deleted cells from the backend's own files.
    fn scrub(&mut self) -> Result<(), Error>;

    /// Whether committed cells outlive the process.
    fn durable(&self) -> bool;

    /// The number of the latest change. A backend whose `Ok` already means
    /// durable keeps the defaults of these four.
    fn latest(&self) -> u64 {
        0
    }

    /// Every change up to this number is durable.
    fn confirmed(&self) -> u64 {
        0
    }

    /// See [`crate::Store::pending_writes`].
    fn pending(&self) -> Option<Batch> {
        None
    }

    /// See [`crate::Store::written`].
    fn written(&mut self, _number: u64) {}

    /// Whether an earlier `block` is still in force.
    fn blocked(&self) -> bool;

    /// Durably records that these cells must never be read again.
    fn block(&mut self) -> Result<(), Error>;

    /// Deletes every cell. After a failure it still removes what it can, but
    /// returns the first error.
    fn erase(&mut self) -> Result<(), Error>;

    /// Reopens an erased backend for new cells.
    fn release(&mut self) -> Result<(), Error>;

    /// Removes the storage itself after `erase`. The backend is then unusable.
    fn remove(&mut self) -> Result<(), Error>;
}
