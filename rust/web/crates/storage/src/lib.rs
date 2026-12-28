//! One account's durable cells in a browser.
//!
//! These are the types and method names of `Backend` in `rust/crates/storage`,
//! which the native clients use over SQLite. They are async here, because
//! IndexedDB answers only later. A backend holds opaque cells: whoever calls
//! it encrypts them first.
mod contract;
#[cfg(target_family = "wasm")]
mod indexed;
mod keys;
mod memory;
pub use contract::contract;
#[cfg(target_family = "wasm")]
pub use indexed::IndexedDb;
pub use memory::Memory;
use std::fmt;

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
pub enum Error {
    /// Another tab holds this account's cells.
    InUse,
    /// An earlier `block` is still in force.
    Blocked,
    Storage(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InUse => f.write_str("this account is already open in another tab"),
            Self::Blocked => f.write_str("this account's local data was cleared"),
            Self::Storage(why) => write!(f, "local storage failed: {why}"),
        }
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitError {
    /// Nothing was stored.
    Rejected(Error),
    /// The commit started. It may or may not survive a restart.
    Uncertain(Error),
}

/// One account's exclusive, transactional storage.
///
/// Sign-out and denial call `block`, then `erase`. A blocked backend stays
/// blocked across restarts until `release` or `remove` succeeds, so a crash
/// between any two steps can't bring the old records back.
#[allow(async_fn_in_trait)]
pub trait Backend {
    async fn get(&self, at: &Address) -> Result<Option<Cell>, Error>;
    async fn list(&self, table: Table, scope: &Tag, range: Range) -> Result<Vec<Cell>, Error>;
    /// Applies every write in order, or none. `Ok` means they are durable.
    async fn commit(&mut self, writes: &[Write]) -> Result<(), CommitError>;
    /// Whether committed cells outlive the page.
    fn durable(&self) -> bool;
    /// Whether an earlier `block` is still in force.
    fn blocked(&self) -> bool;
    /// Durably records that these cells must never be read again.
    async fn block(&mut self) -> Result<(), Error>;
    /// Deletes every cell.
    async fn erase(&mut self) -> Result<(), Error>;
    /// Reopens an erased backend for new cells.
    async fn release(&mut self) -> Result<(), Error>;
    /// Removes the storage itself after `erase`.
    async fn remove(self) -> Result<(), Error>;
}
