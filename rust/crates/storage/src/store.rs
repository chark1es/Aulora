use crate::{
    Account, Error, KeyProvider, MemoryBackend, Result, Risk, Unicode,
    backend::{Address, Backend, Batch, Cell, CommitError, Range, Table, Tag, Write},
    cipher::Cipher,
    clock::Clock,
    keys::{DataKey, KeyError},
    lease::{Lease, LeaseState},
    outbox::Outbox,
    projection::Stream,
    search::Search,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub(crate) const META: Table = Table(1);
pub(crate) const STREAM: Table = Table(2);
pub(crate) const OUTBOX: Table = Table(3);
pub(crate) const DRAFT: Table = Table(4);
pub(crate) const WINDOW: Table = Table(5);
pub(crate) const SEGMENT: Table = Table(6);
pub(crate) const MARKER: Table = Table(7);
pub(crate) const SETTING: Table = Table(8);
/// Collections use the tables from here up.
pub(crate) const FIRST_COLLECTION: u8 = 32;

/// Upgrades records written by schema `index + 1` to the next schema. Each
/// step and its new version number commit together, so a crash repeats at most
/// one step. A new entry here raises the schema version.
pub(crate) type Migration = fn(&Store) -> Result<Vec<Write>>;
const MIGRATIONS: &[Migration] = &[];

/// These two cells are read before there is a key. The wrapped key protects
/// itself, and the version only selects migrations or a refusal.
fn meta(name: &[u8; 16]) -> Address {
    Address {
        table: META,
        scope: [0; 16],
        key: *name,
    }
}
const SCHEMA_CELL: &[u8; 16] = b"schema version..";
const KEY_CELL: &[u8; 16] = b"wrapped data key";

fn schema_write(version: u32) -> Write {
    Write::Put {
        at: meta(SCHEMA_CELL),
        position: 0,
        value: version.to_be_bytes().to_vec(),
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    /// How long cached content stays readable without the server. Matches the
    /// longest retry epoch.
    pub lease: Duration,
    /// Most unresolved operations in the outbox.
    pub outbox: usize,
    /// Shortest time between two archive pages.
    pub backfill_interval: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            lease: Duration::from_secs(14 * 24 * 60 * 60),
            outbox: 32,
            backfill_interval: Duration::from_millis(500),
        }
    }
}

/// Whether saved work outlives the process. Show it when it doesn't.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Persistence {
    Durable,
    MemoryOnly {
        reason: String,
        /// An earlier store is on disk but can't be opened yet. It can hold
        /// unsent messages. It stays untouched until secure storage returns.
        waiting: bool,
    },
}

/// What happened to each part of the local data.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use = "a failure means that local data may remain"]
pub struct Cleared {
    /// A durable marker blocks the records, even after a crash.
    pub marked: Result<()>,
    /// The platform key is gone, so the records can't be decrypted.
    pub key_destroyed: Result<()>,
    pub erased: Result<()>,
}

impl Cleared {
    /// False shows [`crate::CLEAR_FAILED`], even if another step succeeded.
    pub fn confirmed(&self) -> bool {
        self.marked.is_ok() && self.key_destroyed.is_ok() && self.erased.is_ok()
    }

    /// Changes that the caller still has to store aren't done.
    fn unless_pending(mut self, pending: bool) -> Self {
        if pending {
            self.marked = self.marked.and(Err(Error::Unconfirmed));
            self.erased = self.erased.and(Err(Error::Unconfirmed));
        }
        self
    }
}

#[derive(Debug)]
#[must_use = "a failure means that a session or local data may remain"]
pub struct SignedOut<E> {
    /// What the callback reported about the server's session.
    pub revoked: Result<(), E>,
    pub cleared: Cleared,
}

