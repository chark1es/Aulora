use crate::{
    Address, Backend, Cell, CommitError, Error, Range, Table, Tag, Write,
    keys::{cell, order, parse, span, whole_scope},
};
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    IdbDatabase, IdbFactory, IdbIndexParameters, IdbKeyRange, IdbObjectStore, IdbOpenDbRequest,
    IdbRequest, IdbTransaction, IdbTransactionMode,
};

const CELLS: &str = "cells";
const ORDER: &str = "order";
/// Holds the block marker, apart from the cells that `erase` clears.
const MARKS: &str = "marks";
const BLOCKED: &str = "blocked";
const FORMAT: u32 = 1;

/// A database for one account. `name` must not say whose it is: use the
/// account's hashed storage name.
pub struct IndexedDb {
    database: IdbDatabase,
    name: String,
    blocked: bool,
    /// Resolving this lets another tab in.
    unlock: Function,
}

/// Only the error's name. Its message can quote a key.
fn failed(error: &JsValue) -> Error {
    let name = Reflect::get(error, &"name".into())
        .ok()
        .and_then(|n| n.as_string())
        .unwrap_or_else(|| "unknown".into());
    Error::Storage(name)
}

fn call(target: &JsValue, method: &str, arguments: &Array) -> Result<JsValue, JsValue> {
    Reflect::get(target, &method.into())?
        .dyn_into::<Function>()?
        .apply(target, arguments)
}

/// Settles with the event of the first name, or fails with one of the others.
async fn event(target: &JsValue, good: &str, bad: &[&str]) -> Result<(), JsValue> {
    let promise = Promise::new(&mut |resolve, reject| {
        let _ = Reflect::set(target, &good.into(), &resolve);
        for name in bad {
            let _ = Reflect::set(target, &(*name).into(), &reject);
        }
    });
    let settled = JsFuture::from(promise).await;
    for name in bad.iter().chain([&good]) {
        let _ = Reflect::set(target, &(*name).into(), &JsValue::NULL);
    }
    settled
        .map(|_| ())
        .map_err(|_| Reflect::get(target, &"error".into()).unwrap_or(JsValue::NULL))
}

async fn answer(request: &IdbRequest) -> Result<JsValue, Error> {
    event(request, "onsuccess", &["onerror"])
        .await
        .map_err(|e| failed(&e))?;
    request.result().map_err(|e| failed(&e))
}

async fn finished(transaction: &IdbTransaction) -> Result<(), Error> {
    event(transaction, "oncomplete", &["onabort"])
        .await
        .map_err(|e| failed(&e))
}

fn bytes(value: &[u8]) -> JsValue {
    Uint8Array::from(value).into()
}

/// Takes the account's lock for as long as the returned function isn't called.
async fn lock(name: &str) -> Result<Function, Error> {
    let window = web_sys::window().ok_or_else(|| Error::Storage("no window".into()))?;
    let locks = Reflect::get(&window.navigator(), &"locks".into()).map_err(|e| failed(&e))?;
    if locks.is_undefined() {
        return Err(Error::Storage("no locks".into()));
    }
    let options = Object::new();
    let _ = Reflect::set(&options, &"ifAvailable".into(), &JsValue::TRUE);
    let release = RefCell::new(None::<Function>);
    let held = Promise::new(&mut |resolve, _| {
        release.replace(Some(resolve));
    });
    let release = release.into_inner().expect("a promise runs its function");
    let callback = RefCell::new(None::<JsValue>);
    let taken = Promise::new(&mut |resolve, _| {
        let held = held.clone();
        let granted = Closure::once_into_js(move |lock: JsValue| -> JsValue {
            let got = !lock.is_null();
            let _ = resolve.call1(&JsValue::NULL, &got.into());
            // The lock lasts until this settles.
            if got { held.into() } else { JsValue::UNDEFINED }
        });
        callback.replace(Some(granted));
    });
    let callback = callback.into_inner().expect("a promise runs its function");
    let request = call(
        &locks,
        "request",
        &Array::of3(&name.into(), &options, &callback),
    )
    .map_err(|e| failed(&e))?;
    // It settles only when the lock ends, so nobody waits for it.
    drop(request);
    let got = JsFuture::from(taken).await.map_err(|e| failed(&e))?;
    if got.is_truthy() {
        Ok(release)
    } else {
        Err(Error::InUse)
    }
}

