//! One IndexedDB database for one account.
use crate::{cells, journal, vault};
use aulora_storage::{
    Error, Result,
    backend::{Address, Batch, Cell, Write},
};
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    IdbDatabase, IdbFactory, IdbKeyRange, IdbObjectStore, IdbOpenDbRequest, IdbRequest,
    IdbTransaction,
};

const CELLS: &str = "cells";
const KEYS: &str = "keys";
const PLATFORM: &str = "platform";
/// Which write is the last one here: see [`journal`].
const MARK: &str = "mark";
/// How often to ask for a lock that another page still has. A page that is
/// going away gives it up a moment after the next one starts.
const LOCK_TRIES: u32 = 20;
const LOCK_WAIT: u32 = 50;
const FORMAT: u32 = 1;
/// Cells read at once, so that a large account isn't copied in one piece.
const PAGE: u32 = 2000;

/// Only the error's name. Its message can quote a key.
pub fn failed(error: &JsValue) -> Error {
    let name = Reflect::get(error, &"name".into())
        .ok()
        .and_then(|n| n.as_string())
        .unwrap_or_else(|| "unknown".into());
    Error::Storage(name)
}

pub fn call(target: &JsValue, method: &str, arguments: &Array) -> Result<JsValue, JsValue> {
    Reflect::get(target, &method.into())?
        .dyn_into::<Function>()?
        .apply(target, arguments)
}

/// Waits for the `good` event, or fails with the target's error on the `bad` one.
async fn event(target: &JsValue, good: &str, bad: &str) -> Result<()> {
    let promise = Promise::new(&mut |resolve, reject| {
        let _ = Reflect::set(target, &good.into(), &resolve);
        let _ = Reflect::set(target, &bad.into(), &reject);
    });
    JsFuture::from(promise).await.map(|_| ()).map_err(|_| {
        let error = Reflect::get(target, &"error".into());
        failed(&error.unwrap_or(JsValue::NULL))
    })
}

async fn answer(request: &IdbRequest) -> Result<JsValue> {
    event(request, "onsuccess", "onerror").await?;
    request.result().map_err(|e| failed(&e))
}

fn bytes(value: &[u8]) -> JsValue {
    Uint8Array::from(value).into()
}

fn read_bytes(value: JsValue) -> Vec<u8> {
    // Keys come back as an ArrayBuffer and values as they were stored.
    Uint8Array::new(&value).to_vec()
}

/// Holds the account's Web Lock until the returned function is called.
/// `None` when another tab has it.
async fn lock(name: &str) -> Result<Option<Function>> {
    let run = async {
        let navigator = Reflect::get(&js_sys::global(), &"navigator".into())?;
        let locks = Reflect::get(&navigator, &"locks".into())?;
        let release = RefCell::new(None);
        let held = Promise::new(&mut |resolve, _| {
            release.replace(Some(resolve));
        });
        let request = RefCell::new(Ok(JsValue::UNDEFINED));
        let taken = Promise::new(&mut |resolve, reject| {
            let held = held.clone();
            let granted = Closure::once_into_js(move |lock: JsValue| -> JsValue {
                let got = !lock.is_null();
                let _ = resolve.call1(&JsValue::NULL, &got.into());
                // The lock lasts until this promise settles.
                if got { held.into() } else { JsValue::UNDEFINED }
            });
            let options = Object::new();
            let _ = Reflect::set(&options, &"ifAvailable".into(), &JsValue::TRUE);
            let arguments = Array::of3(&name.into(), &options, &granted);
            let asked = call(&locks, "request", &arguments);
            if let Ok(asked) = &asked {
                // A refused request never calls back.
                let _ = call(asked, "catch", &Array::of1(&reject));
            }
            let _ = request.replace(asked);
        });
        request.into_inner()?;
        let got = JsFuture::from(taken).await?.is_truthy();
        Ok(release.into_inner().filter(|_| got))
    };
    run.await.map_err(|e: JsValue| failed(&e))
}

/// What only one tab of this browser does at a time. Dropping it lets the next
/// one, and so does the end of the tab.
pub struct Turn(Function);

impl Turn {
    /// `None` while another tab has it.
    pub async fn take(name: &str) -> Result<Option<Self>> {
        Ok(lock(name).await?.map(Self))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let _ = self.0.call0(&JsValue::NULL);
    }
}

async fn patiently_lock(name: &str) -> Result<Function> {
    for _ in 0..LOCK_TRIES {
        if let Some(unlock) = lock(name).await? {
            return Ok(unlock);
        }
        sleep(LOCK_WAIT).await;
    }
    Err(Error::InUse)
}

