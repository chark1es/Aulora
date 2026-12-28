//! All of it together for an app on a computer: the accounts, the threads that work for them
//! and a store for each. The app draws, and opens pages in the browser.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
    path::PathBuf,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use aulora_api::identity::{Device, path};
use aulora_api_client::News;
use aulora_storage::{Account as Owner, Error, KeyProvider, Persistence, SecretVault, Store};
use rustls::crypto::CryptoProvider;

use crate::{
    Accounts, Chance, Do, Event, Now, Told,
    hands::{Hands, Revoke},
    lists::WORKSPACE,
    net::Trust,
    shelf::{Place, Shelf},
    vault::Vault,
};

/// What an app has to bring.
pub struct Setup<K, V, T> {
    /// What the person sees in the list of sessions.
    pub device: Device,
    /// Names the app, its version and the system to servers.
    pub agent: String,
    /// What a server's minimum is compared with.
    pub version: &'static str,
    pub trust: fn(&CryptoProvider) -> T,
    /// Private to the app, and left out of backups. Without one, nothing is kept.
    pub folder: Option<PathBuf>,
    /// The key store, for the stores and for the sign-ins.
    pub keys: fn() -> K,
    pub vault: V,
}

/// Something came from another thread. Pass it to [`Desk::handle`].
pub enum Happened {
    Event(Event),
    /// The store of this account is open. An error means that an earlier one can't be opened
    /// and stays as it is, and that one in memory takes its place.
    Opened {
        number: u64,
        how: Result<Persistence, Error>,
    },
    /// Someone signed out. False if some of the data may still be on this computer.
    Cleared(bool),
}

/// What the app has to do after a call.
#[derive(Debug, Default)]
pub struct Step {
    /// In order.
    pub told: Vec<Told>,
    /// Open this page. If no browser does, call [`Accounts::no_browser`].
    pub browse: Option<String>,
}

pub struct Desk<K> {
    accounts: Accounts,
    hands: Hands,
    place: Option<Arc<Place<K>>>,
    tell: Arc<dyn Fn(Happened) + Send + Sync>,
    /// By who it belongs to, since a new sign-in to the same account has another number.
    shelves: HashMap<Owner, Shelf>,
    owners: BTreeMap<u64, Owner>,
}

