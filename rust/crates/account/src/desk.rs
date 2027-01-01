//! All of it together for an app on a computer: the accounts, the threads that work for them
//! and a store for each. The app draws, and opens pages in the browser.

use std::{
    any::Any,
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aulora_api::{
    Code, Failure,
    identity::{Device, path},
};
use aulora_api_client::Reply;
use aulora_storage::{Account as Owner, Error, KeyProvider, Persistence, SecretVault, Store};
use rustls::crypto::CryptoProvider;

use crate::{
    Accounts, Chance, Do, Event, Left, Notes, Now, Told,
    hands::{Hands, Source},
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

/// So many events of the network at once. A server that sends without an end would keep the app
/// busy for ever.
const AT_ONCE: usize = 32;

/// Longer than a request takes at most. After that the store goes without the server.
const REVOKE: Duration = Duration::from_secs(30);

/// Something came from another thread. Pass it to [`Desk::handle`], in order.
pub struct Happened(What);

enum What {
    Told(Source),
    Opened {
        number: u64,
        how: Result<Persistence, Error>,
    },
    /// What came of one sign-out.
    Cleared(bool),
    /// An earlier run couldn't end one, and this one can't either.
    Unfinished,
    /// The store is blocked, so now the server can be told, with the request of this ticket.
    Revoke(u64),
    /// A test plays the network.
    #[cfg(any(test, feature = "fixtures"))]
    Brought(Vec<Event>),
}

/// What went wrong with the data on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The earlier store of this account can't be opened. It stays as it is, and one in memory
    /// takes its place.
    Unopened { number: u64, error: Error },
    /// Someone signed out or deleted their account, and some of the data may still be here.
    Uncleared,
}

/// What the app has to do after a call.
#[derive(Debug, Default)]
pub struct Step {
    /// In order.
    pub told: Vec<Told>,
    /// Open this page. If no browser does, call [`Accounts::no_browser`].
    pub browse: Option<String>,
    pub trouble: Vec<Trouble>,
    /// Very much came at once, and there is more: it comes as another [`Happened`], after
    /// whatever else waits. Give the windows a moment before that.
    pub more: bool,
}

impl Step {
    fn trouble(trouble: Trouble) -> Self {
        Self {
            trouble: vec![trouble],
            ..Self::default()
        }
    }

    fn join(&mut self, next: Self) {
        self.told.extend(next.told);
        self.browse = next.browse.or(self.browse.take());
        self.trouble.extend(next.trouble);
        self.more |= next.more;
    }
}

/// An account whose person has agreed to leave, while the app looks whether that is enough.
#[derive(Default)]
struct Held {
    /// The connection that it had then, which can have some of its frames already. Those for a later
    /// one never get that far.
    socket: Option<u64>,
    /// What would have left since, in order.
    orders: Vec<Do>,
}

pub struct Desk<K> {
    accounts: Accounts,
    hands: Hands,
    place: Option<Arc<Place<K>>>,
    tell: Arc<dyn Fn(Happened) + Send + Sync>,
    /// By who it belongs to, since a new sign-in to the same account has another number.
    shelves: HashMap<Owner, Shelf>,
    owners: BTreeMap<u64, Owner>,
    /// Their stores are only in memory, so everything in them goes with the app.
    fleeting: HashSet<Owner>,
    /// Sessions that someone is signing out of, by the ticket of the request: that request,
    /// until it is sent, and the store that waits for the answer.
    revoking: BTreeMap<u64, (Option<Do>, mpsc::Sender<bool>)>,
    /// How many stores are on their way out, with the word to their servers before that.
    going: usize,
    /// See [`Desk::finish`]. They wait for those.
    waits: RefCell<Vec<Box<dyn Any>>>,
    /// What has to be on the disk before the sign-in is forgotten.
    notes: Notes,
    /// By the account. See [`Desk::hold`].
    held: BTreeMap<u64, Held>,
    /// See [`Desk::holds_keys`].
    #[cfg(any(test, feature = "fixtures"))]
    is_held: bool,
}

impl<K: KeyProvider + 'static> Desk<K> {
    /// `tell` hands what happens to the thread that this is in.
    pub fn new<V: SecretVault + 'static, T: Trust + 'static>(
        setup: Setup<K, V, T>,
        tell: impl Fn(Happened) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let tell: Arc<dyn Fn(Happened) + Send + Sync> = Arc::new(tell);
        let within = |name| setup.folder.as_ref().map(|folder| folder.join(name));
        let mark = within("signed-in");
        let left = within("signed-out").map(Left::new);
        let from = tell.clone();
        let notes = Notes::start()?;
        let hands = Hands::start(
            setup.version,
            setup.agent,
            setup.trust,
            Vault::new(setup.vault, mark).noting(left),
            notes.clone(),
            Arc::new(move |it| from(Happened(What::Told(it)))),
        )?;
        let (accounts, first) = Accounts::new(setup.device, chance());
        let keys = setup.keys;
        let place = setup.folder.map(|folder| Place::new(folder, keys));
        let place = place.map(Arc::new);
        if let Some(place) = place.clone() {
            let tell = tell.clone();
            // Without this thread, the next start tries again.
            let _ = thread::Builder::new().name("store".into()).spawn(move || {
                if !place.finish() {
                    tell(Happened(What::Unfinished));
                }
            });
        }
        let this = Self {
            accounts,
            hands,
            place,
            tell,
            shelves: HashMap::new(),
            owners: BTreeMap::new(),
            fleeting: HashSet::new(),
            revoking: BTreeMap::new(),
            going: 0,
            waits: RefCell::default(),
            notes,
            held: BTreeMap::new(),
            #[cfg(any(test, feature = "fixtures"))]
            is_held: false,
        };
        for one in first {
            this.hands.carry_out(one);
        }
        Ok(this)
    }

    /// For the tests of an app: no network and no key store, and stores in memory. The test
    /// takes the [`Self::orders`], and plays the server with [`Self::hear_of`].
    #[cfg(any(test, feature = "fixtures"))]
    pub fn played(tell: impl Fn(Happened) + Send + Sync + 'static) -> Self {
        let (accounts, first) = Accounts::new(Device::default(), chance());
        Self {
            accounts,
            hands: Hands::Played(first.into()),
            place: None,
            tell: Arc::new(tell),
            shelves: HashMap::new(),
            owners: BTreeMap::new(),
            fleeting: HashSet::new(),
            revoking: BTreeMap::new(),
            going: 0,
            waits: RefCell::default(),
            notes: Notes::at_once(),
            held: BTreeMap::new(),
            is_held: false,
        }
    }

    /// From here on the key store and the disk don't answer whoever leaves. The test does that.
    #[cfg(any(test, feature = "fixtures"))]
    pub fn holds_keys(&mut self) {
        self.is_held = true;
    }

    /// The same as if the computer's key store or disk had refused this store. All stores of a test
    /// are in memory, and an app counts that only then.
    #[cfg(any(test, feature = "fixtures"))]
    pub fn forgets(&mut self, number: u64) {
        self.fleeting.extend(self.owners.get(&number).cloned());
    }

    /// The network brings these, as fast as a server can send.
    #[cfg(any(test, feature = "fixtures"))]
    pub fn bring(&self, events: Vec<Event>) {
        (self.tell)(Happened(What::Brought(events)));
    }

    /// What would have been carried out since the last call.
    #[cfg(any(test, feature = "fixtures"))]
    pub fn orders(&self) -> Vec<Do> {
        match &self.hands {
            Hands::Played(orders) => orders.take(),
            Hands::Threads { .. } => vec![],
        }
    }

    pub fn accounts(&self) -> &Accounts {
        &self.accounts
    }

    /// Whether what this account's store has is there again after a restart. Otherwise ask before
    /// the app ends, if somebody has written anything.
    pub fn is_lasting(&self, number: u64) -> bool {
        let owner = self.owners.get(&number);
        owner
            .is_some_and(|owner| self.shelves.contains_key(owner) && !self.fleeting.contains(owner))
    }

    fn goes_with_the_app(&mut self, number: u64) {
        #[cfg(any(test, feature = "fixtures"))]
        if self.place.is_none() && matches!(self.hands, Hands::Played(_)) {
            // See `Self::forgets`.
            return;
        }
        self.fleeting.extend(self.owners.get(&number).cloned());
    }

    pub fn handle(&mut self, happened: Happened) -> Step {
        match happened.0 {
            What::Told(Source::KeyStore(event)) => self.hear_of(event),
            What::Told(Source::Network) => {
                let (events, more) = self.hands.events(AT_ONCE);
                self.hear_some(events, more.then_some(What::Told(Source::Network)))
            }
            #[cfg(any(test, feature = "fixtures"))]
            What::Brought(mut events) => {
                let rest = events.split_off(events.len().min(AT_ONCE));
                self.hear_some(events, (!rest.is_empty()).then_some(What::Brought(rest)))
            }
            What::Opened { number, how } => match how {
                Ok(Persistence::Durable) => Step::default(),
                Ok(Persistence::MemoryOnly { .. }) => {
                    self.goes_with_the_app(number);
                    Step::default()
                }
                Err(error) => {
                    self.goes_with_the_app(number);
                    Step::trouble(Trouble::Unopened { number, error })
                }
            },
            What::Cleared(is_done) => {
                self.going = self.going.saturating_sub(1);
                self.let_go();
                if is_done {
                    Step::default()
                } else {
                    Step::trouble(Trouble::Uncleared)
                }
            }
            What::Unfinished => Step::trouble(Trouble::Uncleared),
            What::Revoke(ticket) => {
                let waiting = self.revoking.get_mut(&ticket);
                if let Some(request) = waiting.and_then(|(request, _)| request.take()) {
                    self.hands.carry_out(request);
                }
                Step::default()
            }
        }
    }

    /// The `rest` goes behind everything else, such as signing out of the server that sends it.
    fn hear_some(&mut self, events: Vec<Event>, rest: Option<What>) -> Step {
        let mut step = Step {
            more: rest.is_some(),
            ..Step::default()
        };
        if let Some(rest) = rest {
            (self.tell)(Happened(rest));
        }
        for event in events {
            step.join(self.hear_of(event));
        }
        step
    }

    /// Only tests call it from outside.
    pub fn hear_of(&mut self, event: Event) -> Step {
        if let Event::Replied { ticket, reply, .. } = &event
            && let Some((_, store)) = self.revoking.remove(ticket)
        {
            // It may have waited long enough already.
            let _ = store.send(reply.as_ref().is_some_and(is_over));
        }
        self.act(|accounts, now| accounts.handle(event, now))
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
            ..Step::default()
        };
        // First, so that a store is there before its connection says anything.
        for told in &step.told {
            self.follow(told);
        }
        #[cfg(any(test, feature = "fixtures"))]
        let mut played = vec![];
        for one in out {
            #[cfg(any(test, feature = "fixtures"))]
            if !self.is_held {
                played.extend(self.hands.plays(&one));
            }
            match (self.holder(&one), one) {
                (_, Do::Browse(page)) => step.browse = Some(page),
                (Some(number), one) => self.held.entry(number).or_default().orders.push(one),
                (None, one) => self.hands.carry_out(one),
            }
        }
        #[cfg(any(test, feature = "fixtures"))]
        for event in played {
            step.join(self.hear_of(event));
        }
        for number in self.accounts.parted() {
            step.join(self.part(number));
        }
        let accounts = &self.accounts;
        self.held
            .retain(|number, _| accounts.account(*number).is_some());
        self.let_go();
        (result, step)
    }

    /// The account that is on hold, if this would carry something of it to its server.
    fn holder(&self, one: &Do) -> Option<u64> {
        let held = self.held.keys();
        let mut held = held.filter_map(|number| self.accounts.account(*number));
        let own = held.find(|account| match one {
            Do::Frame { socket, .. } => account.has_socket(*socket),
            Do::Send { token, .. } => token.as_ref() == Some(&account.kept.token),
            Do::Put { token, .. } => *token == account.kept.token,
            _ => false,
        });
        own.map(|account| account.number)
    }

    /// Somebody has agreed that this account goes from here. From now on nothing leaves for it,
    /// whoever wants to send it and whenever that was begun, also what waits in its connection, while
    /// the app looks whether they have agreed to all that is lost. Let nobody write anything there
    /// either, so that one look is enough. Nobody takes its place meanwhile: see [`Accounts::hold`].
    /// Then [`Desk::sign_out`] drops what has gathered, or [`Desk::release`] goes on with it.
    pub fn hold(&mut self, number: u64) {
        let Some(account) = self.accounts.account(number) else {
            return;
        };
        if self.held.contains_key(&number) {
            return;
        }
        let socket = account.socket();
        if let Some(socket) = socket {
            self.hands.hold(socket);
        }
        self.accounts.hold(number);
        let orders = vec![];
        self.held.insert(number, Held { socket, orders });
    }

    pub fn is_held(&self, number: u64) -> bool {
        self.held.contains_key(&number)
    }

    /// The account stays after all, and nothing is missing. Whoever has signed in to it again since
    /// takes its place now.
    pub fn release(&mut self, number: u64) -> Step {
        let held = self.held.remove(&number).unwrap_or_default();
        if let Some(socket) = held.socket {
            self.hands.release(socket);
        }
        for one in held.orders {
            self.hands.carry_out(one);
        }
        self.act(|accounts, now| accounts.release(number, now))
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

    /// Drops every clone of `guard` once all is done that was asked for until now: what the stores
    /// write, what the key store keeps or forgets, and every sign-out. Each of them can take a
    /// while, and a sign-out as long as a server that doesn't answer. Wait for it before the app
    /// ends. If it ends without that, the next start does the rest, except for telling the server.
    pub fn finish(&self, guard: impl Clone + Send + 'static) {
        for shelf in self.shelves.values() {
            let guard = guard.clone();
            shelf.run(|_| (), move |()| drop(guard));
        }
        self.hands.finish(guard.clone());
        if self.is_leaving() {
            self.waits.borrow_mut().push(Box::new(guard));
        }
    }

    /// Whether somebody is still being signed out: their data goes, the server hears of it, and the
    /// next start must not sign them in again.
    pub fn is_leaving(&self) -> bool {
        self.going > 0 || self.accounts.is_leaving()
    }

    /// Whoever waits for [`Self::finish`] goes on once nobody is leaving any more.
    fn let_go(&mut self) {
        if !self.is_leaving() {
            self.waits.get_mut().clear();
        }
    }

    fn shelf(&self, number: u64) -> Option<&Shelf> {
        self.shelves.get(self.owners.get(&number)?)
    }

    /// Forgets the sign-in first. The account [is leaving](crate::Account::is_leaving) until the disk
    /// has that, and only then goes. Ask before this if anything isn't saved or sent.
    pub fn sign_out(&mut self, number: u64) -> Step {
        // Its connection stays on hold until it is closed, which is right after this.
        self.held.remove(&number);
        if let Some(owner) = self.owners.get(&number) {
            // Before the sign-in is forgotten, because nobody looks for the store after that.
            drop(self.mark(owner));
        }
        self.act(|accounts, now| accounts.leave(number, now))
    }

    /// Blocks the store, tells the server, and deletes the key and the data.
    fn part(&mut self, number: u64) -> Step {
        let owner = self.owners.remove(&number);
        let shelf = owner.and_then(|owner| self.shelves.remove(&owner));
        // Before the account goes, or whoever waits for the end is let go in between.
        self.going += usize::from(shelf.is_some());
        let ends = |one: &Do| matches!(one, Do::Send { ask, .. } if ask.path == path::SIGN_OUT);
        let mut revoke = None;
        let step = self.act(|accounts, now| {
            let mut out = accounts.sign_out(number, now);
            let at = out.iter().position(ends);
            if let Some(at) = at.filter(|_| shelf.is_some()) {
                revoke = Some(out.remove(at));
            }
            out
        });
        let Some(shelf) = shelf else { return step };
        let ticket = match &revoke {
            Some(Do::Send { ticket, .. }) => Some(*ticket),
            _ => None,
        };
        let (answers, answer) = mpsc::channel();
        self.revoking
            .extend(ticket.map(|ticket| (ticket, (revoke, answers))));
        let (ask, tell) = (self.tell.clone(), self.tell.clone());
        shelf.sign_out(
            move || {
                let Some(ticket) = ticket else { return true };
                // The network is the other thread's, and so is the request.
                ask(Happened(What::Revoke(ticket)));
                answer.recv_timeout(REVOKE).unwrap_or(false)
            },
            move |cleared| tell(Happened(What::Cleared(cleared))),
        );
        step
    }

    /// Whoever waits for this hears nothing but the end of it.
    fn mark(&self, owner: &Owner) -> mpsc::Receiver<()> {
        let (done, marked) = mpsc::channel();
        if let Some(place) = self.place.clone() {
            let owner = owner.clone();
            self.notes.run(move || {
                place.mark(&owner);
                drop(done);
            });
        }
        marked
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
            // After `Self::sign_out` neither is here any more.
            Told::Left { number, .. } => {
                let owner = self.owners.remove(number);
                let marked = owner.as_ref().map(|owner| self.mark(owner));
                let shelf = owner.and_then(|owner| self.shelves.remove(&owner));
                if let Some(shelf) = shelf {
                    let tell = self.tell.clone();
                    let done = move |cleared| tell(Happened(What::Cleared(cleared)));
                    self.going += 1;
                    let ends = move || {
                        // The session is over already. A mark that came after the end would be there
                        // for the next sign-in.
                        let _ = marked.map(|marked| marked.recv());
                        true
                    };
                    shelf.sign_out(ends, done);
                }
            }
            // This is only about which stores are open. The app gets all of these in
            // `Step::told`, and `aulora-conversation` tells the store what it has to know.
            // The store of an account that lapsed stays open for the next sign-in, or to be
            // deleted. It can only be read for a while without the server.
            Told::Lapsed { .. }
            | Told::News { .. }
            | Told::Answer { .. }
            | Told::Fetched { .. }
            | Told::Returned { .. }
            | Told::Version { .. }
            | Told::Unsaved
            | Told::Untold
            | Told::Undeleted { .. } => {}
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
        // The one before it can have been in memory only. This one says itself how it is.
        self.fleeting.remove(&owner);
        let tell = self.tell.clone();
        let opened = move |how| tell(Happened(What::Opened { number, how }));
        // Without a thread for it the account works, and keeps nothing.
        if let Ok(shelf) = Shelf::open(self.place.clone(), owner.clone(), opened) {
            self.shelves.insert(owner, shelf);
        }
    }
}

