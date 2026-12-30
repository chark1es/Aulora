//! A browser, whose storage answers after the call that changed it.
use crate::common::*;
use aulora_storage::{
    backend::{Address, Batch, Cell, Write},
    *,
};
use std::collections::BTreeMap;

struct Browser {
    device: Device,
    /// What survives a reload.
    cells: BTreeMap<Address, Cell>,
}

impl Browser {
    fn new() -> Self {
        Self {
            device: Device::new(),
            cells: BTreeMap::new(),
        }
    }

    /// Loads the page again. Nothing in memory survives.
    fn open(&self) -> Result<Store> {
        Store::open_with_clock(
            DeferredBackend::load(self.cells.clone()),
            VaultKeys(self.device.vault.clone()),
            account("mira"),
            Options::default(),
            self.device.clock.clone(),
        )
    }

    /// One atomic IndexedDB transaction.
    fn store(&mut self, batch: &Batch) {
        if batch.clear {
            self.cells.clear();
        }
        for write in &batch.writes {
            match write {
                Write::Put {
                    at,
                    position,
                    value,
                } => {
                    let cell = Cell {
                        key: at.key,
                        position: *position,
                        value: value.clone(),
                    };
                    self.cells.insert(*at, cell);
                }
                Write::Delete(at) => {
                    self.cells.remove(at);
                }
                Write::DeleteScope(scope) => self.cells.retain(|at, _| at.scope != *scope),
            }
        }
    }

    fn flush(&mut self, store: &mut Store) {
        let batch = store.pending_writes().expect("something to store");
        self.store(&batch);
        store.written(batch.number);
        assert_eq!(store.pending_writes(), None);
    }
}

/// Whoever waits for one change isn't told no because of the next.
#[test]
fn a_change_is_written_whatever_becomes_of_later_ones() -> Result<()> {
    let mut browser = Browser::new();
    let mut store = browser.open()?;
    let _ = store.save_draft("design", "main", 0, "first")?;
    let first = store.latest_write();
    let batch = store.pending_writes().unwrap();
    // This one comes while the browser is writing.
    let _ = store.save_draft("design", "main", 1, "second")?;
    let second = store.latest_write();
    assert!(!store.is_written(first));
    browser.store(&batch);
    store.written(batch.number);
    assert!(store.is_written(first) && !store.is_written(second));
    browser.flush(&mut store);
    assert!(store.is_written(second));
    // A store whose answer means that it is there has nothing to wait for.
    let mut device = Device::new().open()?;
    let _ = device.save_draft("design", "main", 0, "first")?;
    assert!(device.is_written(device.latest_write()));
    Ok(())
}

fn sent(store: &mut Store, epoch: i64) -> Option<Vec<(String, i64)>> {
    let batch = store.due(epoch).unwrap()?;
    let sent = batch.iter().map(|t| {
        let operation = t.operation();
        (operation.id.clone(), operation.epoch)
    });
    Some(sent.collect())
}

fn send(id: &str, epoch: i64) -> Option<Vec<(String, i64)>> {
    Some(vec![(id.into(), epoch)])
}

/// Saves "a" and binds it to epoch 7, ready to send.
fn bound(browser: &mut Browser) -> Result<Store> {
    let mut store = browser.open()?;
    store.snapshot("design", 1, &[message("m1", 1, "private")])?;
    store.enqueue(&submission("a", "design"))?;
    browser.flush(&mut store);
    assert!(store.confirm_save()?);
    assert_eq!(sent(&mut store, 7), None);
    browser.flush(&mut store);
    Ok(store)
}

#[test]
fn nothing_is_sent_before_its_write_is_confirmed() -> Result<()> {
    let mut browser = Browser::new();
    let mut store = browser.open()?;
    let saved = store.enqueue(&submission("a", "design"))?;
    assert_eq!(saved, Saved::Uncertain);
    assert_eq!(sent(&mut store, 7), None);
    assert_eq!(store.confirm_save(), Err(Error::Unconfirmed));
    browser.flush(&mut store);
    // The user is told that it's saved before it can go out.
    assert_eq!(sent(&mut store, 7), None);
    assert!(store.confirm_save()?);
    // The epoch has to be durable too.
    assert_eq!(sent(&mut store, 7), None);
    assert_eq!(sent(&mut store, 7), None);
    browser.flush(&mut store);
    assert_eq!(sent(&mut store, 7), send("a", 7));
    // So does the server's answer, before anything follows it.
    store.resolve("a", Reply::Expired);
    assert_eq!(sent(&mut store, 7), None);
    browser.flush(&mut store);
    assert_eq!(sent(&mut store, 7), send("a", 7));
    Ok(())
}

#[test]
fn a_reload_before_the_write_loses_the_operation_but_never_sends_it() -> Result<()> {
    let mut browser = Browser::new();
    let mut store = browser.open()?;
    browser.flush(&mut store);
    store.enqueue(&submission("a", "design"))?;
    assert_eq!(sent(&mut store, 7), None);
    drop(store);
    assert!(operation_ids(&browser.open()?).is_empty());
    Ok(())
}

