use aulora_storage::*;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use zeroize::Zeroizing;

pub const MESSAGES: Collection = Collection::MESSAGES;
pub const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Moves only when a test says so.
#[derive(Clone)]
pub struct ManualClock(Arc<Mutex<(u64, Duration)>>);

impl ManualClock {
    pub fn advance(&self, by: Duration) {
        let mut now = self.0.lock().unwrap();
        now.0 += u64::try_from(by.as_millis()).unwrap();
        now.1 += by;
    }
    pub fn turn_back(&self, by: Duration) {
        self.0.lock().unwrap().0 -= u64::try_from(by.as_millis()).unwrap();
    }
}

impl Clock for ManualClock {
    fn unix_ms(&self) -> u64 {
        self.0.lock().unwrap().0
    }
    fn monotonic(&self) -> Duration {
        self.0.lock().unwrap().1
    }
}

/// Stands in for a system keyring, and works across processes.
#[derive(Clone)]
pub struct FileVault {
    dir: PathBuf,
    pub locked: Arc<Mutex<bool>>,
}

impl FileVault {
    pub fn new(dir: PathBuf) -> Self {
        fs::create_dir_all(&dir).unwrap();
        Self {
            dir,
            locked: Arc::default(),
        }
    }
    pub fn lock(&self, locked: bool) {
        *self.locked.lock().unwrap() = locked;
    }
    fn path(&self, name: &str) -> Result<PathBuf, KeyError> {
        if *self.locked.lock().unwrap() {
            return Err(KeyError::Unavailable("locked by the test".into()));
        }
        Ok(self.dir.join(name))
    }
}

impl SecretVault for FileVault {
    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
        Ok(fs::read(self.path(name)?).ok().map(Zeroizing::new))
    }
    fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
        fs::write(self.path(name)?, secret).unwrap();
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), KeyError> {
        let _ = fs::remove_file(self.path(name)?);
        Ok(())
    }
}

/// One device with its own files, clock and keyring.
pub struct Device {
    pub root: PathBuf,
    pub clock: ManualClock,
    pub vault: FileVault,
    /// Steps that fail while they are listed here.
    pub faults: Arc<Mutex<Vec<&'static str>>>,
    /// How many of those steps still succeed first.
    pub passes: Arc<AtomicU32>,
    owned: bool,
}

pub fn account(id: &str) -> Account {
    Account::new("https://fixture.test", id).unwrap()
}

impl Device {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("aulora-storage-{}-{next}", std::process::id());
        let mut device = Self::at(&std::env::temp_dir().join(name));
        device.owned = true;
        device
    }

    pub fn at(root: &Path) -> Self {
        let start = (1_800_000_000_000, Duration::from_secs(1000));
        Self {
            root: root.to_owned(),
            clock: ManualClock(Arc::new(Mutex::new(start))),
            vault: FileVault::new(root.join("keyring")),
            faults: Arc::default(),
            passes: Arc::default(),
            owned: false,
        }
    }

    pub fn store_dir(&self) -> PathBuf {
        self.root.join(account("mira").storage_name())
    }

    pub fn fail(&self, steps: &[&'static str]) {
        self.fail_after(0, steps);
    }

    pub fn fail_after(&self, passes: u32, steps: &[&'static str]) {
        *self.faults.lock().unwrap() = steps.to_vec();
        self.passes.store(passes, Ordering::Relaxed);
    }

    pub fn backend(&self) -> Result<SqliteBackend> {
        let mut backend = SqliteBackend::open(&self.root, &account("mira"))?;
        let faults = self.faults.clone();
        let passes = self.passes.clone();
        backend.set_step_hook(Box::new(move |step| {
            if faults.lock().unwrap().contains(&step) {
                let left = passes.load(Ordering::Relaxed);
                if left > 0 {
                    passes.store(left - 1, Ordering::Relaxed);
                    return Ok(());
                }
                return Err(io::Error::other("injected"));
            }
            Ok(())
        }));
        Ok(backend)
    }

    pub fn open_on(&self, backend: SqliteBackend) -> Result<Store> {
        Store::open_with_clock(
            backend,
            VaultKeys(self.vault.clone()),
            account("mira"),
            Options::default(),
            self.clock.clone(),
        )
    }

    pub fn open(&self) -> Result<Store> {
        self.open_on(self.backend()?)
    }

    /// Everything the store left on disk, in one buffer.
    pub fn bytes_at_rest(&self) -> Vec<u8> {
        let mut bytes = vec![];
        for file in fs::read_dir(self.store_dir()).unwrap() {
            let path = file.unwrap().path();
            // Windows refuses to read the locked file. It's always empty.
            if path.ends_with("lock") {
                continue;
            }
            bytes.extend(path.file_name().unwrap().as_encoded_bytes());
            bytes.extend(fs::read(path).unwrap());
        }
        bytes
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if self.owned {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

pub fn contains(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
}

pub fn message(id: &str, seq: i64, text: &str) -> Change {
    Change::Put {
        collection: MESSAGES,
        record: Record {
            key: id.into(),
            revision: seq,
            position: seq,
            body: text.into(),
        },
        search: Some(SearchText {
            text: text.into(),
            order: seq,
            thread: None,
        }),
    }
}

pub fn deletion(id: &str, revision: i64) -> Change {
    Change::Delete {
        collection: MESSAGES,
        key: id.into(),
        revision,
    }
}

pub fn event(seq: i64, change: Change) -> Event {
    Event {
        seq,
        changes: vec![change],
    }
}

/// The cached messages of a stream, oldest first.
pub fn bodies(store: &Store, stream: &str) -> Vec<String> {
    let records = store.records(stream, MESSAGES, Edge::Oldest, 1000).unwrap();
    records
        .into_iter()
        .map(|r| String::from_utf8(r.body).unwrap())
        .collect()
}

pub fn hits(store: &mut Store, text: &str, streams: &[&str]) -> Vec<String> {
    let results = store.search(text, streams, None, 50).unwrap();
    results.hits.into_iter().map(|hit| hit.id).collect()
}

pub fn submission<'a>(id: &'a str, stream: &'a str) -> Submission<'a> {
    Submission {
        id,
        stream,
        payload: id.as_bytes(),
        replaces: None,
        draft: None,
    }
}

pub fn operation_ids(store: &Store) -> Vec<String> {
    let operations = store.operations().unwrap();
    operations.into_iter().map(|o| o.id).collect()
}
