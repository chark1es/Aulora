//! Cells as IndexedDB keys and values.
#![cfg_attr(not(target_family = "wasm"), allow(dead_code))]
use aulora_storage::backend::{Address, Cell, Table, Tag};

/// Scope, table and key. A scope's cells are together, whatever their table.
pub fn key(at: &Address) -> Vec<u8> {
    [&at.scope[..], &[at.table.0], &at.key].concat()
}

/// The first and last key that a scope can have.
pub fn whole_scope(scope: &Tag) -> (Vec<u8>, Vec<u8>) {
    let end = |byte| [&scope[..], &[byte; 17]].concat();
    (end(0), end(255))
}

pub fn value(position: i64, value: &[u8]) -> Vec<u8> {
    [&position.to_be_bytes()[..], value].concat()
}

pub fn parse(key: &[u8], value: &[u8]) -> Option<(Address, Cell)> {
    let (scope, rest) = key.split_first_chunk::<16>()?;
    let (table, key) = rest.split_first()?;
    let at = Address {
        table: Table(*table),
        scope: *scope,
        key: key.try_into().ok()?,
    };
    let (position, value) = value.split_first_chunk::<8>()?;
    let cell = Cell {
        key: at.key,
        position: i64::from_be_bytes(*position),
        value: value.to_vec(),
    };
    Some((at, cell))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(table: u8, scope: u8, key: u8) -> Address {
        Address {
            table: Table(table),
            scope: [scope; 16],
            key: [key; 16],
        }
    }

    #[test]
    fn a_cell_reads_back() {
        for position in [i64::MIN, -1, 0, i64::MAX] {
            let address = at(200, 7, 9);
            let stored = value(position, b"sealed");
            let (read, cell) = parse(&key(&address), &stored).unwrap();
            assert_eq!(read, address);
            assert_eq!((cell.key, cell.position), ([9; 16], position));
            assert_eq!(cell.value, b"sealed");
        }
        let short = key(&at(1, 1, 1));
        assert!(parse(&short[1..], &value(0, b"")).is_none());
        assert!(parse(&short, b"short").is_none());
    }

    #[test]
    fn a_scope_holds_its_tables_and_nothing_else() {
        let (low, high) = whole_scope(&[7; 16]);
        for table in [0, 1, 255] {
            for end in [0, 255] {
                assert!((&low..=&high).contains(&&key(&at(table, 7, end))));
            }
            for other in [6, 8] {
                assert!(!(&low..=&high).contains(&&key(&at(table, other, 9))));
            }
        }
    }
}