/// One account's local data. Methods block on disk and sometimes on secure
/// storage, so call them away from the UI thread and async workers.
pub struct Store {
    pub(crate) backend: Box<dyn Backend>,
    /// The disk store behind a memory-only session. Held so that no other
    /// process opens it and so that sign-out clears it too.
    dormant: Option<Box<dyn Backend>>,
    keys: Box<dyn KeyProvider>,
    pub(crate) clock: Box<dyn Clock>,
    pub(crate) unicode: Box<dyn Unicode>,
    account: Account,
    pub(crate) options: Options,
    persistence: Persistence,
    /// Absent after denial.
    cipher: Option<Cipher>,
    schema: u32,
    lease: Lease,
    pub(crate) outbox: Outbox,
    pub(crate) streams: BTreeMap<String, Stream>,
    pub(crate) search: Search,
    /// Revoked streams whose deletion isn't durable yet.
    pub(crate) unpurged: BTreeSet<String>,
    /// Writes from an uncertain save that must reach disk before any others.
    pub(crate) carried: Vec<Write>,
    /// The drafts whose last save failed, and all drafts of a store that is only in memory, each
    /// once for either reason. See [`Store::risks`].
    pub(crate) risky: Vec<Risk>,
    /// See [`Store::typed`]. A list for the same reason as `risky`: a web page would have to load the
    /// code of one more kind of map.
    pub(crate) typed: Vec<(String, String, u64)>,
    /// The latest denial or sign-out, and the change that completed it.
    cleared: Option<(Cleared, u64)>,
}

impl Store {
    #[cfg(all(not(target_family = "wasm"), feature = "unicode-tables"))]
    pub fn open(
        backend: impl Backend + 'static,
        keys: impl KeyProvider + 'static,
        account: Account,
        options: Options,
    ) -> Result<Self> {
        Self::open_with_clock(
            backend,
            keys,
            account,
            options,
            crate::SystemClock::default(),
        )
    }

    #[cfg(feature = "unicode-tables")]
    pub fn open_with_clock(
        backend: impl Backend + 'static,
        keys: impl KeyProvider + 'static,
        account: Account,
        options: Options,
        clock: impl Clock + 'static,
    ) -> Result<Self> {
        Self::open_with(backend, keys, account, options, clock, crate::UnicodeTables)
    }

    /// Opens a store or creates it. If an earlier sign-out or denial didn't
    /// finish, this finishes it and returns a denied store.
    pub fn open_with(
        backend: impl Backend + 'static,
        keys: impl KeyProvider + 'static,
        account: Account,
        options: Options,
        clock: impl Clock + 'static,
        unicode: impl Unicode + 'static,
    ) -> Result<Self> {
        let mut store = Self {
            backend: Box::new(backend),
            dormant: None,
            keys: Box::new(keys),
            clock: Box::new(clock),
            unicode: Box::new(unicode),
            account,
            options,
            persistence: Persistence::Durable,
            cipher: None,
            schema: Self::supported(MIGRATIONS),
            lease: Lease::default(),
            outbox: Outbox::default(),
            streams: BTreeMap::new(),
            search: Search::default(),
            unpurged: BTreeSet::new(),
            carried: vec![],
            risky: vec![],
            typed: vec![],
            cleared: None,
        };
        if store.backend.blocked() {
            let _ = store.wipe();
            return Ok(store);
        }
        store.unlock(MIGRATIONS)?;
        // Finish what an earlier process couldn't. Until it works, the
        // revoked streams stay hidden.
        let _ = store.purge(&[]);
        Ok(store)
    }

    /// Deletes a store that can't be opened, after the user agreed to lose its
    /// unsent work. Open it again to start fresh.
    pub fn clear(
        backend: &mut impl Backend,
        keys: &impl KeyProvider,
        account: &Account,
    ) -> Cleared {
        Self::clear_with(backend, || keys.destroy(account))
    }

    /// The same for one that an earlier run of the app has marked, by its
    /// [`Account::storage_name`]. Whose it was isn't written down anywhere.
    pub fn clear_marked(
        backend: &mut impl Backend,
        keys: &impl KeyProvider,
        name: &str,
    ) -> Cleared {
        Self::clear_with(backend, || keys.destroy_named(name))
    }

    fn clear_with(
        backend: &mut impl Backend,
        destroy: impl FnOnce() -> std::result::Result<(), KeyError>,
    ) -> Cleared {
        let mut cleared = Cleared {
            marked: backend.block(),
            key_destroyed: destroy().map_err(Error::from),
            erased: backend.erase(),
        };
        if cleared.confirmed() {
            cleared.erased = backend.remove();
        }
        cleared.unless_pending(backend.confirmed() < backend.latest())
    }

    fn supported(steps: &[Migration]) -> u32 {
        u32::try_from(steps.len()).expect("few migrations") + 1
    }

