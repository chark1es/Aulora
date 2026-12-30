use crate::{
    database::{Database, Loaded, call, sleep},
    journal::{self, Journal},
    unicode::BrowserUnicode,
    vault::{self, Vault},
};
use aulora_storage::{
    Account, Clock, DeferredBackend, Error, MemoryBackend, Options, Result, Store, VaultKeys,
};
use js_sys::{Array, Date, Reflect};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::spawn_local;

const LONGEST_WAIT: u32 = 30_000;
/// How long a new account's secret may take to be stored before it is used
/// anyway. It usually takes a few milliseconds.
const NEW_SECRET: u32 = 3000;

struct PageClock;

impl Clock for PageClock {
    fn unix_ms(&self) -> u64 {
        Date::now().max(0.) as u64
    }
    fn monotonic(&self) -> Duration {
        let now = web_sys::window()
            .and_then(|w| w.performance())
            .map_or(0., |p| p.now());
        Duration::from_secs_f64(now.max(0.) / 1000.)
    }
}

/// Whether the reader's own work is safe. Show anything but `Saved`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saving {
    Saved,
    Saving,
    /// It will be tried again. The name is the browser's, for example
    /// `QuotaExceededError`.
    Failed(String),
}

type Listener = Box<dyn Fn(&Saving)>;

struct Inner {
    store: RefCell<Store>,
    vault: Vault,
    /// Absent when nothing outlives the page.
    database: Option<Database>,
    memory_only: Option<Error>,
    writing: Cell<bool>,
    saving: RefCell<Saving>,
    listener: RefCell<Option<Listener>>,
    /// Names this page's writes: see [`journal`].
    session: String,
    start: String,
    /// The number of the batch that is in the journal.
    left: Cell<Option<u64>>,
    leaving: RefCell<Option<Leaving>>,
}

/// Keeps the listeners for a page that goes away, or that a phone may end
/// without another word once it is hidden.
struct Leaving(Closure<dyn FnMut()>);

impl Leaving {
    fn listen(inner: Weak<Inner>) -> Self {
        let leaving = Self(Closure::new(move || {
            if let Some(inner) = inner.upgrade() {
                Local(inner).leave();
            }
        }));
        let callback = leaving.0.as_ref().unchecked_ref();
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback("pagehide", callback);
            if let Some(document) = window.document() {
                let _ = document.add_event_listener_with_callback("visibilitychange", callback);
            }
        }
        leaving
    }
}

impl Drop for Leaving {
    fn drop(&mut self) {
        let callback = self.0.as_ref().unchecked_ref();
        if let Some(window) = web_sys::window() {
            let _ = window.remove_event_listener_with_callback("pagehide", callback);
            if let Some(document) = window.document() {
                let _ = document.remove_event_listener_with_callback("visibilitychange", callback);
            }
        }
    }
}

fn new_session() -> String {
    Reflect::get(&js_sys::global(), &"crypto".into())
        .and_then(|crypto| call(&crypto, "randomUUID", &Array::new()))
        .ok()
        .and_then(|id| id.as_string())
        // Without it there is no WebCrypto either, and so no durable store.
        .unwrap_or_default()
}

/// One account's store in this tab. A clone is the same store.
#[derive(Clone)]
pub struct Local(Rc<Inner>);

impl Local {
    /// Opens or creates the account's store. Without durable storage, or while
    /// another tab holds the account, it works in memory: see
    /// [`Local::memory_only`]. An error means that stored data exists and
    /// can't be read. Offer [`Local::discard`].
    pub async fn open(account: Account) -> Result<Self> {
        let mut start = String::new();
        let (backend, vault, database, reason) = match Database::open(account.storage_name()).await
        {
            Ok(Loaded {
                database,
                cells,
                secret,
                mark,
            }) => {
                start = mark;
                let secret = match secret {
                    Some(sealed) => Some(vault::open(&sealed, database.account()).await?),
                    None => None,
                };
                let backend = DeferredBackend::load(cells);
                (Some(backend), Vault::load(secret), Some(database), None)
            }
            Err(error @ (Error::InUse | Error::Storage(_))) => {
                (None, Vault::default(), None, Some(error))
            }
            Err(error) => return Err(error),
        };
        let keys = VaultKeys(vault.clone());
        let (options, letters) = (Options::default(), BrowserUnicode::default());
        let store = match backend {
            Some(b) => Store::open_with(b, keys, account, options, PageClock, letters),
            None => {
                let b = MemoryBackend::default();
                Store::open_with(b, keys, account, options, PageClock, letters)
            }
        }?;
        let local = Self(Rc::new(Inner {
            store: RefCell::new(store),
            vault,
            database,
            memory_only: reason,
            writing: Cell::new(false),
            saving: RefCell::new(Saving::Saved),
            listener: RefCell::new(None),
            session: new_session(),
            start,
            left: Cell::new(None),
            leaving: RefCell::new(None),
        }));
        let leaving = Leaving::listen(Rc::downgrade(&local.0));
        *local.0.leaving.borrow_mut() = Some(leaving);
        local.save();
        // A page that goes away can't leave anything for the next start before
        // this is stored: see `leave`. So nobody types before that. It only
        // concerns the account's first start on this device.
        if matches!(local.0.vault.unsaved(), Some((_, Some(_)))) {
            local.settle(NEW_SECRET).await;
        }
        Ok(local)
    }

    /// Deletes an account's unreadable data, after the reader agreed to lose
    /// what was unsent.
    pub async fn discard(account: &Account) -> Result<()> {
        Database::delete(&account.storage_name()).await
    }

    /// Deletes a store by its [`Local::name`], without knowing whose it was. It
    /// fails while another tab has it open.
    pub async fn forget(name: &str) -> Result<()> {
        Database::delete(name).await
    }