pub async fn sleep(milliseconds: u32) {
    let promise = Promise::new(&mut |resolve, _| {
        let timer = Reflect::get(&js_sys::global(), &"setTimeout".into())
            .and_then(JsCast::dyn_into::<Function>);
        if let Ok(timer) = timer {
            let _ = timer.call2(&JsValue::UNDEFINED, &resolve, &milliseconds.into());
        }
    });
    let _ = JsFuture::from(promise).await;
}

fn factory() -> Result<IdbFactory> {
    // Some private windows have none, and reading it can throw.
    Reflect::get(&js_sys::global(), &"indexedDB".into())
        .ok()
        .and_then(|f| f.dyn_into().ok())
        .ok_or_else(|| Error::Storage("no IndexedDB".into()))
}

pub struct Database {
    database: IdbDatabase,
    account: String,
    unlock: Function,
}

pub struct Loaded {
    pub database: Database,
    pub cells: Vec<(Address, Cell)>,
    /// The sealed secret for [`vault::open`].
    pub secret: Option<JsValue>,
    pub mark: String,
}

impl Database {
    /// `account` is the hashed storage name. Fails with `InUse` while another
    /// tab holds the account.
    pub async fn open(account: String) -> Result<Loaded> {
        let name = format!("aulora-{account}");
        let unlock = patiently_lock(&name).await?;
        let request = factory()?
            .open_with_u32(&name, FORMAT)
            .map_err(|e| failed(&e))?;
        let upgrade = Closure::once({
            let request = request.clone();
            move |_: JsValue| {
                // An error here aborts the upgrade, and opening then fails.
                let _ = create(&request);
            }
        });
        request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
        let opened = answer(&request).await;
        let database: IdbDatabase = match opened {
            Ok(database) => database.unchecked_into(),
            Err(error) => {
                let _ = unlock.call0(&JsValue::NULL);
                return Err(error);
            }
        };
        // From here on, dropping it closes the database and frees the lock.
        let database = Self {
            database,
            account,
            unlock,
        };
        let mut mark = database.mark().await?;
        // What the last page couldn't store in time. The lock proves that it
        // is gone, so this can't change any more.
        if let Some(left) = journal::find(&database.account)
            && left.applies(&mark)
        {
            mark = left.mark();
            let secret = left.forget.then_some(None);
            database.apply(Some(&left.batch), secret, &mark).await?;
        }
        journal::remove(&database.account);
        let (cells, secret) = database.load().await?;
        Ok(Loaded {
            database,
            cells,
            secret,
            mark,
        })
    }

    pub fn account(&self) -> &str {
        &self.account
    }

    fn transaction(&self, mode: &str) -> Result<IdbTransaction> {
        let names = Array::of2(&CELLS.into(), &KEYS.into());
        // Chromium's default doesn't wait for the disk.
        let options = Object::new();
        let _ = Reflect::set(&options, &"durability".into(), &"strict".into());
        call(
            &self.database,
            "transaction",
            &Array::of3(&names, &mode.into(), &options),
        )
        .map(JsCast::unchecked_into)
        .map_err(|e| failed(&e))
    }

    async fn mark(&self) -> Result<String> {
        let mark = self
            .transaction("readonly")?
            .object_store(KEYS)
            .and_then(|keys| keys.get(&MARK.into()))
            .map_err(|e| failed(&e))?;
        Ok(answer(&mark).await?.as_string().unwrap_or_default())
    }

    async fn load(&self) -> Result<(Vec<(Address, Cell)>, Option<JsValue>)> {
        const DAMAGED: Error = Error::Damaged("stored cell");
        let transaction = self.transaction("readonly")?;
        let store = |name| transaction.object_store(name).map_err(|e| failed(&e));
        let secret = store(KEYS)?.get(&PLATFORM.into()).map_err(|e| failed(&e))?;
        let secret = Some(answer(&secret).await?).filter(|s| !s.is_undefined());
        let stored = store(CELLS)?;
        let mut cells = vec![];
        let mut after = bytes(&[]);
        loop {
            let page = IdbKeyRange::lower_bound_with_open(&after, true)
                .and_then(|range| {
                    Ok((
                        stored.get_all_keys_with_key_and_limit(&range, PAGE)?,
                        stored.get_all_with_key_and_limit(&range, PAGE)?,
                    ))
                })
                .map_err(|e| failed(&e))?;
            // Both were asked for already, so listen to both before waiting.
            let (keys, values) = (answer(&page.0), answer(&page.1));
            let (keys, values) = both(keys, values).await;
            let (keys, values): (Array, Array) = (keys?.unchecked_into(), values?.unchecked_into());
            for (key, value) in keys.iter().zip(values.iter()) {
                let cell = cells::parse(&read_bytes(key), &read_bytes(value));
                cells.push(cell.ok_or(DAMAGED)?);
            }
            if keys.length() < PAGE {
                return Ok((cells, secret));
            }
            after = keys.get(keys.length() - 1);
        }
    }

