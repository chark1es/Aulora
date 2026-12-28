//! Keys as bytes that sort the way that `list` answers.
#![cfg_attr(not(target_family = "wasm"), allow(dead_code))]
use crate::{Address, Range, Table, Tag};

/// The primary key. A scope's cells are together, whatever their table.
pub fn cell(at: &Address) -> Vec<u8> {
    [&at.scope[..], &[at.table.0], &at.key].concat()
}

/// The index key: table and scope, then position, then key.
pub fn order(table: Table, scope: &Tag, position: i64, key: &Tag) -> Vec<u8> {
    [&scope[..], &[table.0], &sortable(position), key].concat()
}

/// Big-endian with the sign flipped, so that negative positions sort first.
fn sortable(position: i64) -> [u8; 8] {
    ((position as u64) ^ (1 << 63)).to_be_bytes()
}

/// Reads position and key back from an index key.
pub fn parse(order: &[u8]) -> Option<(i64, Tag)> {
    let position = u64::from_be_bytes(order.get(17..25)?.try_into().ok()?) ^ (1 << 63);
    let key = order.get(25..)?.try_into().ok()?;
    Some((position as i64, key))
}

/// Every primary key of a scope, inclusive.
pub fn whole_scope(scope: &Tag) -> (Vec<u8>, Vec<u8>) {
    (
        [&scope[..], &[0; 17]].concat(),
        [&scope[..], &[255; 17]].concat(),
    )
}

/// The index keys that a range covers. The flags leave out an end.
pub fn span(table: Table, scope: &Tag, range: &Range) -> (Vec<u8>, bool, Vec<u8>, bool) {
    let low = order(table, scope, i64::MIN, &[0; 16]);
    let high = order(table, scope, i64::MAX, &[255; 16]);
    match range.from {
        None => (low, false, high, false),
        Some((position, key)) => {
            let from = order(table, scope, position, &key);
            if range.descending {
                (low, false, from, true)
            } else {
                (from, true, high, false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_sort_like_positions_and_read_back() {
        let positions = [i64::MIN, -300, -1, 0, 1, 255, 256, 1 << 53, i64::MAX];
        let keys: Vec<_> = positions
            .iter()
            .map(|p| order(Table(4), &[7; 16], *p, &[9; 16]))
            .collect();
        assert!(keys.is_sorted());
        for (key, position) in keys.iter().zip(positions) {
            assert_eq!(parse(key), Some((position, [9; 16])));
        }
        assert_eq!(parse(&keys[0][1..]), None);
    }

    #[test]
    fn a_span_stays_in_its_table_and_scope() {
        let range = Range::first(10);
        let (low, _, high, _) = span(Table(4), &[7; 16], &range);
        for (table, scope) in [(3, 7), (5, 7), (4, 6), (4, 8)] {
            let other = order(Table(table), &[scope; 16], 0, &[9; 16]);
            assert!(other < low || other > high);
        }
        let (low, high) = whole_scope(&[7; 16]);
        for table in [0, 4, 255] {
            let at = Address {
                table: Table(table),
                scope: [7; 16],
                key: [255; 16],
            };
            assert!((&low..=&high).contains(&&cell(&at)));
        }
    }
}