    fn unlock(&mut self, steps: &[Migration]) -> Result<()> {
        let schema = self.backend.get(&meta(SCHEMA_CELL))?;
        let wrapped = self.backend.get(&meta(KEY_CELL))?;
        let (schema, wrapped) = match (schema, wrapped) {
            (None, None) => return self.create(),
            (Some(schema), Some(wrapped)) => (schema.value, wrapped.value),
            _ => return Err(Error::Damaged("key record")),
        };
        let found = <[u8; 4]>::try_from(&schema[..])
            .map(u32::from_be_bytes)
            .ok()
            .filter(|version| *version > 0)
            .ok_or(Error::Damaged("schema version"))?;
        let supported = Self::supported(steps);
        if found > supported {
            return Err(Error::NewerSchema { found, supported });
        }
        match self
            .keys
            .unwrap(&self.account, &wrapped)
            .map_err(Error::from)
        {
            Ok(key) => self.cipher = Some(Cipher::new(&self.account, &key)),
            Err(Error::KeyUnavailable(reason)) => return self.use_memory(reason, true),
            Err(error) => return Err(error),
        }
        self.migrate(found, steps)?;
        self.load()
    }

    fn migrate(&mut self, found: u32, steps: &[Migration]) -> Result<()> {
        self.schema = found;
        for step in steps.iter().skip(found as usize - 1) {
            self.schema += 1;
            let mut writes = step(self)?;
            writes.push(schema_write(self.schema));
            self.backend.commit(&writes)?;
        }
        Ok(())
    }

    fn create(&mut self) -> Result<()> {
        let key = DataKey::generate()?;
        let wrapped = match self.keys.wrap(&self.account, &key).map_err(Error::from) {
            Ok(wrapped) => wrapped,
            Err(Error::KeyUnavailable(reason)) => return self.use_memory(reason, false),
            Err(error) => return Err(error),
        };
        self.cipher = Some(Cipher::new(&self.account, &key));
        // Signing in is the first authorization.
        self.lease.renew(self.clock.unix_ms());
        let rules = self.rules_write()?;
        let created = self.commit(vec![
            schema_write(self.schema),
            rules,
            Write::Put {
                at: meta(KEY_CELL),
                position: 0,
                value: wrapped,
            },
        ]);
        if created.is_err() {
            self.cipher = None;
        }
        self.persistence = if self.backend.durable() {
            Persistence::Durable
        } else {
            Persistence::MemoryOnly {
                reason: "this device keeps no local data".into(),
                waiting: false,
            }
        };
        created.map_err(Error::from)
    }

    fn use_memory(&mut self, reason: String, waiting: bool) -> Result<()> {
        self.cipher = Some(Cipher::new(&self.account, &DataKey::generate()?));
        let disk = std::mem::replace(&mut self.backend, Box::new(MemoryBackend::default()));
        self.dormant = Some(disk);
        self.persistence = Persistence::MemoryOnly { reason, waiting };
        self.lease.renew(self.clock.unix_ms());
        Ok(())
    }

    fn load(&mut self) -> Result<()> {
        let lease = self.address(META, self.scope("device", "")?, "lease")?;
        let (_, record) = self.read(&lease)?.ok_or(Error::Damaged("lease"))?;
        self.lease = Lease::load(&record)?;
        self.load_streams()?;
        self.load_outbox()?;
        self.check_rules()
    }

    pub fn account(&self) -> &Account {
        &self.account
    }

    pub fn persistence(&self) -> &Persistence {
        &self.persistence
    }

    /// Whether only `authorize` can make this store usable.
    pub fn denied(&self) -> bool {
        self.cipher.is_none()
    }

    /// The latest denial or sign-out. Right after opening, it's one that an
    /// earlier process started and this one finished. The server's session may
    /// then still need to be revoked. With a [`crate::DeferredBackend`] it's
    /// confirmed once its writes are.
    pub fn cleared(&self) -> Option<Cleared> {
        let (cleared, change) = self.cleared.clone()?;
        Some(cleared.unless_pending(self.disk().confirmed() < change))
    }

    /// Where data for the next start goes, even in a memory-only session.
    fn disk(&self) -> &dyn Backend {
        self.dormant.as_deref().unwrap_or(&*self.backend)
    }

    /// Whether an earlier store is on disk and out of reach.
    pub(crate) fn waiting(&self) -> bool {
        matches!(
            self.persistence,
            Persistence::MemoryOnly { waiting: true, .. }
        )
    }

    /// Whether every change so far is durable.
    pub(crate) fn settled(&self) -> bool {
        let disk = self.disk();
        disk.confirmed() >= disk.latest()
    }

