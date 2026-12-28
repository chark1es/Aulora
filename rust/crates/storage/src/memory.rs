use crate::{
    Error,
    backend::{Address, Backend, Cell, CommitError, Range, Table, Tag, Write},
};
use std::collections::BTreeMap;

/// Used when secure storage can't hold a key. Everything is lost on exit.
#[derive(Default)]
pub struct MemoryBackend {
    cells: BTreeMap<(Tag, Table, Tag), (i64, Vec<u8>)>,
    blocked: bool,
}

impl MemoryBackend {
    pub(crate) fn insert(&mut self, at: Address, position: i64, value: Vec<u8>) {
        let key = (at.scope, at.table, at.key);
        self.cells.insert(key, (position, value));
    }
}

impl Backend for MemoryBackend {
    fn get(&self, at: &Address) -> Result<Option<Cell>, Error> {
        Ok(self
            .cells
            .get(&(at.scope, at.table, at.key))
            .map(|(position, value)| Cell {
                key: at.key,
                position: *position,
                value: value.clone(),
            }))
    }

    fn list(&self, table: Table, scope: &Tag, range: Range) -> Result<Vec<Cell>, Error> {
        let bounds = (*scope, table, [0; 16])..=(*scope, table, [255; 16]);
        let mut found: Vec<_> = self
            .cells
            .range(bounds)
            .map(|((_, _, key), (position, value))| (*position, *key, value))
            .filter(|(position, key, _)| match range.from {
                None => true,
                Some(from) if range.descending => (*position, *key) < from,
                Some(from) => (*position, *key) > from,
            })
            .collect();
        found.sort_unstable_by_key(|(position, key, _)| (*position, *key));
        if range.descending {
            found.reverse();
        }
        Ok(found
            .into_iter()
            .take(range.limit)
            .map(|(position, key, value)| Cell {
                key,
                position,
                value: value.clone(),
            })
            .collect())
    }

    fn commit(&mut self, writes: &[Write]) -> Result<(), CommitError> {
        for write in writes {
            match write {
                Write::Put {
                    at,
                    position,
                    value,
                } => {
                    self.insert(*at, *position, value.clone());
                }
                Write::Delete(at) => {
                    self.cells.remove(&(at.scope, at.table, at.key));
                }
                Write::DeleteScope(scope) => self.cells.retain(|(s, _, _), _| s != scope),
            }
        }
        Ok(())
    }

    fn scrub(&mut self) -> Result<(), Error> {
        Ok(())
    }

    fn durable(&self) -> bool {
        false
    }

    fn blocked(&self) -> bool {
        self.blocked
    }

    fn block(&mut self) -> Result<(), Error> {
        self.blocked = true;
        Ok(())
    }

    fn erase(&mut self) -> Result<(), Error> {
        self.cells.clear();
        Ok(())
    }

    fn release(&mut self) -> Result<(), Error> {
        self.blocked = false;
        Ok(())
    }

    fn remove(&mut self) -> Result<(), Error> {
        self.erase()
    }
}
