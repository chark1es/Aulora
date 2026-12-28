//! The stores of every account, each in a thread of its own. Saving, reading and searching
//! wait for the disk and sometimes for the key store, so none of that happens on the main
//! thread: [`Stores::carry_out`] only passes work on, and [`Stores::events`] takes what is
//! done.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc::{Receiver, Sender, channel},
    },
};

use aulora_account::shelf::{Place, Shelf};
use aulora_api::Id;
use aulora_connections::Cabinet;
use aulora_conversation::{Back, Drawer, Job};
use aulora_storage::{Account as Owner, KeyProvider, Store};

use crate::{
    Errand,
    arriving::{Look, Looked},
    drive, keeping, setting,
};

/// Something came from a store. Hand it to [`Client::stored`](crate::Client::stored).
#[derive(Debug, PartialEq)]
pub enum Stored {
    Back {
        account: u64,
        backs: Backs,
    },
    /// What this phone remembered of an account's notices.
    Remembered(aulora_client_notices::Back),
    /// The earlier store of this account can't be opened. It stays as it is, and one in
    /// memory takes its place.
    Unopened(u64),
    /// Someone signed out, and some of the data may still be here.
    Uncleared,
}

/// Something to do in an account's store, by who wants it.
#[derive(Debug, PartialEq)]
pub enum Work {
    Chat(Job),
    Boards(Box<aulora_boards::Job>),
    /// Comes back after everything that was given for boards before it.
    BoardsRest,
    Notes(aulora_notebook::Job),
    Arriving(Look),
    Settings(Box<setting::Job>),
    Drive(drive::Job),
    /// For any part that keeps only words.
    Words(keeping::Job),
    /// For what `aulora-connections` keeps of this person.
    Services {
        me: Id,
        job: aulora_connections::Job,
    },
}

impl Work {
    /// The answer if there is no store that could do it.
    fn lost(&self) -> Option<Backs> {
        match self {
            Self::Drive(job) => Some(Backs::Drive(job.lost())),
            _ => None,
        }
    }
}

/// What came of it.
#[derive(Debug, PartialEq)]
pub enum Backs {
    Chat(Vec<Back>),
    Boards(Option<Box<aulora_boards::Back>>),
    BoardsRest,
    Notes(Vec<aulora_notebook::Back>),
    Arriving(Looked),
    Settings(Option<Box<setting::Back>>),
    Drive(Option<drive::Back>),
    Words(Option<keeping::Back>),
    Services(aulora_connections::Back),
}

impl Backs {
    /// Nobody waits for it.
    fn is_empty(&self) -> bool {
        match self {
            Self::Chat(backs) => backs.is_empty(),
            Self::Boards(back) => back.is_none(),
            Self::BoardsRest => false,
            Self::Notes(backs) => backs.is_empty(),
            Self::Arriving(_) => false,
            Self::Settings(back) => back.is_none(),
            Self::Drive(back) => back.is_none(),
            Self::Words(back) => back.is_none(),
            Self::Services(_) => false,
        }
    }
}

/// What each of them knows about the store of one account. It lives in the store's thread.
#[derive(Default)]
pub struct Hands {
    drawer: Drawer,
    files: aulora_drive::Keeper,
    cabinet: aulora_boards::Cabinet,
    keeper: aulora_notebook::Keeper,
    /// For the connections, from the first work for it on.
    services: Option<Cabinet>,
}

impl Hands {
    pub fn run(&mut self, store: &mut Store, work: Work) -> Backs {
        match work {
            Work::Chat(job) => Backs::Chat(self.drawer.run(store, job)),
            Work::Boards(job) => Backs::Boards(self.cabinet.run(store, *job).map(Box::new)),
            Work::BoardsRest => Backs::BoardsRest,
            Work::Notes(job) => Backs::Notes(self.keeper.run(store, job)),
            Work::Arriving(look) => Backs::Arriving(look.run(store)),
            Work::Settings(job) => Backs::Settings(job.run(store).map(Box::new)),
            Work::Drive(job) => Backs::Drive(job.run(&mut self.files, store)),
            Work::Words(job) => Backs::Words(job.run(store)),
            Work::Services { me, job } => {
                let cabinet = self.services.get_or_insert_with(|| Cabinet::new(&me));
                Backs::Services(cabinet.run(store, job))
            }
        }
    }
}

/// Where other threads put what is done, and how the main thread hears of it.
pub(crate) struct Desk<T> {
    events: Sender<T>,
    /// Whether the main thread already knows that there is something.
    posted: AtomicBool,
    wake: Box<dyn Fn() -> bool + Send + Sync>,
}

impl<T> Desk<T> {
    pub fn new(wake: impl Fn() -> bool + Send + Sync + 'static) -> (Arc<Self>, Receiver<T>) {
        let (sender, events) = channel();
        let desk = Self {
            events: sender,
            posted: AtomicBool::new(false),
            wake: Box::new(wake),
        };
        (Arc::new(desk), events)
    }