#[test]
fn a_reload_that_loses_the_confirmation_keeps_one_operation() -> Result<()> {
    let mut browser = Browser::new();
    let mut store = browser.open()?;
    store.enqueue(&submission("a", "design"))?;
    let batch = store.pending_writes().unwrap();
    browser.store(&batch);
    drop(store);
    // The operation is there with its own ID, and what was loaded is durable.
    let mut store = browser.open()?;
    assert_eq!(operation_ids(&store), ["a"]);
    assert_eq!(sent(&mut store, 7), None);
    // The epoch is stored, but the page never hears about it.
    let batch = store.pending_writes().unwrap();
    browser.store(&batch);
    drop(store);
    let mut store = browser.open()?;
    assert_eq!(sent(&mut store, 8), send("a", 7));
    Ok(())
}

#[test]
fn a_lost_acknowledgement_repeats_the_same_operation() -> Result<()> {
    let mut browser = Browser::new();
    let mut store = bound(&mut browser)?;
    assert_eq!(sent(&mut store, 7), send("a", 7));
    store.sent("a");
    store.resolve("a", Reply::Acknowledged(5));
    assert!(operation_ids(&store).is_empty());
    drop(store);
    // The server recognizes the ID and epoch and repeats its answer.
    let mut store = browser.open()?;
    assert_eq!(sent(&mut store, 7), send("a", 7));
    store.resolve("a", Reply::Acknowledged(5));
    browser.flush(&mut store);
    assert!(operation_ids(&browser.open()?).is_empty());
    Ok(())
}

#[test]
fn a_failed_batch_is_repeated_with_everything_after_it() -> Result<()> {
    let mut browser = Browser::new();
    let mut store = browser.open()?;
    store.enqueue(&submission("a", "design"))?;
    let first = store.pending_writes().unwrap();
    store.enqueue(&submission("b", "design"))?;
    let second = store.pending_writes().unwrap();
    // The first transaction failed. The second one covers it.
    browser.store(&second);
    assert_eq!(operation_ids(&browser.open()?), ["a", "b"]);
    // Storing both, in order, gives the same cells.
    let expected = browser.cells.clone();
    browser.cells.clear();
    browser.store(&first);
    browser.store(&second);
    assert!(browser.cells == expected);
    // Confirming the first says nothing about the second.
    store.written(first.number);
    assert_eq!(store.confirm_save(), Err(Error::Unconfirmed));
    let rest = store.pending_writes().unwrap();
    assert!(rest.writes.len() < second.writes.len());
    // A number that was never given out is ignored.
    store.written(second.number + 1);
    assert_eq!(store.confirm_save(), Err(Error::Unconfirmed));
    store.written(second.number);
    assert!(store.confirm_save()?);
    Ok(())
}

#[test]
fn incoming_messages_are_readable_at_once_and_hold_nothing_up() -> Result<()> {
    let mut browser = Browser::new();
    let mut store = bound(&mut browser)?;
    let _ = store.apply("design", &[event(2, message("m2", 2, "news"))])?;
    assert_eq!(bodies(&store, "design"), ["private", "news"]);
    assert!(store.pending_writes().is_some());
    assert_eq!(sent(&mut store, 7), send("a", 7));
    drop(store);
    // The unconfirmed event and its cursor are lost together.
    let store = browser.open()?;
    assert_eq!(store.cursor("design")?, Some(1));
    assert_eq!(bodies(&store, "design"), ["private"]);
    Ok(())
}

#[test]
fn a_purge_is_confirmed_once_it_is_stored() -> Result<()> {
    let mut browser = Browser::new();
    let mut store = bound(&mut browser)?;
    assert!(!store.purge(&["design"]).confirmed);
    assert!(bodies(&store, "design").is_empty());
    assert!(!store.purge(&[]).confirmed);
    browser.flush(&mut store);
    assert!(store.purge(&[]).confirmed);
    let store = browser.open()?;
    assert_eq!(store.cursor("design")?, None);
    assert!(operation_ids(&store).is_empty());
    Ok(())
}

#[test]
fn a_denial_is_confirmed_once_it_is_stored() -> Result<()> {
    let mut browser = Browser::new();
    let mut store = bound(&mut browser)?;
    assert!(!store.deny().confirmed());
    assert!(!store.cleared().unwrap().confirmed());
    // The page closes too early. The destroyed key still protects the cells.
    assert!(matches!(browser.open(), Err(Error::KeyMissing)));
    browser.flush(&mut store);
    assert!(store.cleared().unwrap().confirmed());
    // Only the marker is left, and it blocks the next start.
    assert_eq!(browser.cells.len(), 1);
    let mut store = browser.open()?;
    assert!(store.denied());
    store.authorize()?;
    store.enqueue(&submission("new", "design"))?;
    browser.flush(&mut store);
    let store = browser.open()?;
    assert!(!store.denied());
    assert_eq!(operation_ids(&store), ["new"]);
    assert!(bodies(&store, "design").is_empty());
    Ok(())
}

#[test]
fn a_native_store_can_move_to_its_own_thread() {
    fn sendable<T: Send>() {}
    sendable::<Store>();
}