fn factory() -> Result<IdbFactory, Error> {
    // Missing in some private windows, and reading it can throw.
    let window = web_sys::window().ok_or_else(|| Error::Storage("no window".into()))?;
    Reflect::get(&window, &"indexedDB".into())
        .ok()
        .and_then(|f| f.dyn_into().ok())
        .ok_or_else(|| Error::Storage("no IndexedDB".into()))
}

impl IndexedDb {
    pub async fn open(name: &str) -> Result<Self, Error> {
        let name = format!("aulora-{name}");
        let unlock = lock(&name).await?;
        match Self::connect(&name).await {
            Ok((database, blocked)) => Ok(Self {
                database,
                name,
                blocked,
                unlock,
            }),
            Err(error) => {
                let _ = unlock.call0(&JsValue::NULL);
                Err(error)
            }
        }
    }

    async fn connect(name: &str) -> Result<(IdbDatabase, bool), Error> {
        let request = factory()?
            .open_with_u32(name, FORMAT)
            .map_err(|e| failed(&e))?;
        let upgrade = Closure::once({
            let request = request.clone();
            move |_: JsValue| {
                let _ = create(&request);
            }
        });
        request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
        let database: IdbDatabase = answer(&request).await?.dyn_into().map_err(|e| failed(&e))?;
        let marks = database
            .transaction_with_str(MARKS)
            .and_then(|t| t.object_store(MARKS))
            .map_err(|e| failed(&e))?;
        let mark = marks.get(&BLOCKED.into()).map_err(|e| failed(&e))?;
        let blocked = answer(&mark).await?.is_truthy();
        Ok((database, blocked))
    }

    /// Chromium's default only promises that the system has the data. `strict`
    /// waits for the disk.
    fn write(&self, store: &str) -> Result<(IdbTransaction, IdbObjectStore), Error> {
        let options = Object::new();
        let _ = Reflect::set(&options, &"durability".into(), &"strict".into());
        let arguments = Array::of3(&store.into(), &"readwrite".into(), &options);
        let transaction: IdbTransaction = call(&self.database, "transaction", &arguments)
            .and_then(JsCast::dyn_into)
            .map_err(|e| failed(&e))?;
        let store = transaction.object_store(store).map_err(|e| failed(&e))?;
        Ok((transaction, store))
    }

    fn read(&self) -> Result<IdbObjectStore, Error> {
        if self.blocked {
            return Err(Error::Blocked);
        }
        self.database
            .transaction_with_str_and_mode(CELLS, IdbTransactionMode::Readonly)
            .and_then(|t| t.object_store(CELLS))
            .map_err(|e| failed(&e))
    }

    async fn mark(&mut self, blocked: bool) -> Result<(), Error> {
        let (transaction, marks) = self.write(MARKS)?;
        marks
            .put_with_key(&blocked.into(), &BLOCKED.into())
            .map_err(|e| failed(&e))?;
        finished(&transaction).await
    }
}

fn create(request: &IdbOpenDbRequest) -> Result<(), JsValue> {
    let database: IdbDatabase = request.result()?.dyn_into()?;
    let cells = database.create_object_store(CELLS)?;
    let unique = IdbIndexParameters::new();
    unique.set_unique(true);
    cells.create_index_with_str_and_optional_parameters(ORDER, "o", &unique)?;
    database.create_object_store(MARKS)?;
    Ok(())
}

/// A stored cell is `{o: index key, v: value}`.
fn record(value: &JsValue) -> Result<Cell, Error> {
    let part = |name: &str| {
        Reflect::get(value, &name.into())
            .ok()
            .and_then(|p| p.dyn_into::<Uint8Array>().ok())
            .map(|p| p.to_vec())
            .ok_or_else(|| Error::Storage("a damaged cell".into()))
    };
    let (position, key) =
        parse(&part("o")?).ok_or_else(|| Error::Storage("a damaged cell".into()))?;
    Ok(Cell {
        key,
        position,
        value: part("v")?,
    })
}

