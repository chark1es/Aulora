use crate::{Address, Backend, Cell, CommitError, Error, Range, Table, Write};

macro_rules! expect {
    ($condition:expr) => {
        if !$condition {
            return Err(format!("line {}: {}", line!(), stringify!($condition)));
        }
    };
}

/// What every backend has to do. The unit tests run it on [`crate::Memory`],
/// and the browser tests on IndexedDB. Starts and ends with an empty backend.
pub async fn contract(backend: &mut impl Backend) -> Result<(), String> {
    let at = |table: u8, scope: u8, key: u8| Address {
        table: Table(table),
        scope: [scope; 16],
        key: [key; 16],
    };
    let put = |at: Address, position: i64, value: &[u8]| Write::Put {
        at,
        position,
        value: value.to_vec(),
    };
    let text = |error: Error| error.to_string();
    let commit = |error: CommitError| format!("{error:?}");

    expect!(!backend.blocked());
    expect!(backend.get(&at(1, 1, 1)).await.map_err(text)?.is_none());

    // Order is by position, then key, and a repeated put replaces.
    backend
        .commit(&[
            put(at(1, 1, 3), 5, b"c"),
            put(at(1, 1, 2), 5, b"b"),
            put(at(1, 1, 1), -7, b"old"),
            put(at(1, 1, 1), -8, b"a"),
            put(at(1, 1, 4), i64::MAX, b"d"),
            put(at(2, 1, 1), 0, b"other table"),
            put(at(1, 2, 1), 0, b"other scope"),
        ])
        .await
        .map_err(commit)?;
    let first = Cell {
        key: [1; 16],
        position: -8,
        value: b"a".to_vec(),
    };
    expect!(backend.get(&at(1, 1, 1)).await.map_err(text)? == Some(first));
    let values = |cells: Vec<Cell>| cells.into_iter().flat_map(|c| c.value).collect::<Vec<_>>();
    let all = backend.list(Table(1), &[1; 16], Range::first(10)).await;
    expect!(values(all.map_err(text)?) == b"abcd");

    // Pages start after the given cell, in both directions.
    let after = |descending| Range {
        from: Some((5, [2; 16])),
        descending,
        limit: 1,
    };
    let next = backend.list(Table(1), &[1; 16], after(false)).await;
    expect!(values(next.map_err(text)?) == b"c");
    let previous = backend.list(Table(1), &[1; 16], after(true)).await;
    expect!(values(previous.map_err(text)?) == b"a");
    let none = backend.list(Table(1), &[1; 16], Range::first(0)).await;
    expect!(none.map_err(text)?.is_empty());

    // Writes apply in order, and a scope goes in every table.
    backend
        .commit(&[
            Write::Delete(at(1, 1, 4)),
            Write::Delete(at(9, 9, 9)),
            Write::DeleteScope([1; 16]),
            put(at(1, 1, 5), 0, b"new"),
        ])
        .await
        .map_err(commit)?;
    let left = backend.list(Table(1), &[1; 16], Range::first(10)).await;
    expect!(values(left.map_err(text)?) == b"new");
    expect!(backend.get(&at(2, 1, 1)).await.map_err(text)?.is_none());
    expect!(backend.get(&at(1, 2, 1)).await.map_err(text)?.is_some());

    // Once blocked, nothing can be read or written, not even before `erase`.
    backend.block().await.map_err(text)?;
    expect!(backend.blocked());
    expect!(backend.get(&at(1, 2, 1)).await == Err(Error::Blocked));
    let refused = backend.commit(&[put(at(1, 1, 1), 0, b"x")]).await;
    expect!(refused == Err(CommitError::Rejected(Error::Blocked)));
    backend.erase().await.map_err(text)?;
    backend.release().await.map_err(text)?;
    expect!(!backend.blocked());
    expect!(backend.get(&at(1, 2, 1)).await.map_err(text)?.is_none());
    Ok(())
}