    /// The main thread looks now. Call it first, so that whatever comes from then on wakes it
    /// again.
    pub fn taken(&self) {
        self.posted.store(false, SeqCst);
    }

    pub fn tell(&self, event: T) {
        if self.events.send(event).is_err() || self.posted.swap(true, SeqCst) {
            return;
        }
        if !(self.wake)() {
            self.posted.store(false, SeqCst);
        }
    }
}

pub struct Stores<K> {
    /// Without one, nothing is kept.
    place: Option<Arc<Place<K>>>,
    /// By who it belongs to, since a new sign-in to the same account has another number.
    shelves: HashMap<Owner, Shelf>,
    /// They begin anew with a new sign-in.
    owners: BTreeMap<u64, (Owner, Arc<Mutex<Hands>>)>,
    desk: Arc<Desk<Stored>>,
    events: Receiver<Stored>,
}

impl<K: KeyProvider + 'static> Stores<K> {
    /// `wake` is called in the stores' threads. It asks the main thread to call
    /// [`Stores::events`] soon, and returns false if it couldn't. It has to return at once.
    pub fn new(place: Option<Place<K>>, wake: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        let (desk, events) = Desk::new(wake);
        Self {
            place: place.map(Arc::new),
            shelves: HashMap::new(),
            owners: BTreeMap::new(),
            desk,
            events,
        }
    }

    /// What happened since the last call, in order.
    pub fn events(&self) -> Vec<Stored> {
        self.desk.taken();
        self.events.try_iter().collect()
    }

    /// Never waits for a store.
    pub fn carry_out(&mut self, errand: Errand) {
        match errand {
            Errand::Open { account, owner } => self.open(account, owner),
            Errand::Run { account, work } => {
                let own = self.owners.get(&account);
                let own = own.and_then(|(owner, hands)| Some((self.shelves.get(owner)?, hands)));
                let Some((shelf, hands)) = own else {
                    if let Some(backs) = work.lost().filter(|backs| !backs.is_empty()) {
                        self.desk.tell(Stored::Back { account, backs });
                    }
                    return;
                };
                let (hands, desk) = (hands.clone(), self.desk.clone());
                shelf.run(
                    move |store| {
                        // If one of them broke off, the others are still good.
                        let mut hands = hands.lock().unwrap_or_else(PoisonError::into_inner);
                        hands.run(store, work)
                    },
                    move |backs| {
                        if !backs.is_empty() {
                            desk.tell(Stored::Back { account, backs });
                        }
                    },
                );
            }
            Errand::Remember { account, job } => {
                let owner = self.owners.get(&account).map(|(owner, _)| owner);
                let Some(shelf) = owner.and_then(|owner| self.shelves.get(owner)) else {
                    return;
                };
                let desk = self.desk.clone();
                shelf.run(
                    move |store| job.run(store),
                    move |back| {
                        if let Some(back) = back {
                            desk.tell(Stored::Remembered(back));
                        }
                    },
                );
            }
            Errand::Close(account) => drop(self.take(account)),
            Errand::Clear(account) => {
                if let Some(shelf) = self.take(account) {
                    let desk = self.desk.clone();
                    // The server hears of it from the network thread. Waiting for that would
                    // only keep the data here for longer.
                    shelf.sign_out(
                        || true,
                        move |cleared| {
                            if !cleared {
                                desk.tell(Stored::Uncleared);
                            }
                        },
                    );
                }
            }
        }
    }

    fn open(&mut self, account: u64, owner: Owner) {
        let own = (owner.clone(), Arc::default());
        self.owners.insert(account, own);
        if self.shelves.contains_key(&owner) {
            return;
        }
        let desk = self.desk.clone();
        let opened = move |how: Result<_, _>| {
            if how.is_err() {
                desk.tell(Stored::Unopened(account));
            }
        };
        // Without a thread for it the account shows its lists, and no messages.
        if let Ok(shelf) = Shelf::open(self.place.clone(), owner.clone(), opened) {
            self.shelves.insert(owner, shelf);
        }
    }

    /// The store of an account that is gone, unless another sign-in goes on with it.
    fn take(&mut self, account: u64) -> Option<Shelf> {
        let (owner, _) = self.owners.remove(&account)?;
        if self.owners.values().any(|(other, _)| *other == owner) {
            return None;
        }
        self.shelves.remove(&owner)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        path::PathBuf,
        sync::{Condvar, mpsc},
        thread,
        time::{Duration, Instant},
    };

    use aulora_account::{Accounts, Chance, Event, Kept, Now, Saved, Told};
    use aulora_api::{Id, identity::Device};
    use aulora_api_client::{News, Origin, Secret};
    use aulora_client_chat::Names;
    use aulora_conversation::Slot;
    use aulora_storage::{Account, DataKey, KeyError};

    use super::*;
    use crate::rooms::Rooms;

    const SOON: Duration = Duration::from_secs(20);
    const NOW: Now = Now {
        ticks: 0,
        unix: 1_800_000_000_000,
    };

    /// A key store that waits, as for a person who has to unlock it.
    struct Slow;
    static OPEN: Mutex<bool> = Mutex::new(false);
    static OPENED: Condvar = Condvar::new();
    static USED_BY: Mutex<Vec<String>> = Mutex::new(vec![]);

    fn wait() {
        let name = thread::current().name().unwrap_or_default().to_owned();
        USED_BY.lock().unwrap().push(name);
        let open = OPEN.lock().unwrap();
        drop(OPENED.wait_while(open, |open| !*open).unwrap());
    }

    impl KeyProvider for Slow {
        fn wrap(&self, _: &Account, key: &DataKey) -> Result<Vec<u8>, KeyError> {
            wait();
            Ok(key.bytes().to_vec())
        }
        fn unwrap(&self, _: &Account, _: &[u8]) -> Result<DataKey, KeyError> {
            wait();
            Err(KeyError::Missing)
        }
        fn destroy(&self, _: &Account) -> Result<(), KeyError> {
            Ok(())
        }
    }

    fn folder() -> PathBuf {
        let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target");
        target.join(format!("stores-{}", std::process::id()))
    }

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    fn mira() -> Accounts {
        let chance = Chance {
            unit: || 1.,
            bytes: || Some([7; 64]),
        };
        let (mut accounts, _) = Accounts::new(Device::default(), chance);
        let kept = Kept {
            origin: Origin::parse("https://chat.example.org").unwrap(),
            user: id("mira"),
            session: id("s1"),
            token: Secret::new("t0ken"),
            deleting: false,
            lapsed: None,
        };
        let saved = Saved {
            accounts: vec![kept],
            visit: None,
        };
        accounts.handle(Event::Recalled(Ok(saved)), NOW);
        accounts
    }

    /// M15: the main thread never waits while something is saved or searched. Here the store
    /// can't do anything at all, and everything goes on.
    #[test]
    fn saving_and_searching_never_hold_up_the_main_thread() {
        let mut accounts = mira();
        let number = accounts.all()[0].number;
        let mut rooms = Rooms::default();
        let (woken, wakes) = mpsc::channel();
        let place = Place::new(folder(), || Slow);
        let mut stores = Stores::new(Some(place), move || woken.send(()).is_ok());

        let begun = Instant::now();
        for told in accounts.told() {
            rooms.told(&mut accounts, &told, NOW);
        }
        // A new store takes nothing before the server has taken the account.
        let news = News::Welcome {
            epoch: NOW.unix,
            user: id("mira"),
        };
        rooms.told(&mut accounts, &Told::News { number, news }, NOW);
        let channel = id("c");
        rooms.act(number, NOW, |talks| {
            talks.open(&mut accounts, &channel, NOW)
        });
        let at = (number, &channel);
        rooms.with(&mut accounts, at, NOW, |talk, now| {
            talk.typed(Slot::Channel, "hello".into(), now)
        });
        rooms.with(&mut accounts, at, NOW, |talk, now| {
            let names = Names::default();
            talk.send(&Slot::Channel, id("o1"), None, &names, now)
                .unwrap()
        });
        rooms.act(number, NOW, |talks| {
            talks.look_for("hello", vec![channel.clone()], NOW)
        });
        for errand in std::mem::take(&mut rooms.errands) {
            stores.carry_out(errand);
        }
        assert!(begun.elapsed() < Duration::from_secs(5));
        // Nothing has happened, because the store waits.
        assert!(stores.events().is_empty());
        assert!(rooms.talks(number).unwrap().search().is_busy);
        assert!(rooms.talks(number).unwrap().unsent().is_empty());

        *OPEN.lock().unwrap() = true;
        OPENED.notify_all();
        let done = |rooms: &Rooms| {
            let talks = rooms.talks(number).unwrap();
            talks.search().is_done && talks.unsent().len() == 1
        };
        while !done(&rooms) {
            wakes.recv_timeout(SOON).expect("the store does its work");
            for event in stores.events() {
                let Stored::Back {
                    account,
                    backs: Backs::Chat(backs),
                } = event
                else {
                    panic!("{event:?}")
                };
                rooms.back(&mut accounts, account, backs, NOW);
            }
            for errand in std::mem::take(&mut rooms.errands) {
                stores.carry_out(errand);
            }
        }
        // Whoever touched the key store, it wasn't this thread.
        let used_by = USED_BY.lock().unwrap();
        assert!(!used_by.is_empty() && used_by.iter().all(|name| name == "store"));
        drop(used_by);

        stores.carry_out(Errand::Clear(number));
        drop(stores);
        let _ = std::fs::remove_dir_all(folder());
    }
}
