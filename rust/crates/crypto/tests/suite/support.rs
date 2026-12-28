use aulora_crypto::{
    BoxFuture, Context, HttpClient, HttpRequest, HttpResponse, KeyProvider, Keyring, Local,
    NewVersion, ProviderError, ProviderKind, Providers, Registry, RootKey, Status, StoreError,
    TransportFailed, VersionRecord, rotate,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

pub fn root(seed: u8) -> RootKey {
    RootKey::from_manager(vec![seed; 32]).unwrap()
}

/// Every version configured with a different local key.
pub fn providers(current: (&str, u8), older: &[(&str, u8)]) -> Providers {
    older.iter().fold(
        Providers::new(current.0, "kek", Arc::new(Local::new(root(current.1)))),
        |all, (version, seed)| all.with_version(*version, "kek", Arc::new(Local::new(root(*seed)))),
    )
}

/// A ring whose only version, `1`, is active and proven.
pub async fn ring() -> Keyring {
    let providers = providers(("1", 1), &[]);
    let ring = Keyring::load(&providers, &[]).await;
    rotate(&ring, &providers, &Memory::default()).await.unwrap();
    ring
}

pub fn message(channel: &str) -> Context {
    Context::message(channel)
}

pub fn unchecked(version: &str, status: Status) -> VersionRecord {
    VersionRecord {
        version: version.into(),
        provider: ProviderKind::Local,
        kek_id: "kek".into(),
        status,
        check: None,
    }
}

/// Where a fake store or provider fails once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Nothing was written.
    Before(&'static str),
    /// The write committed but its answer was lost.
    After(&'static str),
}

#[derive(Default)]
pub struct Memory {
    pub rows: Mutex<Vec<VersionRecord>>,
    pub fault: Mutex<Option<Fault>>,
}

impl Memory {
    pub fn with(rows: Vec<VersionRecord>) -> Self {
        Self {
            rows: Mutex::new(rows),
            fault: Mutex::default(),
        }
    }

    fn fail(&self, fault: Fault) -> Result<(), StoreError> {
        let mut planned = self.fault.lock().unwrap();
        if *planned == Some(fault) {
            *planned = None;
            return Err(format!("{fault:?}").into());
        }
        Ok(())
    }

    fn write(
        &self,
        name: &'static str,
        change: impl FnOnce(&mut Vec<VersionRecord>) -> bool,
    ) -> Result<bool, StoreError> {
        self.fail(Fault::Before(name))?;
        let changed = change(&mut self.rows.lock().unwrap());
        self.fail(Fault::After(name))?;
        Ok(changed)
    }

    pub fn status(&self, version: &str) -> Option<Status> {
        let rows = self.rows.lock().unwrap();
        rows.iter()
            .find(|row| row.version == version)
            .map(|row| row.status)
    }
}

impl Registry for Memory {
    async fn list(&self) -> Result<Vec<VersionRecord>, StoreError> {
        self.fail(Fault::Before("list"))?;
        Ok(self.rows.lock().unwrap().clone())
    }

    async fn prepare(&self, new: &NewVersion) -> Result<bool, StoreError> {
        self.write("prepare", |rows| {
            if rows
                .iter()
                .any(|row| row.version == new.version && row.status != Status::Pending)
            {
                return false;
            }
            rows.retain(|row| row.version != new.version);
            rows.push(VersionRecord {
                version: new.version.clone(),
                provider: new.provider,
                kek_id: new.kek_id.clone(),
                status: Status::Pending,
                check: Some(new.check.clone()),
            });
            true
        })
    }

    async fn activate(
        &self,
        version: &str,
        check: &str,
        expected: Option<&str>,
    ) -> Result<bool, StoreError> {
        self.write("activate", |rows| {
            let active = rows
                .iter()
                .find(|row| row.status == Status::Active)
                .map(|row| row.version.clone());
            let ready = rows
                .iter()
                .any(|row| row.version == version && row.check.as_deref() == Some(check));
            if active.as_deref() != expected || !ready {
                return false;
            }
            for row in rows {
                if row.version == version {
                    row.status = Status::Active;
                } else if row.status == Status::Active {
                    row.status = Status::Retired;
                }
            }
            true
        })
    }

    async fn attest(&self, version: &str, check: &str) -> Result<bool, StoreError> {
        self.write("attest", |rows| {
            rows.iter_mut()
                .find(|row| row.version == version && row.check.is_none())
                .map(|row| row.check = Some(check.to_owned()))
                .is_some()
        })
    }
}

/// Gives its key except on the calls listed in `failures`, counted from 1.
pub struct Flaky {
    pub root: RootKey,
    pub failures: Vec<usize>,
    pub calls: AtomicUsize,
}

impl Flaky {
    pub fn new(seed: u8, failures: &[usize]) -> Arc<Self> {
        Arc::new(Self {
            root: root(seed),
            failures: failures.to_vec(),
            calls: AtomicUsize::new(0),
        })
    }
}

impl KeyProvider for Flaky {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Vault
    }

    fn unwrap_root(&self) -> BoxFuture<'_, Result<RootKey, ProviderError>> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        Box::pin(async move {
            if self.failures.contains(&call) {
                Err(ProviderError::Status(503))
            } else {
                Ok(self.root.clone())
            }
        })
    }
}

type Answer =
    Box<dyn Fn(&HttpRequest) -> Option<Result<HttpResponse, TransportFailed>> + Send + Sync>;

/// Answers requests with a function. `None` never answers.
pub struct FakeHttp {
    answer: Answer,
    pub requests: Mutex<Vec<HttpRequest>>,
}

impl FakeHttp {
    pub fn new(
        answer: impl Fn(&HttpRequest) -> Option<Result<HttpResponse, TransportFailed>>
        + Send
        + Sync
        + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            answer: Box::new(answer),
            requests: Mutex::default(),
        })
    }

    pub fn urls(&self) -> Vec<String> {
        let requests = self.requests.lock().unwrap();
        requests.iter().map(|request| request.url.clone()).collect()
    }
}

impl HttpClient for FakeHttp {
    fn post(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportFailed>> {
        let answer = (self.answer)(&request);
        self.requests.lock().unwrap().push(request);
        Box::pin(async move {
            match answer {
                Some(answer) => answer,
                None => std::future::pending().await,
            }
        })
    }
}
