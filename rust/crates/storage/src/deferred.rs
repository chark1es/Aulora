use crate::{
    Error,
    backend::{Address, Backend, Batch, Cell, CommitError, Range, Table, Tag, Write},
    memory::MemoryBackend,
};

/// Its presence blocks the account's cells, as the `denied` file does on disk.
const MARKER: Address = Address {
    table: Table(1),
    scope: [0; 16],
    key: *b"denied..........",
};

/// For storage that answers later, such as IndexedDB. Load the account's cells
/// first, then open a store on them. Reads and commits use memory, and the
/// caller stores each [`crate::Store::pending_writes`] and reports back with
/// [`crate::Store::written`].
///
/// Hold a lock on the account, such as a Web Lock, while the store is open.
/// Two stores on the same cells would overwrite each other.
#[derive(Default)]
pub struct DeferredBackend {
    cells: MemoryBackend,
    blocked: bool,
    /// Writes since the last confirmed one, with their commit's number.
    queue: Vec<(u64, Write)>,
    /// The commit that deleted every earlier cell, until it's confirmed.
    clear: Option<u64>,
    latest: u64,
    confirmed: u64,
}

impl DeferredBackend {
    /// `cells` is every stored cell of this account, in any order.
    pub fn load(cells: impl IntoIterator<Item = (Address, Cell)>) -> Self {
        let mut backend = Self::default();
        for (at, cell) in cells {
            if at == MARKER {
                backend.blocked = true;
            } else {
                backend.cells.insert(at, cell.position, cell.value);
            }
        }
        backend
    }

    fn queue(&mut self, writes: impl IntoIterator<Item = Write>) {
        self.latest += 1;
        let number = self.latest;
        self.queue.extend(writes.into_iter().map(|w| (number, w)));
    }

    fn mark(&mut self) {
        self.queue([Write::Put {
            at: MARKER,
            position: 0,
            value: vec![],
        }]);
    }
}

impl Backend for DeferredBackend {
    fn get(&self, at: &Address) -> Result<Option<Cell>, Error> {
        self.cells.get(at)
    }

    fn list(&self, table: Table, scope: &Tag, range: Range) -> Result<Vec<Cell>, Error> {
        self.cells.list(table, scope, range)
    }

    fn commit(&mut self, writes: &[Write]) -> Result<(), CommitError> {
        self.cells.commit(writes)?;
        self.queue(writes.iter().cloned());
        Ok(())
    }

    fn scrub(&mut self) -> Result<(), Error> {
        Ok(())
    }

    fn durable(&self) -> bool {
        true
    }

    fn latest(&self) -> u64 {
        self.latest
    }

    fn confirmed(&self) -> u64 {
        self.confirmed
    }

    fn pending(&self) -> Option<Batch> {
        (self.confirmed < self.latest).then(|| Batch {
            number: self.latest,
            clear: self.clear.is_some(),
            writes: self.queue.iter().map(|(_, write)| write.clone()).collect(),
        })
    }

    fn written(&mut self, number: u64) {
        if number > self.latest {
            return;
        }
        self.confirmed = self.confirmed.max(number);
        self.queue.retain(|(queued, _)| *queued > number);
        if self.clear.is_some_and(|clear| clear <= number) {
            self.clear = None;
        }
    }

    fn blocked(&self) -> bool {
        self.blocked
    }

    fn block(&mut self) -> Result<(), Error> {
        self.blocked = true;
        self.mark();
        Ok(())
    }

    fn erase(&mut self) -> Result<(), Error> {
        self.cells.erase()?;
        // Nothing queued before this matters any more.
        self.queue.clear();
        if self.blocked {
            self.mark();
        } else {
            self.queue([]);
        }
        self.clear = Some(self.latest);
        Ok(())
    }

    fn release(&mut self) -> Result<(), Error> {
        self.blocked = false;
        self.queue([Write::Delete(MARKER)]);
        Ok(())
    }

    fn remove(&mut self) -> Result<(), Error> {
        self.blocked = false;
        self.erase()
    }
}
