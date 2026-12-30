//! Stores for tests: one whose disk can be full, one whose disk fails now and then, and one whose
//! time a test moves on.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use crate::{
    Account, Clock, DataKey, Error, KeyError, KeyProvider, MemoryBackend, Options, Store,
    backend::{Address, Backend, Cell, CommitError, Range, Table, Tag, Write},
};

/// While it is full, it takes nothing, and everything on it can still be read.
#[derive(Default)]
struct Disk {
    cells: MemoryBackend,
    is_full: Arc<AtomicBool>,
    /// So many of the next reads fail.
    misses: Arc<AtomicU32>,
}

impl Backend for Disk {
    fn get(&self, at: &Address) -> Result<Option<Cell>, Error> {
        let misses = self.misses.load(Relaxed);
        if misses > 0 {
            self.misses.store(misses - 1, Relaxed);
            return Err(Error::Storage("the disk doesn't answer".into()));
        }
        self.cells.get(at)
    }

    fn list(&self, table: Table, scope: &Tag, range: Range) -> Result<Vec<Cell>, Error> {
        self.cells.list(table, scope, range)
    }

    fn commit(&mut self, writes: &[Write]) -> Result<(), CommitError> {
        if self.is_full.load(Relaxed) {
            let error = Error::Storage("the disk is full".into());
            return Err(CommitError::Rejected(error));
        }
        self.cells.commit(writes)
    }

    fn scrub(&mut self) -> Result<(), Error> {
        self.cells.scrub()
    }

    fn durable(&self) -> bool {
        true
    }

    fn blocked(&self) -> bool {
        self.cells.blocked()
    }

    fn block(&mut self) -> Result<(), Error> {
        self.cells.block()
    }

    fn erase(&mut self) -> Result<(), Error> {
        self.cells.erase()
    }

    fn release(&mut self) -> Result<(), Error> {
        self.cells.release()
    }

    fn remove(&mut self) -> Result<(), Error> {
        self.cells.remove()
    }
}

/// Without a key, a store keeps nothing on its disk.
struct Keys;

impl KeyProvider for Keys {
    fn wrap(&self, _: &Account, key: &DataKey) -> Result<Vec<u8>, KeyError> {
        Ok(key.bytes().to_vec())
    }
    fn unwrap(&self, _: &Account, _: &[u8]) -> Result<DataKey, KeyError> {
        Err(KeyError::Missing)
    }
    fn destroy(&self, _: &Account) -> Result<(), KeyError> {
        Ok(())
    }
}

/// A new store, and whether its disk is full. It has room at first.
pub fn on_disk(account: Account) -> (Store, Arc<AtomicBool>) {
    let disk = Disk::default();
    let is_full = disk.is_full.clone();
    let store = Store::open(disk, Keys, account, Options::default());
    (store.expect("a new store opens"), is_full)
}

/// A new store, and how many of the next reads of a single record fail. The rest works.
pub fn on_tired_disk(account: Account) -> (Store, Arc<AtomicU32>) {
    let disk = Disk::default();
    let misses = disk.misses.clone();
    let store = Store::open(disk, Keys, account, Options::default());
    (store.expect("a new store opens"), misses)
}

/// Since when, in milliseconds since 1970.
const START: u64 = 1_800_000_000_000;

/// How long the store was there, in milliseconds.
struct Time(Arc<AtomicU64>);

impl Clock for Time {
    fn unix_ms(&self) -> u64 {
        START + self.0.load(Relaxed)
    }

    fn monotonic(&self) -> Duration {
        Duration::from_millis(self.0.load(Relaxed))
    }
}

/// How a test lets the lease of a store run out.
pub struct Lease(Arc<AtomicU64>);

impl Lease {
    /// This device was without a connection for too long. Nothing can be read before
    /// [`Store::authorize`].
    pub fn runs_out(&self) {
        let lease = Options::default().lease + Duration::from_secs(1);
        let lease = u64::try_from(lease.as_millis()).unwrap_or(u64::MAX);
        self.0.fetch_add(lease, Relaxed);
    }
}

/// A new store, and its lease.
pub fn with_lease(account: Account) -> (Store, Lease) {
    let time = Arc::new(AtomicU64::new(0));
    let clock = Time(time.clone());
    let store = Store::open_with_clock(
        MemoryBackend::default(),
        Keys,
        account,
        Options::default(),
        clock,
    );
    (store.expect("a new store opens"), Lease(time))
}
