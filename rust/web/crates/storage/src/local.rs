use crate::{
    database::{Database, Loaded},
    vault::{self, Vault},
};
use aulora_storage::{
    Account, Clock, DeferredBackend, Error, MemoryBackend, Options, Result, Store, VaultKeys,
};
use js_sys::{Date, Function, Promise, Reflect};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};

const LONGEST_WAIT: u32 = 30_000;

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
        let (backend, vault, database, reason) = match Database::open(account.storage_name()).await
        {
            Ok(Loaded {
                database,
                cells,
                secret,
            }) => {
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
        let options = Options::default();
        let store = match backend {
            Some(b) => Store::open_with_clock(b, keys, account, options, PageClock),
            None => {
                Store::open_with_clock(MemoryBackend::default(), keys, account, options, PageClock)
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
        }));
        local.save();
        Ok(local)
    }

    /// Deletes an account's unreadable data, after the reader agreed to lose
    /// what was unsent.
    pub async fn discard(account: &Account) -> Result<()> {
        Database::delete(&account.storage_name()).await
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

    async fn write(&self) -> Result<()> {
        let Some(database) = &self.0.database else {
            return Ok(());
        };
        let batch = self.0.store.borrow().pending_writes();
        let secret = self.0.vault.unsaved();
        let changed = secret
            .as_ref()
            .map(|(_, secret)| secret.as_ref().map(|s| &s[..]));
        database.apply(batch.as_ref(), changed).await?;
        if let Some((change, _)) = secret {
            self.0.vault.saved(change);
        }
        if let Some(batch) = batch {
            self.0.store.borrow_mut().written(batch.number);
        }
        Ok(())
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
        let stored = self.settle(5000).await;
        let cleared = self.0.store.borrow().cleared();
        stored && cleared.is_some_and(|c| c.confirmed())
    }
}

async fn sleep(milliseconds: u32) {
    let promise = Promise::new(&mut |resolve, _| {
        let timer = Reflect::get(&js_sys::global(), &"setTimeout".into())
            .and_then(JsCast::dyn_into::<Function>);
        if let Ok(timer) = timer {
            let _ = timer.call2(&JsValue::UNDEFINED, &resolve, &milliseconds.into());
        }
    });
    let _ = JsFuture::from(promise).await;
}
