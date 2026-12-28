use crate::{Address, Backend, Cell, CommitError, Error, Range, Table, Tag, Write};
use std::collections::BTreeMap;

/// For a private window, or a tab whose account another tab holds. Everything
/// is lost with the page, so say so where work is unsent.
#[derive(Default)]
pub struct Memory {
    cells: BTreeMap<(Tag, Table, Tag), (i64, Vec<u8>)>,
    blocked: bool,
}

impl Backend for Memory {
    async fn get(&self, at: &Address) -> Result<Option<Cell>, Error> {
        if self.blocked {
            return Err(Error::Blocked);
        }
        let found = self.cells.get(&(at.scope, at.table, at.key));
        Ok(found.map(|(position, value)| Cell {
            key: at.key,
            position: *position,
            value: value.clone(),
        }))
    }

    async fn list(&self, table: Table, scope: &Tag, range: Range) -> Result<Vec<Cell>, Error> {
        if self.blocked {
            return Err(Error::Blocked);
        }
        let bounds = (*scope, table, [0; 16])..=(*scope, table, [255; 16]);
        let mut found: Vec<Cell> = self
            .cells
            .range(bounds)
            .map(|((_, _, key), (position, value))| Cell {
                key: *key,
                position: *position,
                value: value.clone(),
            })
            .filter(|cell| match range.from {
                None => true,
                Some(from) if range.descending => (cell.position, cell.key) < from,
                Some(from) => (cell.position, cell.key) > from,
            })
            .collect();
        found.sort_unstable_by_key(|cell| (cell.position, cell.key));
        if range.descending {
            found.reverse();
        }
        found.truncate(range.limit);
        Ok(found)
    }

    async fn commit(&mut self, writes: &[Write]) -> Result<(), CommitError> {
        if self.blocked {
            return Err(CommitError::Rejected(Error::Blocked));
        }
        for write in writes {
            match write {
                Write::Put {
                    at,
                    position,
                    value,
                } => {
                    let key = (at.scope, at.table, at.key);
                    self.cells.insert(key, (*position, value.clone()));
                }
                Write::Delete(at) => {
                    self.cells.remove(&(at.scope, at.table, at.key));
                }
                Write::DeleteScope(scope) => self.cells.retain(|(s, _, _), _| s != scope),
            }
        }
        Ok(())
    }

    fn durable(&self) -> bool {
        false
    }
    fn blocked(&self) -> bool {
        self.blocked
    }
    async fn block(&mut self) -> Result<(), Error> {
        self.blocked = true;
        Ok(())
    }
    async fn erase(&mut self) -> Result<(), Error> {
        self.cells.clear();
        Ok(())
    }
    async fn release(&mut self) -> Result<(), Error> {
        self.blocked = false;
        Ok(())
    }
    async fn remove(self) -> Result<(), Error> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        pin::pin,
        task::{Context, Poll, Waker},
    };

    #[test]
    fn keeps_the_contract() {
        let mut backend = Memory::default();
        let mut run = pin!(crate::contract(&mut backend));
        let done = run.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        assert_eq!(done, Poll::Ready(Ok(())));
    }
}