fn apply(cells: &IdbObjectStore, write: &Write) -> Result<(), JsValue> {
    match write {
        Write::Put {
            at,
            position,
            value,
        } => {
            let stored = Object::new();
            let index = order(at.table, &at.scope, *position, &at.key);
            Reflect::set(&stored, &"o".into(), &bytes(&index))?;
            Reflect::set(&stored, &"v".into(), &bytes(value))?;
            cells.put_with_key(&stored, &bytes(&cell(at)))?;
        }
        Write::Delete(at) => {
            cells.delete(&bytes(&cell(at)))?;
        }
        Write::DeleteScope(scope) => {
            let (low, high) = whole_scope(scope);
            cells.delete(&IdbKeyRange::bound(&bytes(&low), &bytes(&high))?)?;
        }
    }
    Ok(())
}

impl Backend for IndexedDb {
    async fn get(&self, at: &Address) -> Result<Option<Cell>, Error> {
        let request = self
            .read()?
            .get(&bytes(&cell(at)))
            .map_err(|e| failed(&e))?;
        let found = answer(&request).await?;
        if found.is_undefined() {
            return Ok(None);
        }
        record(&found).map(Some)
    }

    async fn list(&self, table: Table, scope: &Tag, range: Range) -> Result<Vec<Cell>, Error> {
        let index = self.read()?.index(ORDER).map_err(|e| failed(&e))?;
        // A limit of 0 would mean no limit.
        let Ok(limit @ 1..) = u32::try_from(range.limit.min(u32::MAX as usize)) else {
            return Ok(vec![]);
        };
        let (low, skip_low, high, skip_high) = span(table, scope, &range);
        let span = IdbKeyRange::bound_with_lower_open_and_upper_open(
            &bytes(&low),
            &bytes(&high),
            skip_low,
            skip_high,
        )
        .map_err(|e| failed(&e))?;
        if !range.descending {
            let request = index
                .get_all_with_key_and_limit(&span, limit)
                .map_err(|e| failed(&e))?;
            let found: Array = answer(&request).await?.unchecked_into();
            return found.iter().map(|value| record(&value)).collect();
        }
        // Only a cursor goes backwards in every browser.
        let arguments = Array::of2(&span, &"prev".into());
        let request: IdbRequest = call(&index, "openCursor", &arguments)
            .and_then(JsCast::dyn_into)
            .map_err(|e| failed(&e))?;
        let mut found = vec![];
        loop {
            let cursor = answer(&request).await?;
            if cursor.is_null() {
                return Ok(found);
            }
            let value = Reflect::get(&cursor, &"value".into()).map_err(|e| failed(&e))?;
            found.push(record(&value)?);
            if found.len() == range.limit {
                return Ok(found);
            }
            call(&cursor, "continue", &Array::new()).map_err(|e| failed(&e))?;
        }
    }

    async fn commit(&mut self, writes: &[Write]) -> Result<(), CommitError> {
        if self.blocked {
            return Err(CommitError::Rejected(Error::Blocked));
        }
        let (transaction, cells) = self.write(CELLS).map_err(CommitError::Rejected)?;
        for write in writes {
            if let Err(error) = apply(&cells, write) {
                let _ = transaction.abort();
                return Err(CommitError::Rejected(failed(&error)));
            }
        }
        // An aborted transaction stored nothing.
        finished(&transaction).await.map_err(CommitError::Rejected)
    }

    fn durable(&self) -> bool {
        true
    }
    fn blocked(&self) -> bool {
        self.blocked
    }
    async fn block(&mut self) -> Result<(), Error> {
        // In force here even if the marker can't be stored.
        self.blocked = true;
        self.mark(true).await
    }
    async fn erase(&mut self) -> Result<(), Error> {
        let (transaction, cells) = self.write(CELLS)?;
        cells.clear().map_err(|e| failed(&e))?;
        finished(&transaction).await
    }
    async fn release(&mut self) -> Result<(), Error> {
        self.mark(false).await?;
        self.blocked = false;
        Ok(())
    }
    async fn remove(self) -> Result<(), Error> {
        self.database.close();
        let request = factory()?
            .delete_database(&self.name)
            .map_err(|e| failed(&e))?;
        answer(&request).await.map(|_| ())
    }
}

impl Drop for IndexedDb {
    fn drop(&mut self) {
        self.database.close();
        let _ = self.unlock.call0(&JsValue::NULL);
    }
}