    /// Writes for the caller to store, if the backend is a
    /// [`crate::DeferredBackend`]. Ask after every call that changes the store.
    ///
    /// Apply a batch in one transaction: clear if it says so, then each write
    /// in order. A batch repeats everything that isn't confirmed yet, so
    /// dropping a failed one is safe and applying one twice changes nothing.
    /// If more than one is on its way, start them in the order they were given
    /// out.
    pub fn pending_writes(&self) -> Option<Batch> {
        self.disk().pending()
    }

    /// Reports that the batch with this number is durable. Report nothing
    /// after a failure. Ask for the pending writes again instead.
    pub fn written(&mut self, number: u64) {
        match &mut self.dormant {
            Some(disk) => disk.written(number),
            None => self.backend.written(number),
        }
    }

    /// The number of the latest change, for [`Store::is_written`]. Ask right after the call that
    /// made it.
    pub fn latest_write(&self) -> u64 {
        self.disk().latest()
    }

    /// Whether this change and all before it are durable, whatever became of later ones. Always so
    /// with a backend whose `Ok` already means that.
    pub fn is_written(&self, number: u64) -> bool {
        self.disk().confirmed() >= number
    }

    /// Call when the app returns to the foreground and at least hourly, so
    /// that the stored clock keeps up. An expired lease hides all content.
    pub fn lease(&mut self) -> Result<LeaseState> {
        if self.denied() {
            return Err(Error::Denied);
        }
        let checked = self.lease.check(self.clock.unix_ms(), self.options.lease);
        // A failed write is repeated with the next one.
        let _ = self.commit(vec![]);
        Ok(match checked {
            Ok(remaining) => LeaseState::Active { remaining },
            Err(_) => LeaseState::Expired,
        })
    }

    /// Call each time the server accepts this account on a ready connection.
    /// Renews the lease and lets the outbox replay on the new connection. A
    /// denied store starts again, empty and with a new key.
    pub fn authorize(&mut self) -> Result<()> {
        if self.denied() {
            if let Some(disk) = self.dormant.take() {
                self.backend = disk;
            }
            self.backend.erase().map_err(|_| Error::ClearFailed)?;
            self.backend.release()?;
            self.create()?;
            self.cleared = None;
        }
        self.outbox.reconnected();
        self.lease.renew(self.clock.unix_ms());
        // If this fails, the disk keeps the earlier, shorter lease for now.
        let _ = self.commit(vec![]);
        Ok(())
    }

    /// Call when the server denies this account. The store stays blocked, here
    /// and after a restart, until `authorize`.
    pub fn deny(&mut self) -> Cleared {
        self.wipe()
    }

    /// Signs out. `revoke` ends the session on the server and needs its own
    /// deadline. Its failure doesn't stop the local clear.
    ///
    /// Everything is blocked before `revoke` runs. Drop the store afterwards.
    /// A browser can't wait here for its server or its storage, so it calls
    /// `deny`, stores the pending writes and then revokes the session.
    ///
    /// If the disk refuses every write and the key can't be destroyed either,
    /// the records survive and a restart can open them. `Cleared::confirmed`
    /// is then false.
    pub fn sign_out<E>(&mut self, revoke: impl FnOnce() -> Result<(), E>) -> SignedOut<E> {
        let marked = self.block();
        let revoked = revoke();
        let mut cleared = self.finish(marked);
        if cleared.confirmed() {
            cleared.erased = self.each_backend(|backend| backend.remove());
            self.cleared = Some((cleared.clone(), 0));
        }
        SignedOut { revoked, cleared }
    }

    fn wipe(&mut self) -> Cleared {
        let marked = self.block();
        self.finish(marked)
    }

    fn block(&mut self) -> Result<()> {
        self.cipher = None;
        self.outbox = Outbox::default();
        self.search = Search::default();
        self.streams.clear();
        self.unpurged.clear();
        self.carried.clear();
        self.each_backend(|backend| backend.block())
    }

    fn finish(&mut self, marked: Result<()>) -> Cleared {
        let destroyed = self.keys.destroy(&self.account).map_err(Error::from);
        // Nothing was ever stored under a key that couldn't be created.
        let unused = matches!(
            self.persistence,
            Persistence::MemoryOnly { waiting: false, .. }
        );
        let cleared = Cleared {
            marked,
            key_destroyed: if unused { Ok(()) } else { destroyed },
            erased: self.each_backend(|backend| backend.erase()),
        };
        self.cleared = Some((cleared.clone(), self.disk().latest()));
        cleared.unless_pending(!self.settled())
    }