impl<K: KeyProvider + 'static> Desk<K> {
    /// `tell` hands what happens to the thread that this is in.
    pub fn new<V: SecretVault + 'static, T: Trust + 'static>(
        setup: Setup<K, V, T>,
        tell: impl Fn(Happened) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let tell: Arc<dyn Fn(Happened) + Send + Sync> = Arc::new(tell);
        let mark = setup.folder.as_ref().map(|folder| folder.join("signed-in"));
        let events = tell.clone();
        let hands = Hands::start(
            setup.agent,
            setup.version,
            setup.trust,
            Vault::new(setup.vault, mark),
            Arc::new(move |event| events(Happened::Event(event))),
        )?;
        let (accounts, first) = Accounts::new(setup.device, chance());
        let keys = setup.keys;
        let place = setup.folder.map(|folder| Place::new(folder, keys));
        let this = Self {
            accounts,
            hands,
            place: place.map(Arc::new),
            tell,
            shelves: HashMap::new(),
            owners: BTreeMap::new(),
        };
        for one in first {
            this.hands.carry_out(one);
        }
        Ok(this)
    }

    pub fn accounts(&self) -> &Accounts {
        &self.accounts
    }

    pub fn handle(&mut self, happened: Event) -> Step {
        self.act(|accounts, now| accounts.handle(happened, now))
    }

    /// Lets the accounts decide something, and does it.
    pub fn act(&mut self, decide: impl FnOnce(&mut Accounts, Now) -> Vec<Do>) -> Step {
        self.ask(|accounts, now| ((), decide(accounts, now))).1
    }

    /// The same for a call that also returns something.
    pub fn ask<R>(&mut self, decide: impl FnOnce(&mut Accounts, Now) -> (R, Vec<Do>)) -> (R, Step) {
        let (result, out) = decide(&mut self.accounts, now());
        let mut step = Step {
            told: self.accounts.told(),
            browse: None,
        };
        // First, so that a store is there before its connection says anything.
        for told in &step.told {
            self.follow(told);
        }
        for one in out {
            match one {
                Do::Browse(page) => step.browse = Some(page),
                one => self.hands.carry_out(one),
            }
        }
        (result, step)
    }

    /// Runs `work` on an account's store, in the store's thread. `done` gets what came of it,
    /// there too. Nothing without the account.
    pub fn store<R>(
        &self,
        number: u64,
        work: impl FnOnce(&mut Store) -> R + Send + 'static,
        done: impl FnOnce(R) + Send + 'static,
    ) {
        if let Some(shelf) = self.shelf(number) {
            shelf.run(work, done);
        }
    }

    fn shelf(&self, number: u64) -> Option<&Shelf> {
        self.shelves.get(self.owners.get(&number)?)
    }

    /// Ends the connection first, then blocks the store, tells the server, and deletes the key
    /// and the data. Ask before this if anything isn't saved or sent.
    pub fn sign_out(&mut self, number: u64) -> Step {
        let owner = self.owners.remove(&number);
        let shelf = owner.and_then(|owner| self.shelves.remove(&owner));
        let mut revoke = None;
        let mut step = self.act(|accounts, now| {
            let mut out = accounts.sign_out(number, now);
            let ends = |one: &Do| matches!(one, Do::Send { ask, .. } if ask.path == path::SIGN_OUT);
            if shelf.is_some()
                && let Some(at) = out.iter().position(ends)
                && let Do::Send {
                    ticket,
                    origin,
                    token,
                    ask,
                } = out.remove(at)
            {
                revoke = Some(Revoke {
                    ticket,
                    origin,
                    token,
                    ask,
                });
            }
            out
        });
        step.browse = None;
        if let Some(shelf) = shelf {
            let (hands, tell) = (self.hands.clone(), self.tell.clone());
            shelf.sign_out(
                move || revoke.is_none_or(|revoke| hands.revoke(revoke)),
                move |cleared| tell(Happened::Cleared(cleared)),
            );
        }
        step
    }

    fn follow(&mut self, told: &Told) {
        match told {
            Told::Ready { .. } => {
                let all = self.accounts.all().iter();
                for number in all.map(|account| account.number).collect::<Vec<_>>() {
                    self.open(number);
                }
            }
            Told::SignedIn { number, .. } => self.open(*number),
            // The data stays if the server ended the session. That must not cost anyone a
            // draft, and it can only be read for a while without the server.
            Told::Left { number, .. } => {
                if let Some(owner) = self.owners.remove(number) {
                    self.shelves.remove(&owner);
                }
            }
            Told::News { number, news } => self.hear(*number, news),
            Told::Answer { .. } | Told::Unsaved | Told::Untold => {}
        }
    }

    fn open(&mut self, number: u64) {
        let Some(account) = self.accounts.account(number) else {
            return;
        };
        let kept = &account.kept;
        let Ok(owner) = Owner::new(kept.origin.as_str(), kept.user.as_str()) else {
            return;
        };
        // An older sign-in to it, which this one replaces.
        self.owners.retain(|_, other| *other != owner);
        self.owners.insert(number, owner.clone());
        if self.shelves.contains_key(&owner) {
            return;
        }
        let tell = self.tell.clone();
        let opened = move |how| tell(Happened::Opened { number, how });
        // Without a thread for it the account works, and keeps nothing.
        if let Ok(shelf) = Shelf::open(self.place.clone(), owner.clone(), opened) {
            self.shelves.insert(owner, shelf);
        }
    }

    /// What the store has to know of what a connection says, whatever is open.
    fn hear(&self, number: u64, news: &News) {
        let Some(shelf) = self.shelf(number) else {
            return;
        };
        match news {
            // The server takes this account, so what is stored can be read again.
            News::Welcome { .. } => shelf.run(Store::authorize, drop),
            // A stream that couldn't be purged stays hidden, and the store tries again.
            News::Closed { stream, .. } if stream == WORKSPACE => {
                let own = self
                    .owners
                    .get(&number)
                    .map(|it| format!("user:{}", it.id()));
                let purge = move |store: &mut Store| {
                    let own: BTreeSet<_> = own.iter().map(String::as_str).collect();
                    store.retain(&own)
                };
                shelf.run(purge, drop);
            }
            News::Closed { stream, .. } => {
                let stream = stream.clone();
                shelf.run(move |store| store.purge(&[stream.as_str()]), drop);
            }
            _ => {}
        }
    }
}

/// From the system's own source, which TLS uses too.
fn chance() -> Chance {
    fn fill(bytes: &mut [u8]) -> bool {
        let provider = rustls::crypto::ring::default_provider();
        provider.secure_random.fill(bytes).is_ok()
    }
    Chance {
        unit: || {
            let mut bytes = [0; 4];
            fill(&mut bytes);
            f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX)
        },
        bytes: || {
            let mut bytes = [0; 64];
            fill(&mut bytes).then_some(bytes)
        },
    }
}

/// Both clocks of this computer. The first goes on while it sleeps.
pub fn now() -> Now {
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Now {
        ticks: ticks(),
        unix: i64::try_from(unix.as_millis()).unwrap_or(i64::MAX),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn ticks() -> u64 {
    // On macOS this one goes on while the computer sleeps, and on Linux only the other does.
    #[cfg(target_os = "macos")]
    const CLOCK: rustix::time::ClockId = rustix::time::ClockId::Monotonic;
    #[cfg(target_os = "linux")]
    const CLOCK: rustix::time::ClockId = rustix::time::ClockId::Boottime;
    let time = rustix::time::clock_gettime(CLOCK);
    let millis = time.tv_sec * 1_000 + time.tv_nsec / 1_000_000;
    u64::try_from(millis).unwrap_or_default()
}

/// Windows counts the time asleep as well.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn ticks() -> u64 {
    use std::{sync::OnceLock, time::Instant};
    static START: OnceLock<Instant> = OnceLock::new();
    let since = START.get_or_init(Instant::now).elapsed();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}
