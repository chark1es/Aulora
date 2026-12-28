use crate::support::{Memory, message, providers};
use aulora_crypto::{
    Error, Keyring, Report, ResealError, ResealStore, SealedRow, StoreError, reseal, rotate,
};
use std::{collections::BTreeMap, sync::Mutex};

#[derive(Default)]
struct Table {
    rows: Mutex<BTreeMap<String, String>>,
    cursors: Mutex<BTreeMap<String, String>>,
    replaced: Mutex<Vec<String>>,
    /// Fail when this many rows have been replaced.
    stop_after: Mutex<Option<usize>>,
    /// Overwrite this row just before it would be replaced.
    race: Mutex<Option<(String, String)>>,
}

impl ResealStore for Table {
    async fn cursor(&self, version: &str) -> Result<Option<String>, StoreError> {
        Ok(self.cursors.lock().unwrap().get(version).cloned())
    }

    async fn page(&self, after: Option<&str>, limit: usize) -> Result<Vec<SealedRow>, StoreError> {
        let rows = self.rows.lock().unwrap();
        Ok(rows
            .iter()
            .filter(|(id, _)| after.is_none_or(|after| id.as_str() > after))
            .take(limit)
            .map(|(id, sealed)| SealedRow {
                id: id.clone(),
                context: message(id),
                sealed: sealed.clone(),
            })
            .collect())
    }

    async fn replace(&self, id: &str, old: &str, new: &str) -> Result<bool, StoreError> {
        let mut replaced = self.replaced.lock().unwrap();
        if *self.stop_after.lock().unwrap() == Some(replaced.len()) {
            return Err("interrupted".into());
        }
        let mut rows = self.rows.lock().unwrap();
        if let Some((_, value)) = self.race.lock().unwrap().take_if(|(row, _)| row == id) {
            rows.insert(id.into(), value);
        }
        let row = rows.get_mut(id).unwrap();
        if row != old {
            return Ok(false);
        }
        *row = new.into();
        replaced.push(id.into());
        Ok(true)
    }

    async fn save_cursor(&self, version: &str, after: &str) -> Result<(), StoreError> {
        let mut cursors = self.cursors.lock().unwrap();
        cursors.insert(version.into(), after.into());
        Ok(())
    }
}

/// Seven rows sealed under version 1, and a ring that has moved to version 2.
async fn table() -> (Keyring, Memory, Table) {
    let registry = Memory::default();
    let start = providers(("1", 1), &[]);
    let ring = Keyring::load(&start, &[]).await;
    rotate(&ring, &start, &registry).await.unwrap();
    let table = Table::default();
    for id in 0..7 {
        let id = format!("r{id}");
        let sealed = ring
            .seal_string(&message(&id), &format!("text {id}"))
            .unwrap();
        table.rows.lock().unwrap().insert(id, sealed);
    }
    let next = providers(("2", 2), &[("1", 1)]);
    rotate(&ring, &next, &registry).await.unwrap();
    (ring, registry, table)
}

fn check(ring: &Keyring, table: &Table, version: &str) {
    for (id, sealed) in &*table.rows.lock().unwrap() {
        assert_eq!(
            ring.open_string(&message(id), sealed),
            Ok(format!("text {id}"))
        );
        assert!(sealed.starts_with(&format!("aulora-sse-v1.{version}.")));
    }
}

#[tokio::test]
async fn an_interrupted_sweep_resumes_at_its_checkpoint() {
    let (ring, _, table) = table().await;
    *table.stop_after.lock().unwrap() = Some(4);
    assert!(matches!(
        reseal(&ring, &table, 3).await,
        Err(ResealError::Store(_))
    ));
    assert_eq!(table.cursors.lock().unwrap()["2"], "r2");
    for (id, sealed) in &*table.rows.lock().unwrap() {
        assert!(ring.open_string(&message(id), sealed).is_ok());
    }

    *table.stop_after.lock().unwrap() = None;
    let report = reseal(&ring, &table, 3).await.unwrap();
    assert_eq!(
        report,
        Report {
            resealed: 3,
            current: 1,
            superseded: 0
        }
    );
    check(&ring, &table, "2");
    let mut replaced = table.replaced.lock().unwrap().clone();
    replaced.sort();
    replaced.dedup();
    assert_eq!(replaced.len(), 7);
}

#[tokio::test]
async fn a_row_that_does_not_open_stops_the_sweep_unchanged() {
    let (ring, _, table) = table().await;
    let moved = table.rows.lock().unwrap()["r0"].clone();
    for (value, expected) in [
        (
            moved,
            Error::Unauthentic {
                version: "1".into(),
                key_proven: true,
            },
        ),
        ("legacy plain text".into(), Error::NotSealed),
    ] {
        table
            .rows
            .lock()
            .unwrap()
            .insert("r4".into(), value.clone());
        match reseal(&ring, &table, 3).await {
            Err(ResealError::Row { id, error }) => {
                assert_eq!((id.as_str(), error), ("r4", expected))
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(table.rows.lock().unwrap()["r4"], value);
        assert_eq!(table.cursors.lock().unwrap()["2"], "r2");
    }
}

#[tokio::test]
async fn an_edit_during_the_sweep_wins() {
    let (ring, _, table) = table().await;
    let edit = ring.seal_string(&message("r3"), "text r3").unwrap();
    *table.race.lock().unwrap() = Some(("r3".into(), edit.clone()));
    let report = reseal(&ring, &table, 2).await.unwrap();
    assert_eq!((report.resealed, report.superseded), (6, 1));
    assert_eq!(table.rows.lock().unwrap()["r3"], edit);
    check(&ring, &table, "2");
}

/// Going back to the old version and sweeping again undoes a re-seal.
#[tokio::test]
async fn a_sweep_can_be_rolled_back() {
    let (ring, registry, table) = table().await;
    reseal(&ring, &table, 3).await.unwrap();
    let back = providers(("1", 1), &[("2", 2)]);
    rotate(&ring, &back, &registry).await.unwrap();
    let report = reseal(&ring, &table, 3).await.unwrap();
    assert_eq!(report.resealed, 7);
    check(&ring, &table, "1");
}