    /// Runs on both backends, even if the first fails.
    fn each_backend(&mut self, step: fn(&mut dyn Backend) -> Result<()>) -> Result<()> {
        let active = step(&mut *self.backend);
        let dormant = self.dormant.as_mut().map_or(Ok(()), |b| step(&mut **b));
        active.and(dormant)
    }

    /// Fails while content must stay hidden.
    pub(crate) fn readable(&self) -> Result<()> {
        self.cipher()?;
        self.lease
            .check(self.clock.unix_ms(), self.options.lease)
            .map(drop)
    }

    pub(crate) fn cipher(&self) -> Result<&Cipher> {
        self.cipher.as_ref().ok_or(Error::Denied)
    }

    /// Records in different kinds of scope share no visible value, even for
    /// the same stream.
    pub(crate) fn scope(&self, kind: &str, name: &str) -> Result<Tag> {
        Ok(self.cipher()?.tag("scope", &[kind, name]))
    }

    pub(crate) fn address(&self, table: Table, scope: Tag, key: &str) -> Result<Address> {
        let table_name = table.0.to_string();
        Ok(Address {
            table,
            scope,
            key: self.cipher()?.tag("key", &[&table_name, key]),
        })
    }

    pub(crate) fn put(&self, at: Address, position: i64, text: &[u8]) -> Result<Write> {
        let value = self.cipher()?.seal(&at, position, self.schema, text)?;
        Ok(Write::Put {
            at,
            position,
            value,
        })
    }

    pub(crate) fn open_cell(&self, table: Table, scope: Tag, cell: &Cell) -> Result<Vec<u8>> {
        let at = Address {
            table,
            scope,
            key: cell.key,
        };
        let (version, text) = self.cipher()?.open(&at, cell.position, &cell.value)?;
        if version == 0 || version > self.schema {
            return Err(Error::Damaged("record version"));
        }
        Ok(text)
    }

    pub(crate) fn read(&self, at: &Address) -> Result<Option<(i64, Vec<u8>)>> {
        self.backend
            .get(at)?
            .map(|cell| Ok((cell.position, self.open_cell(at.table, at.scope, &cell)?)))
            .transpose()
    }

    /// Every record in one scope, by position.
    pub(crate) fn read_all(&self, table: Table, scope: Tag) -> Result<Vec<(i64, Vec<u8>)>> {
        const PAGE: usize = 256;
        let mut range = Range::first(PAGE);
        let mut found = vec![];
        loop {
            let page = self.backend.list(table, &scope, range)?;
            for cell in &page {
                found.push((cell.position, self.open_cell(table, scope, cell)?));
            }
            match page.last() {
                Some(last) if page.len() == PAGE => range.from = Some((last.position, last.key)),
                _ => return Ok(found),
            }
        }
    }

    /// The only path to the backend after opening. Unsaved outbox decisions
    /// and earlier uncertain writes go first, in the same transaction.
    pub(crate) fn commit(&mut self, writes: Vec<Write>) -> Result<(), CommitError> {
        let sends = !self.outbox.is_saved() || !self.carried.is_empty();
        let mut all = self.carried.clone();
        let extra = self.unsaved().map_err(CommitError::Rejected)?;
        all.extend(extra);
        all.extend(writes);
        if all.is_empty() {
            return Ok(());
        }
        self.backend.commit(&all)?;
        self.carried.clear();
        if sends {
            self.outbox.depends_on(self.backend.latest());
        }
        self.outbox.saved();
        self.lease.saved();
        for stream in self.streams.values_mut() {
            stream.stored = true;
        }
        Ok(())
    }

    fn unsaved(&self) -> Result<Vec<Write>> {
        let mut writes = self.outbox_writes()?;
        for (name, stream) in self.streams.iter().filter(|(_, s)| !s.stored) {
            writes.push(self.stream_write(name, stream)?);
        }
        if let Some(record) = self.lease.unsaved() {
            let at = self.address(META, self.scope("device", "")?, "lease")?;
            writes.push(self.put(at, 0, &record)?);
        }
        Ok(writes)
    }
}

#[cfg(test)]
mod tests;