/// Whether this answer to signing out means that the session is gone, also if it was before.
fn is_over(reply: &Reply) -> bool {
    let unknown = |failure: Failure| failure.code == Code::SignInRequired;
    reply.status == 200 || serde_json::from_str(&reply.body).is_ok_and(unknown)
}

/// From the system's own source, which TLS uses too.
fn chance() -> Chance {
    fn fill(bytes: &mut [u8]) -> bool {
        let tls = rustls::ClientConfig::builder();
        tls.crypto_provider().secure_random.fill(bytes).is_ok()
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

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use aulora_api::{Config, Id, Server, SessionOver, identity::DeleteAccount};
    use aulora_api_client::{Gate, News, Origin, Secret};
    use aulora_storage::{KeyError, SqliteBackend, VaultKeys};
    use serde_json::json;
    use zeroize::Zeroizing;

    use super::*;
    use crate::{
        Act, Departed, Gone, Kept, Saved, Timer,
        thread::tests::{LARGE, Nobody, slow_server},
    };

    #[test]
    fn a_session_that_the_server_no_longer_knows_is_over() {
        let reply = |status, body: &str| Reply {
            status,
            body: body.to_owned(),
        };
        assert!(is_over(&reply(200, "null")));
        let failure = Failure {
            code: Code::SignInRequired,
            message: String::new(),
            retry_after_ms: None,
        };
        let failure = serde_json::to_string(&failure).unwrap();
        assert!(is_over(&reply(401, &failure)));
        assert!(!is_over(&reply(502, "<html>")));
    }

    static KEYS: Mutex<BTreeMap<String, Vec<u8>>> = Mutex::new(BTreeMap::new());

    /// A key store that only this process has.
    struct Plain;
    impl SecretVault for Plain {
        fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
            Ok(KEYS.lock().unwrap().get(name).cloned().map(Zeroizing::new))
        }
        fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
            let mut keys = KEYS.lock().unwrap();
            keys.insert(name.to_owned(), secret.to_vec());
            Ok(())
        }
        fn delete(&self, name: &str) -> Result<(), KeyError> {
            KEYS.lock().unwrap().remove(name);
            Ok(())
        }
    }

    type Played = Desk<VaultKeys<Plain>>;

    fn kept(user: &str, session: &str) -> Kept {
        Kept {
            origin: Origin::parse("https://chat.example.org").unwrap(),
            user: Id::new(user).unwrap(),
            session: Id::new(session).unwrap(),
            token: Secret::new("t0ken"),
            deleting: false,
            lapsed: None,
        }
    }

    /// This person's app, connected, with its store on the disk.
    fn online(user: &str) -> (Played, mpsc::Receiver<Happened>, u64, u64) {
        let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let folder = target.join(format!("desk-{}", std::process::id()));
        let (sender, happened) = mpsc::channel();
        let (accounts, first) = Accounts::new(Device::default(), chance());
        let mut desk = Played {
            accounts,
            hands: Hands::Played(first.into()),
            place: Some(Arc::new(Place::new(folder, || VaultKeys(Plain)))),
            tell: Arc::new(move |it| drop(sender.send(it))),
            shelves: HashMap::new(),
            owners: BTreeMap::new(),
            fleeting: HashSet::new(),
            revoking: BTreeMap::new(),
            going: 0,
            waits: RefCell::default(),
            notes: Notes::at_once(),
            held: BTreeMap::new(),
            is_held: false,
        };
        let saved = Saved {
            accounts: vec![kept(user, "s1")],
            visit: None,
        };
        desk.hear_of(Event::Recalled(Ok(saved)));
        let number = desk.accounts().all()[0].number;
        let opens = |one: &Do| match one {
            Do::Open { socket, .. } => Some(*socket),
            _ => None,
        };
        let socket = desk.orders().iter().find_map(opens).unwrap();
        let frame = Server::Welcome {
            epoch: 1_800_000_000_000,
            user: Id::new(user).unwrap(),
            session: Id::new("s1").unwrap(),
        };
        desk.hear_of(Event::Received { socket, frame });
        (desk, happened, number, socket)
    }

    const SOON: Duration = Duration::from_secs(20);

    fn draft(desk: &Played, number: u64) -> String {
        let (sender, found) = mpsc::channel();
        let read = |store: &mut Store| {
            store.authorize().unwrap();
            store.draft("chat:general", "").unwrap().text
        };
        desk.store(number, read, move |text| sender.send(text).unwrap());
        found.recv_timeout(SOON).unwrap()
    }

    /// Somebody has to be asked before that goes.
    #[test]
    fn a_store_that_the_system_refused_goes_with_the_app() {
        let (mut desk, _happened, number, _) = online("finn");
        assert!(desk.is_lasting(number));
        let how = Ok(Persistence::MemoryOnly {
            reason: "the key store is closed".into(),
            waiting: false,
        });
        desk.handle(Happened(What::Opened { number, how }));
        assert!(!desk.is_lasting(number));

        // The same person signs in again once the key store is open. This store is another one.
        desk.sign_out(number);
        assert!(!desk.is_lasting(number));
        let kept = kept("finn", "s2");
        let saved = Saved {
            accounts: vec![kept],
            visit: None,
        };
        desk.hear_of(Event::Recalled(Ok(saved)));
        let again = desk.accounts().all()[0].number;
        let how = Ok(Persistence::Durable);
        desk.handle(Happened(What::Opened { number: again, how }));
        assert!(desk.is_lasting(again));
    }

    #[test]
    fn a_deleted_account_leaves_nothing_on_the_disk() {
        for (user, ends) in [
            ("ava", Some(Gone::Deleted)),
            ("ben", Some(Gone::PerhapsDeleted)),
            ("cleo", Some(Gone::ByServer)),
            ("dina", None),
        ] {
            let (mut desk, happened, number, socket) = online(user);
            let write = |store: &mut Store| {
                store.authorize().unwrap();
                let _ = store.save_draft("chat:general", "", 0, "half a thought");
            };
            desk.store(number, write, |()| {});
            assert_eq!(draft(&desk, number), "half a thought");
            let owner = Owner::new("https://chat.example.org", user).unwrap();
            let has_key = || KEYS.lock().unwrap().contains_key(&owner.storage_name());
            assert!(has_key());
            let delete = |accounts: &mut Accounts, now: Now| {
                accounts.change(number, &DeleteAccount {}, now).unwrap()
            };
            let frame = match ends {
                Some(Gone::Deleted) => {
                    let (op, _) = desk.ask(delete);
                    let output = serde_json::Value::Null;
                    Server::Done { op, output }
                }
                Some(Gone::PerhapsDeleted) => {
                    desk.ask(delete);
                    Server::SignInRequired { reason: None }
                }
                Some(_) => Server::SignInRequired {
                    reason: Some(SessionOver::Ended),
                },
                None => Server::SignInRequired {
                    reason: Some(SessionOver::PasswordChanged),
                },
            };
            let step = desk.hear_of(Event::Received { socket, frame });
            let is_told = |one: &Told| match one {
                Told::Left { why, .. } => Some(*why) == ends,
                Told::Lapsed { .. } => ends.is_none(),
                _ => false,
            };
            assert!(step.told.iter().any(is_told), "{:?}", step.told);
            if ends.is_some() {
                let cleared = loop {
                    if let Happened(What::Cleared(done)) = happened.recv_timeout(SOON).unwrap() {
                        break done;
                    }
                };
                assert!(cleared && !has_key(), "{user}");
            } else {
                assert!(has_key(), "a new password costs nobody a draft");
                // One process has one store of an account at a time.
                drop(desk);
            }
            // Whoever signs in again finds what is left.
            let (again, _happened, number, _) = online(user);
            let found = if ends.is_some() { "" } else { "half a thought" };
            assert_eq!(draft(&again, number), found, "{user}");
        }
    }

    /// The app can end at any moment, also right after someone signed out.
    #[test]
    fn an_app_that_ends_while_someone_signs_out_finishes_it_at_the_next_start() {
        let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let first = target.join(format!("desk-{}", std::process::id()));
        let next = target.join(format!("desk-next-{}", std::process::id()));
        let owner = |user| Owner::new("https://chat.example.org", user).unwrap();
        let names = ["dora", "emil"].map(|user| owner(user).storage_name());
        let (mut desk, _happened, number, _) = online("dora");
        let (other, _also, others, _) = online("emil");
        for (desk, number) in [(&desk, number), (&other, others)] {
            let write = |store: &mut Store| {
                store.authorize().unwrap();
                let _ = store.save_draft("chat:general", "", 0, "half a thought");
            };
            desk.store(number, write, |()| {});
            assert_eq!(draft(desk, number), "half a thought");
        }

        // The store has something else to do for as long as this waits.
        let (told, tells) = mpsc::channel();
        let (go_on, waits) = mpsc::channel::<()>();
        let slow = move |_: &mut Store| {
            told.send(()).unwrap();
            let _ = waits.recv_timeout(SOON);
        };
        desk.store(number, slow, |()| {});
        tells.recv_timeout(SOON).unwrap();
        desk.sign_out(number);

        // This is what the disk has if the app ends now.
        for name in &names {
            std::fs::create_dir_all(next.join(name)).unwrap();
            for file in std::fs::read_dir(first.join(name)).unwrap() {
                let file = file.unwrap();
                // Nobody has the next one open, and some systems don't let others read it.
                if file.file_name() != "lock" {
                    let to = next.join(name).join(file.file_name());
                    std::fs::copy(file.path(), to).unwrap();
                }
            }
        }
        let has_key = |name: &String| KEYS.lock().unwrap().contains_key(name);
        assert!(names.iter().all(has_key), "nothing is cleared yet");
        assert_eq!(SqliteBackend::marked(&next), names[..1]);

        // The next run knows nobody of that name.
        assert!(Place::new(next.clone(), || VaultKeys(Plain)).finish());
        let there = std::fs::read_dir(next.join(&names[0])).unwrap().flatten();
        let left: Vec<_> = there.map(|file| file.file_name()).collect();
        assert_eq!(left, ["lock"]);
        assert!(!has_key(&names[0]));
        assert!(SqliteBackend::holds(&next, &names[1]) && has_key(&names[1]));

        drop(go_on);
        drop((desk, other));
        let _ = std::fs::remove_dir_all(&next);
    }

    #[test]
    fn removing_an_account_that_lapsed_deletes_its_store() {
        let (mut desk, happened, number, socket) = online("finn");
        let reason = Some(SessionOver::RanOut);
        let frame = Server::SignInRequired { reason };
        desk.hear_of(Event::Received { socket, frame });
        let owner = Owner::new("https://chat.example.org", "finn").unwrap();
        let has_key = || KEYS.lock().unwrap().contains_key(&owner.storage_name());
        assert_eq!(draft(&desk, number), "");
        assert!(has_key());
        desk.orders();
        desk.sign_out(number);
        let cleared = loop {
            if let Happened(What::Cleared(done)) = happened.recv_timeout(SOON).unwrap() {
                break done;
            }
        };
        assert!(cleared && !has_key());
        // Nobody asks a server to end a session that is over.
        let asks = |one: &Do| matches!(one, Do::Send { .. });
        assert!(!desk.orders().iter().any(asks));
    }

    #[test]
    fn the_end_waits_for_a_sign_out_and_the_word_to_the_server() {
        for (user, is_slow) in [("gina", false), ("ida", true)] {
            let (mut desk, happened, number, _) = online(user);
            desk.orders();
            if is_slow {
                desk.holds_keys();
            }
            desk.sign_out(number);
            let (guard, done) = mpsc::channel::<()>();
            desk.finish(guard);
            if is_slow {
                // The store has let go of its guard, so only the sign-out still has one.
                let (sender, idle) = mpsc::channel();
                desk.store(number, |_| (), move |()| sender.send(()).unwrap());
                idle.recv_timeout(SOON).unwrap();
                let keeps = |one: Do| match one {
                    Do::Keep { ticket, .. } => Some(ticket),
                    _ => None,
                };
                let ticket = desk.orders().into_iter().find_map(keeps).unwrap();
                // The key store answers only now, while somebody waits for the end already.
                desk.hear_of(Event::Saved {
                    ticket,
                    kept: true,
                    gone: Departed::Gone,
                });
                assert!(desk.accounts().all().is_empty() && desk.is_leaving());
            }
            let mut told = false;
            while desk.is_leaving() {
                assert_eq!(done.try_recv(), Err(mpsc::TryRecvError::Empty), "{user}");
                desk.handle(happened.recv_timeout(SOON).unwrap());
                for order in desk.orders() {
                    if let Do::Send { ticket, .. } = order {
                        told = true;
                        let reply = Some(Reply {
                            status: 200,
                            body: "{}".into(),
                        });
                        let refused = None;
                        desk.hear_of(Event::Replied {
                            ticket,
                            reply,
                            refused,
                        });
                    }
                }
            }
            assert!(told, "{user}");
            let ended = done.recv_timeout(SOON);
            assert_eq!(ended, Err(mpsc::RecvTimeoutError::Disconnected), "{user}");
        }
    }

    /// The disk takes a while, or the app ends right after somebody has signed out.
    #[test]
    fn nobody_seems_to_have_left_before_the_next_start_knows_it() {
        let (mut desk, happened, number, _) = online("hana");
        desk.orders();
        desk.holds_keys();
        let step = desk.sign_out(number);
        let is_link = |one: &Told| {
            matches!(
                one,
                Told::News {
                    news: News::Link(_),
                    ..
                }
            )
        };
        assert!(step.told.iter().all(is_link), "{:?}", step.told);
        let is_leaving = |desk: &Played| {
            let account = desk.accounts().account(number);
            account.is_some_and(|account| account.is_leaving())
        };
        assert!(is_leaving(&desk) && desk.is_leaving());
        // A second click changes nothing, and nobody tells the server yet. Only the connection is
        // over at once.
        desk.sign_out(number);
        let keeps = |desk: &Played| {
            let mut all = desk.orders().into_iter().filter_map(|one| match one {
                Do::Keep {
                    ticket,
                    saved,
                    gone,
                } => Some((ticket, saved.accounts.len(), gone)),
                Do::Close { .. } => None,
                other => panic!("{other:?}"),
            });
            let one = all.next();
            assert!(all.next().is_none());
            one.unwrap()
        };
        let (ticket, stay, gone) = keeps(&desk);
        assert_eq!((stay, &gone[..]), (0, &[Id::new("s1").unwrap()][..]));
        let came = |ticket, gone| Event::Saved {
            ticket,
            kept: true,
            gone,
        };
        // Neither the mark nor the deletion has worked, so it goes on.
        let step = desk.hear_of(came(ticket, Departed::Unsure));
        assert_eq!(step.told, [Told::Undeleted { noted: false }]);
        assert!(is_leaving(&desk));
        desk.orders();
        desk.hear_of(Event::Woke(Timer::Leave));
        let (ticket, _, gone) = keeps(&desk);
        assert_eq!(gone.len(), 1);
        let step = desk.hear_of(came(ticket, Departed::Noted));
        let has_left = |one: &Told| {
            matches!(
                one,
                Told::Left {
                    why: Gone::SignedOut,
                    ..
                }
            )
        };
        assert!(step.told.iter().any(has_left));
        assert!(desk.accounts().all().is_empty() && desk.is_leaving());
        // And now the server hears of it.
        while !matches!(happened.recv_timeout(SOON).unwrap().0, What::Revoke(_)) {}
    }

    /// The app looks whether they have agreed to all that is lost, and work goes on meanwhile.
    #[test]
    fn nothing_leaves_for_whoever_has_agreed_to_go() {
        let (mut desk, _happened, number, _) = online("lea");
        let ends = |desk: &mut Played, session: &str| {
            let session = Id::new(session).unwrap();
            desk.act(|accounts, now| accounts.end_session(number, session, now));
            desk.act(|accounts, _| accounts.ask_sessions(number));
        };
        let left = |desk: &Played| {
            let all = desk.orders().into_iter();
            let all = all.filter_map(|one| match one {
                Do::Frame { text, .. } => Some(text),
                Do::Send { ask, .. } => Some(ask.path),
                _ => None,
            });
            all.collect::<Vec<_>>()
        };
        desk.orders();
        desk.hold(number);
        ends(&mut desk, "s8");
        assert!(left(&desk).is_empty());
        // They have written something else, and stay for now. Nothing is missing.
        desk.release(number);
        let all = left(&desk);
        assert!(all[0].contains("s8") && all.len() == 2, "{all:?}");
        ends(&mut desk, "s9");
        assert_eq!(left(&desk).len(), 2);

        desk.hold(number);
        ends(&mut desk, "s10");
        desk.sign_out(number);
        // Only that the session is over, once the store is blocked.
        let all = left(&desk);
        assert!(!all.iter().any(|one| one.contains("s10")), "{all:?}");
        assert!(!desk.is_held(number));
    }

    /// Answers the last request of the desk like this.
    fn answers(desk: &mut Played, body: serde_json::Value) {
        let sent = |one| match one {
            Do::Send { ticket, .. } => Some(ticket),
            _ => None,
        };
        let ticket = desk.orders().into_iter().filter_map(sent).next_back();
        let reply = Some(Reply {
            status: 200,
            body: body.to_string(),
        });
        desk.hear_of(Event::Replied {
            ticket: ticket.expect("a request"),
            reply,
            refused: None,
        });
    }

    /// Somebody signs in to the server once more, up to the answer that brings the session.
    fn signs_in(desk: &mut Played, user: &str) {
        desk.act(|accounts, _| accounts.begin());
        let address = Act::Address("chat.example.org");
        desk.act(|accounts, now| accounts.act(address, now));
        let checks = desk.orders().into_iter().find_map(|one| match one {
            Do::Check { ticket, .. } => Some(ticket),
            _ => None,
        });
        let config = Config {
            api_version: 2,
            version: "2.0.0".into(),
            min_client_version: "2.0.0".into(),
            recommended_client_version: None,
            capabilities: vec![],
        };
        desk.hear_of(Event::Checked {
            ticket: checks.unwrap(),
            gate: Gate::Open(Box::new(config)),
            refused: None,
        });
        answers(desk, json!({"claimed": true, "complete": true}));
        let methods = json!({"local": true, "register": false, "minPasswordLength": 12,
            "providers": []});
        answers(desk, methods);
        let act = Act::Password {
            email: &format!("{user}@example.org"),
            password: "not a real one",
        };
        desk.act(|accounts, now| accounts.act(act, now));
    }

    /// The server takes its time with a new sign-in, and its answer comes after the yes to leaving, while
    /// the app still looks what that costs.
    #[test]
    fn whoever_signs_in_again_during_the_last_look_waits_for_what_comes_of_it() {
        for (user, stays) in [("mona", true), ("nils", false)] {
            let (mut desk, _happened, number, socket) = online(user);
            let write = |store: &mut Store| {
                store.authorize().unwrap();
                let _ = store.save_draft("chat:general", "", 0, "the old one");
            };
            desk.store(number, write, |()| {});
            assert_eq!(draft(&desk, number), "the old one");
            let frame = Server::SignInRequired {
                reason: Some(SessionOver::PasswordChanged),
            };
            desk.hear_of(Event::Received { socket, frame });
            signs_in(&mut desk, user);
            desk.hold(number);
            let session = json!({"type": "session", "user": user, "session": "s2", "token": "new"});
            answers(&mut desk, session);
            let numbers = |desk: &Played| {
                let all = desk.accounts().all().iter();
                all.map(|account| account.number).collect::<Vec<_>>()
            };
            assert_eq!(numbers(&desk), [number], "{user}");
            assert!(desk.is_held(number));
            // Nothing begins with the new session, and nobody ends it either.
            let goes = |one: &Do| matches!(one, Do::Open { .. } | Do::Send { .. });
            assert!(!desk.orders().iter().any(goes), "{user}");

            let step = match stays {
                true => desk.release(number),
                false => desk.sign_out(number),
            };
            let all = numbers(&desk);
            assert!(all.len() == 1 && all[0] != number, "{user}: {all:?}");
            let left = |one: &Told| matches!(one, Told::Left { number: own, .. } if *own == number);
            let comes =
                |one: &Told| matches!(one, Told::SignedIn { number, .. } if *number == all[0]);
            let left = step.told.iter().position(left);
            let comes = step.told.iter().position(comes);
            assert!(
                comes.is_some() && left.is_some() != stays,
                "{:?}",
                step.told
            );
            assert!(left < comes);
            assert!(!desk.is_held(number) && !desk.is_held(all[0]));
            // Only whoever stays finds what they wrote.
            let kept = if stays { "the old one" } else { "" };
            assert_eq!(draft(&desk, all[0]), kept, "{user}");
        }
    }

    /// A change waits in the connection itself, behind a large one, when somebody agrees to leave.
    #[test]
    fn a_hold_reaches_what_the_connection_has_already() {
        for stays in [true, false] {
            let welcome = Server::Welcome {
                epoch: 1_800_000_000_000,
                user: Id::new("olga").unwrap(),
                session: Id::new("s1").unwrap(),
            };
            let (origin, go, heard) = slow_server(vec![welcome]);
            let (sender, happened) = mpsc::channel();
            let tell: Arc<dyn Fn(Happened) + Send + Sync> =
                Arc::new(move |it| drop(sender.send(it)));
            let (from, notes) = (tell.clone(), Notes::at_once());
            let (accounts, _) = Accounts::new(Device::default(), chance());
            let hands = Hands::start(
                "2.0.0",
                "test".into(),
                |_| Nobody,
                Vault::new(Plain, None),
                notes.clone(),
                Arc::new(move |it| from(Happened(What::Told(it)))),
            );
            let mut desk = Played {
                accounts,
                hands: hands.unwrap(),
                place: None,
                tell,
                shelves: HashMap::new(),
                owners: BTreeMap::new(),
                fleeting: HashSet::new(),
                revoking: BTreeMap::new(),
                going: 0,
                waits: RefCell::default(),
                notes,
                held: BTreeMap::new(),
                is_held: false,
            };
            let kept = Kept {
                origin,
                ..kept("olga", "s1")
            };
            let saved = Saved {
                accounts: vec![kept],
                visit: None,
            };
            desk.hear_of(Event::Recalled(Ok(saved)));
            let number = desk.accounts().all()[0].number;
            while !desk.accounts().all()[0].is_online() {
                desk.handle(happened.recv_timeout(SOON).unwrap());
            }
            let socket = desk.accounts().all()[0].socket().unwrap();
            for _ in 0..2 {
                let text = "x".repeat(LARGE);
                desk.hands.carry_out(Do::Frame { socket, text });
            }
            let late = Id::new("s8").unwrap();
            desk.act(|accounts, now| accounts.end_session(number, late, now));
            thread::sleep(Duration::from_millis(300));
            desk.hold(number);
            go.send(()).unwrap();
            let large = LARGE.to_string();
            while heard.recv_timeout(SOON).unwrap() != large {}
            // Windows can already have handed the second large frame to the socket before the hold.
            let mut waits = heard.recv_timeout(Duration::from_millis(500));
            if waits.as_ref() == Ok(&large) {
                waits = heard.recv_timeout(Duration::from_millis(500));
            }
            assert_eq!(waits, Err(mpsc::RecvTimeoutError::Timeout));
            if stays {
                desk.release(number);
                while !heard.recv_timeout(SOON).unwrap().contains("s8") {}
            } else {
                desk.sign_out(number);
                let rest: Vec<_> = heard.iter().collect();
                assert!(!rest.iter().any(|one| one.contains("s8")), "{rest:?}");
            }
        }
    }

    /// The key store takes its time to forget them, and they sign in again in another window.
    #[test]
    fn whoever_comes_back_while_they_leave_gets_a_store_that_stays() {
        let (mut desk, _happened, number, _) = online("kim");
        let write = |store: &mut Store, text: &str| {
            store.authorize().unwrap();
            let _ = store.save_draft("chat:general", "", 0, text);
        };
        desk.store(number, move |store| write(store, "the old one"), |()| {});
        assert_eq!(draft(&desk, number), "the old one");
        desk.holds_keys();
        desk.sign_out(number);
        assert!(desk.accounts().account(number).unwrap().is_leaving());

        signs_in(&mut desk, "kim");
        let session = json!({"type": "session", "user": "kim", "session": "s2", "token": "new"});
        answers(&mut desk, session);

        let [account] = desk.accounts().all() else {
            panic!("one of them is still there")
        };
        assert!(!account.is_leaving() && account.number != number);
        let again = account.number;
        assert_eq!(draft(&desk, again), "", "they had agreed to lose it");
        desk.store(again, move |store| write(store, "the new one"), |()| {});
        assert_eq!(draft(&desk, again), "the new one");
        // The next start deletes every store with a mark.
        let owner = Owner::new("https://chat.example.org", "kim").unwrap();
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let folder = folder.join(format!("desk-{}", std::process::id()));
        assert!(!SqliteBackend::marked(&folder).contains(&owner.storage_name()));
    }

    #[test]
    fn both_clocks_go_on() {
        let first = now();
        std::thread::sleep(Duration::from_millis(20));
        let second = now();
        assert!(second.ticks >= first.ticks + 15);
        assert!(first.unix > 1_700_000_000_000);
        let chance = chance();
        assert_ne!((chance.bytes)().unwrap(), (chance.bytes)().unwrap());
        assert!((0. ..=1.).contains(&(chance.unit)()));
    }
}