    /// Stores everything or nothing. `secret` is a change to the wrapping
    /// secret, which its cells can't be read without. `mark` names the batch.
    pub async fn apply(
        &self,
        batch: Option<&Batch>,
        secret: Option<Option<&[u8]>>,
        mark: &str,
    ) -> Result<()> {
        // Encrypting waits, and a transaction doesn't survive that.
        let secret = match secret {
            None => None,
            Some(None) => Some(None),
            Some(Some(secret)) => Some(Some(vault::seal(secret, &self.account).await?)),
        };
        let transaction = self.transaction("readwrite")?;
        let batch = batch.map(|batch| (batch, mark));
        let written = write(&transaction, batch, secret.as_ref().map(Option::as_ref));
        if let Err(error) = written {
            let _ = transaction.abort();
            return Err(failed(&error));
        }
        event(&transaction, "oncomplete", "onabort").await
    }

    /// Deletes the whole database, for data that can't be opened any more.
    pub async fn delete(account: &str) -> Result<()> {
        let name = format!("aulora-{account}");
        let unlock = lock(&name).await?.ok_or(Error::InUse)?;
        journal::remove(account);
        let request = factory()?.delete_database(&name).map_err(|e| failed(&e))?;
        let done = answer(&request).await;
        let _ = unlock.call0(&JsValue::NULL);
        done.map(|_| ())
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        self.database.close();
        let _ = self.unlock.call0(&JsValue::NULL);
    }
}

fn create(request: &IdbOpenDbRequest) -> Result<(), JsValue> {
    let database: IdbDatabase = request.result()?.unchecked_into();
    database.create_object_store(CELLS)?;
    database.create_object_store(KEYS)?;
    Ok(())
}

/// Asks for every change. The transaction's own event says whether they hold.
fn write(
    transaction: &IdbTransaction,
    batch: Option<(&Batch, &str)>,
    secret: Option<Option<&JsValue>>,
) -> Result<(), JsValue> {
    let keys = transaction.object_store(KEYS)?;
    match secret {
        None => {}
        Some(None) => {
            keys.delete(&PLATFORM.into())?;
        }
        Some(Some(sealed)) => {
            keys.put_with_key(sealed, &PLATFORM.into())?;
        }
    }
    let Some((batch, mark)) = batch else {
        return Ok(());
    };
    keys.put_with_key(&mark.into(), &MARK.into())?;
    let cells = transaction.object_store(CELLS)?;
    if batch.clear {
        cells.clear()?;
    }
    batch.writes.iter().try_for_each(|w| apply(&cells, w))
}

fn apply(store: &IdbObjectStore, write: &Write) -> Result<(), JsValue> {
    match write {
        Write::Put {
            at,
            position,
            value,
        } => {
            let value = bytes(&cells::value(*position, value));
            store.put_with_key(&value, &bytes(&cells::key(at)))?;
        }
        Write::Delete(at) => {
            store.delete(&bytes(&cells::key(at)))?;
        }
        Write::DeleteScope(scope) => {
            let (low, high) = cells::whole_scope(scope);
            let range = IdbKeyRange::bound(&bytes(&low), &bytes(&high))?;
            store.delete(&range)?;
        }
    }
    Ok(())
}

/// Polls both from the start, so that neither misses its event.
async fn both<A, B>(a: impl Future<Output = A>, b: impl Future<Output = B>) -> (A, B) {
    let (mut a, mut b) = (std::pin::pin!(a), std::pin::pin!(b));
    let (mut left, mut right) = (None, None);
    std::future::poll_fn(move |cx| {
        use std::task::Poll::{Pending, Ready};
        if left.is_none()
            && let Ready(value) = a.as_mut().poll(cx)
        {
            left = Some(value);
        }
        if right.is_none()
            && let Ready(value) = b.as_mut().poll(cx)
        {
            right = Some(value);
        }
        if left.is_some() && right.is_some() {
            Ready((left.take().unwrap(), right.take().unwrap()))
        } else {
            Pending
        }
    })
    .await
}