    /// What the account's store is called in this browser. Whoever knows the
    /// server and the account can confirm it, and it says nothing else.
    pub fn name(&self) -> String {
        self.0.store.borrow().account().storage_name()
    }

    /// Why a reload loses everything here, if it does. Say so before the
    /// reader writes something.
    pub fn memory_only(&self) -> Option<&Error> {
        self.0.memory_only.as_ref()
    }

    /// Uses the store, then stores what changed. Don't call it from inside.
    pub fn with<T>(&self, work: impl FnOnce(&mut Store) -> T) -> T {
        let result = work(&mut self.0.store.borrow_mut());
        self.save();
        result
    }

    /// Replaces the listener. After `Saved`, ask the outbox what is due again.
    pub fn on_saving(&self, listener: impl Fn(&Saving) + 'static) {
        *self.0.listener.borrow_mut() = Some(Box::new(listener));
    }

    pub fn saving(&self) -> Saving {
        self.0.saving.borrow().clone()
    }

    fn tell(&self, saving: Saving) {
        if *self.0.saving.borrow() == saving {
            return;
        }
        *self.0.saving.borrow_mut() = saving.clone();
        if let Some(listener) = &*self.0.listener.borrow() {
            listener(&saving);
        }
    }

    fn unsaved(&self) -> bool {
        self.0.vault.unsaved().is_some() || self.0.store.borrow().pending_writes().is_some()
    }

    /// One writer at a time, so that batches arrive in order.
    fn save(&self) {
        if self.0.database.is_none() || self.0.writing.get() || !self.unsaved() {
            return;
        }
        self.0.writing.set(true);
        let local = self.clone();
        spawn_local(async move {
            local.tell(Saving::Saving);
            let mut wait = 500;
            while local.unsaved() {
                match local.write().await {
                    Ok(()) => wait = 500,
                    Err(error) => {
                        local.tell(Saving::Failed(match error {
                            Error::Storage(name) => name,
                            other => other.to_string(),
                        }));
                        sleep(wait).await;
                        wait = (wait * 2).min(LONGEST_WAIT);
                    }
                }
            }
            local.0.writing.set(false);
            local.tell(Saving::Saved);
        });
    }

    /// Leaves what isn't confirmed for the next start, without waiting.
    fn leave(&self) {
        let Some(database) = &self.0.database else {
            return;
        };
        let forget = match self.0.vault.unsaved() {
            None => false,
            Some((_, None)) => true,
            // A new secret can't be encrypted without waiting. `open` waits
            // for it, so this is only so while the browser refuses to store it.
            Some((_, Some(_))) => return,
        };
        let Some(batch) = self.0.store.borrow().pending_writes() else {
            return;
        };
        let number = batch.number;
        let journal = Journal {
            start: self.0.start.clone(),
            session: self.0.session.clone(),
            forget,
            batch,
        };
        if journal::leave(database.account(), &journal) {
            self.0.left.set(Some(number));
        }
    }

    async fn write(&self) -> Result<()> {
        let Some(database) = &self.0.database else {
            return Ok(());
        };
        let batch = self.0.store.borrow().pending_writes();
        let secret = self.0.vault.unsaved();
        let changed = secret
            .as_ref()
            .map(|(_, secret)| secret.as_ref().map(|s| &s[..]));
        let number = batch.as_ref().map_or(0, |b| b.number);
        let mark = journal::mark(&self.0.session, number);
        database.apply(batch.as_ref(), changed, &mark).await?;
        if let Some((change, _)) = secret {
            self.0.vault.saved(change);
        }
        if let Some(batch) = batch {
            self.0.store.borrow_mut().written(batch.number);
            if self.0.left.get().is_some_and(|left| left <= batch.number) {
                journal::remove(database.account());
                self.0.left.set(None);
            }
        }
        Ok(())
    }

    /// The number of the last change so far, for [`Local::stores`].
    pub fn latest(&self) -> u64 {
        self.0.store.borrow().latest_write()
    }

    /// Waits until this browser has everything up to this change. Later ones don't count, because
    /// they can fail while this one is there for the next start. `false` if it takes longer than
    /// `limit` milliseconds: then **nobody knows** whether the next start finds it, until it is
    /// stored after all. Without a limit it waits for that.
    pub async fn stores(&self, change: u64, limit: Option<u32>) -> bool {
        let end = limit.map(|limit| Date::now() + f64::from(limit));
        while !self.0.store.borrow().is_written(change) {
            if end.is_some_and(|end| Date::now() >= end) {
                return false;
            }
            sleep(if end.is_some() { 10 } else { 250 }).await;
        }
        true
    }

    /// Waits until everything is stored. `false` if that takes longer than
    /// `limit` milliseconds.
    pub async fn settle(&self, limit: u32) -> bool {
        let end = Date::now() + f64::from(limit);
        while self.0.writing.get() {
            if Date::now() >= end {
                return false;
            }
            sleep(10).await;
        }
        !self.unsaved()
    }

    /// Clears the account here. Revoke the session on the server only after
    /// this, and also when it returns `false`: then show
    /// [`aulora_storage::CLEAR_FAILED`]. Other clones of this can't read
    /// anything any more.
    pub async fn sign_out(self) -> bool {
        let _ = self.with(Store::deny);
        if self.0.database.is_none() {
            // Nothing of this tab outlives it, but the account can have a store
            // here. A tab that has it open deletes it, and says if it can't.
            let deleted = Self::forget(&self.name()).await;
            return matches!(deleted, Ok(()) | Err(Error::InUse));
        }
        let stored = self.settle(5000).await;
        let cleared = self.0.store.borrow().cleared();
        stored && cleared.is_some_and(|c| c.confirmed())
    }
}
