//! The stores of every account, each in a thread of its own. Saving, reading and searching
//! wait for the disk and sometimes for the key store, so none of that happens on the main
//! thread: [`Stores::carry_out`] only passes work on, and [`Stores::events`] takes what is
//! done.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use aulora_account::{
    Notes,
    shelf::{Place, Shelf},
};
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

/// How much the stores still have to do.
struct Load {
    left: AtomicUsize,
    /// The main thread wants to hear when that is nothing.
    is_awaited: AtomicBool,
    /// For a thread that waits for that by itself.
    lock: Mutex<()>,
    is_over: Condvar,
    desk: Arc<Desk<Stored>>,
}

impl Load {
    fn new(desk: Arc<Desk<Stored>>) -> Self {
        Self {
            left: AtomicUsize::new(0),
            is_awaited: AtomicBool::new(false),
            lock: Mutex::default(),
            is_over: Condvar::new(),
            desk,
        }
    }

    fn wait(&self, most: Duration) -> bool {
        let guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let is_busy = |_: &mut ()| self.left.load(SeqCst) > 0;
        let waited = self.is_over.wait_timeout_while(guard, most, is_busy);
        let (guard, how) = waited.unwrap_or_else(PoisonError::into_inner);
        drop(guard);
        !how.timed_out()
    }
}

/// One piece of it, until it is done, broke off, or never began.
struct Piece(Arc<Load>);

impl Piece {
    fn new(load: &Arc<Load>) -> Self {
        load.left.fetch_add(1, SeqCst);
        Self(load.clone())
    }
}

impl Drop for Piece {
    fn drop(&mut self) {
        let is_last = self.0.left.fetch_sub(1, SeqCst) == 1;
        if is_last {
            // Whoever has just looked and is about to wait has the lock until then.
            drop(self.0.lock.lock().unwrap_or_else(PoisonError::into_inner));
            self.0.is_over.notify_all();
        }
        if is_last && self.0.is_awaited.load(SeqCst) {
            self.0.desk.nudge();
        }
    }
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
    /// Whether something is written and not sent.
    Settings(setting::Job),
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
            Self::Boards(job) => Some(Backs::Boards(job.without_store().map(Box::new))),
            Self::BoardsRest => Some(Backs::BoardsRest),
            Self::Notes(job) => Some(Backs::Notes(job.without_store().into_iter().collect())),
            Self::Words(job) => Some(Backs::Words(job.lost())),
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
    Settings(setting::Back),
    Drive(Option<drive::Back>),
    Words(keeping::Back),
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
            Self::Settings(_) => false,
            Self::Drive(back) => back.is_none(),
            Self::Words(_) => false,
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
            Work::Settings(job) => Backs::Settings(job.run(store)),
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
        if self.events.send(event).is_ok() {
            self.nudge();
        }
    }

    /// Lets the main thread look, also if there is no event.
    fn nudge(&self) {
        if !self.posted.swap(true, SeqCst) && !(self.wake)() {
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
    load: Arc<Load>,
    notes: Notes,
}

impl<K: KeyProvider + 'static> Stores<K> {
    /// `wake` is called in the stores' threads. It asks the main thread to call
    /// [`Stores::events`] soon, and returns false if it couldn't. It has to return at once.
    pub fn new(place: Option<Place<K>>, wake: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        let (desk, events) = Desk::new(wake);
        let place = place.map(Arc::new);
        if let Some(place) = place.clone() {
            let desk = desk.clone();
            // What someone signed out of just before the app ended. Without this thread, the next
            // start tries again.
            let _ = thread::Builder::new().name("store".into()).spawn(move || {
                if !place.finish() {
                    desk.tell(Stored::Uncleared);
                }
            });
        }
        let load = Load::new(desk.clone());
        Self {
            place,
            shelves: HashMap::new(),
            owners: BTreeMap::new(),
            desk,
            events,
            load: Arc::new(load),
            notes: Notes::at_once(),
        }
    }

    /// Writes small notes there, so that the main thread never waits for the disk. The network's
    /// thread needs the same: then a store is marked before its sign-in is forgotten.
    #[must_use]
    pub fn noting(self, notes: Notes) -> Self {
        Self { notes, ..self }
    }

    /// What happened since the last call, in order.
    pub fn events(&self) -> Vec<Stored> {
        self.desk.taken();
        self.events.try_iter().collect()
    }

    /// Whether a store still has something to do, such as writing down what somebody has just
    /// written, or has said something that nobody has taken: older words that it has read can have
    /// to be written down with newer ones. Whoever has asked it to [`Stores::watch`] is woken once
    /// that is over.
    pub fn is_busy(&self) -> bool {
        self.load.left.load(SeqCst) > 0 || self.has_news()
    }

    fn has_news(&self) -> bool {
        self.desk.posted.load(SeqCst)
    }

    /// Waits until everything that the stores have got is done, but not after `end`. For a system
    /// that can end the app without a word as soon as the main thread comes back, and only then.
    ///
    /// Whether they have said something in time. Then hand on their [`Stores::events`] and call this
    /// again: only now somebody can know what else has to be written down.
    pub fn settle(&self, end: Instant) -> bool {
        let most = end.saturating_duration_since(Instant::now());
        !most.is_zero() && self.load.wait(most) && self.has_news()
    }

    /// Whether the main thread wants to hear when there is nothing more to do, because the system
    /// would stop the app then. Say it before asking [`Stores::is_busy`].
    pub fn watch(&self, on: bool) {
        self.load.is_awaited.store(on, SeqCst);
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
                let piece = Piece::new(&self.load);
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
                        drop(piece);
                    },
                );
            }
            Errand::Remember { account, job } => {
                let owner = self.owners.get(&account).map(|(owner, _)| owner);
                let Some(shelf) = owner.and_then(|owner| self.shelves.get(owner)) else {
                    // Without any answer, this account would have no notices until the next start.
                    if let Some(back) = job.lost() {
                        self.desk.tell(Stored::Remembered(back));
                    }
                    return;
                };
                let desk = self.desk.clone();
                let piece = Piece::new(&self.load);
                shelf.run(
                    move |store| job.run(store),
                    move |back| {
                        if let Some(back) = back {
                            desk.tell(Stored::Remembered(back));
                        }
                        drop(piece);
                    },
                );
            }
            Errand::Close(account) => drop(self.leave(account)),
            Errand::Mark(account) => {
                let own = self.owners.get(&account).map(|(owner, _)| owner);
                let others = self.owners.iter().filter(|(number, _)| **number != account);
                if let Some(own) = own
                    && others.into_iter().all(|(_, (owner, _))| owner != own)
                {
                    drop(self.mark(own));
                }
            }
            Errand::Clear(account) => self.clear(account),
        }
    }

    /// The mark is written however long the store has other work. Whoever waits for this hears
    /// nothing but the end of it.
    fn mark(&self, owner: &Owner) -> Receiver<()> {
        let (done, marked) = channel();
        if let Some(place) = self.place.clone() {
            let owner = owner.clone();
            self.notes.run(move || {
                place.mark(&owner);
                drop(done);
            });
        }
        marked
    }

    /// Someone signed out. The app can end at any moment, and nobody looks for the store after that.
    fn clear(&mut self, account: u64) {
        let Some((owner, shelf)) = self.leave(account) else {
            return;
        };
        let marked = self.mark(&owner);
        let desk = self.desk.clone();
        let done = move |cleared: bool| {
            if !cleared {
                desk.tell(Stored::Uncleared);
            }
        };
        match (shelf, self.place.clone()) {
            // The server hears of it from the network thread. Waiting for that would only keep
            // the data here for longer. But a mark that came after the end would be there for the next
            // sign-in.
            (Some(shelf), _) => {
                let ends = move || {
                    let _ = marked.recv();
                    true
                };
                shelf.sign_out(ends, done);
            }
            // There was no thread for the store. What is on the disk has to go all the same.
            // If there is none for this either, the next start does it.
            (None, Some(place)) => {
                let work = move || {
                    let _ = marked.recv();
                    done(place.finish());
                };
                let _ = thread::Builder::new().name("store".into()).spawn(work);
            }
            (None, None) => {}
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

    /// Whose store this account had, and the store if it was open. Nothing if another sign-in
    /// goes on with it.
    fn leave(&mut self, account: u64) -> Option<(Owner, Option<Shelf>)> {
        let (owner, _) = self.owners.remove(&account)?;
        if self.owners.values().any(|(other, _)| *other == owner) {
            return None;
        }
        let shelf = self.shelves.remove(&owner);
        Some((owner, shelf))
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        sync::{Condvar, mpsc},
    };

    use aulora_account::{Accounts, Chance, Event, Kept, Now, Saved, Told};
    use aulora_api::{Id, identity::Device};
    use aulora_api_client::{News, Origin, Secret};
    use aulora_client_chat::Names;
    use aulora_conversation::Slot;
    use aulora_storage::{Account, DataKey, KeyError, SqliteBackend};

    use super::*;
    use crate::{chores::Helper, rooms::Rooms};

    #[test]
    fn whoever_leaves_waits_for_the_last_word_but_not_for_ever() {
        let (desk, _events) = Desk::new(|| true);
        let load = Arc::new(Load::new(desk));
        assert!(load.wait(Duration::ZERO), "there is nothing to do");
        let (first, second) = (Piece::new(&load), Piece::new(&load));
        drop(first);
        assert!(!load.wait(Duration::from_millis(20)), "one is left");
        let (go, waits) = mpsc::channel::<()>();
        let writes = thread::spawn(move || {
            waits.recv().unwrap();
            drop(second);
        });
        go.send(()).unwrap();
        assert!(load.wait(Duration::from_secs(20)));
        writes.join().unwrap();
    }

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
        assert!(stores.is_busy());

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

        // They leave the app in the middle of a sentence. It has to hear when that is written down,
        // or it would keep the phone awake for nothing.
        until("the stores rest", || {
            stores.events();
            !stores.is_busy()
        });
        while wakes.try_recv().is_ok() {}
        stores.watch(true);
        let at = (number, &channel);
        rooms.with(&mut accounts, at, NOW, |talk, now| {
            talk.typed(Slot::Channel, "and".into(), now)
        });
        for errand in std::mem::take(&mut rooms.errands) {
            stores.carry_out(errand);
        }
        loop {
            wakes.recv_timeout(SOON).expect("it hears of the end");
            stores.events();
            if !stores.is_busy() {
                break;
            }
        }

        stores.carry_out(Errand::Clear(number));
        drop(stores);
        let _ = std::fs::remove_dir_all(folder());
    }

    struct Plain;

    impl KeyProvider for Plain {
        fn wrap(&self, _: &Account, key: &DataKey) -> Result<Vec<u8>, KeyError> {
            Ok(key.bytes().to_vec())
        }
        fn unwrap(&self, _: &Account, _: &[u8]) -> Result<DataKey, KeyError> {
            Err(KeyError::Missing)
        }
        fn destroy(&self, _: &Account) -> Result<(), KeyError> {
            Ok(())
        }
    }

    /// Somebody writes before the store has said what is there, and leaves the app at once. Both can
    /// only be written down after its answer.
    #[test]
    fn whoever_leaves_waits_for_what_an_answer_brings_too() {
        let root = folder().with_extension("leaves");
        let _ = fs::remove_dir_all(&root);
        let mut accounts = mira();
        let number = accounts.all()[0].number;
        let mut rooms = Rooms::default();
        let mut stores = Stores::new(Some(Place::new(root.clone(), || Plain)), || true);
        for told in accounts.told() {
            rooms.told(&mut accounts, &told, NOW);
        }
        let news = News::Welcome {
            epoch: NOW.unix,
            user: id("mira"),
        };
        rooms.told(&mut accounts, &Told::News { number, news }, NOW);
        for errand in std::mem::take(&mut rooms.errands) {
            stores.carry_out(errand);
        }
        let owner = stores.owners[&number].0.clone();
        let write = |store: &mut Store| {
            store.authorize()?;
            store.save_draft("chat:c", "", 0, "the old one")
        };
        stores.shelves[&owner].run(write, |saved: Result<_, _>| assert!(saved.is_ok()));

        let channel = id("c");
        rooms.act(number, NOW, |talks| {
            talks.open(&mut accounts, &channel, NOW)
        });
        rooms.with(&mut accounts, (number, &channel), NOW, |talk, now| {
            talk.typed(Slot::Channel, "the new one".into(), now)
        });
        for errand in std::mem::take(&mut rooms.errands) {
            stores.carry_out(errand);
        }
        let end = Instant::now() + SOON;
        while stores.settle(end) {
            for event in stores.events() {
                if let Stored::Back {
                    account,
                    backs: Backs::Chat(backs),
                } = event
                {
                    rooms.back(&mut accounts, account, backs, NOW);
                }
            }
            for errand in std::mem::take(&mut rooms.errands) {
                stores.carry_out(errand);
            }
        }
        assert!(Instant::now() < end && !stores.is_busy());
        let (told, tells) = mpsc::channel();
        let read = |store: &mut Store| store.draft("chat:c", "").map(|draft| draft.text);
        stores.shelves[&owner].run(read, move |text: Result<_, _>| {
            told.send(text.unwrap_or_default()).unwrap();
        });
        assert_eq!(tells.recv_timeout(SOON).unwrap(), "the old one the new one");
        drop(stores);
        let _ = fs::remove_dir_all(&root);
    }

    /// Remembers which keys there are.
    struct Held;
    static HELD: Mutex<Vec<String>> = Mutex::new(vec![]);

    impl KeyProvider for Held {
        fn wrap(&self, account: &Account, key: &DataKey) -> Result<Vec<u8>, KeyError> {
            HELD.lock().unwrap().push(account.storage_name());
            Ok(key.bytes().to_vec())
        }
        fn unwrap(&self, _: &Account, _: &[u8]) -> Result<DataKey, KeyError> {
            Err(KeyError::Missing)
        }
        fn destroy(&self, account: &Account) -> Result<(), KeyError> {
            self.destroy_named(&account.storage_name())
        }
        fn destroy_named(&self, name: &str) -> Result<(), KeyError> {
            HELD.lock().unwrap().retain(|own| own != name);
            Ok(())
        }
    }

    fn until(what: &str, mut is_done: impl FnMut() -> bool) {
        let end = Instant::now() + SOON;
        while !is_done() {
            assert!(Instant::now() < end, "never: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The app can end at any moment, also right after someone signed out, and then nobody knows
    /// that account any more. Another one is on the phone too, and keeps everything.
    #[test]
    fn an_app_that_ends_while_someone_signs_out_finishes_it_at_the_next_start() {
        let root = folder().with_extension("ends");
        let _ = fs::remove_dir_all(&root);
        let (first, next) = (root.join("first"), root.join("next"));
        let owner = |user| Owner::new("https://chat.example.org", user).unwrap();
        let (mira, theo) = (owner("mira"), owner("theo"));
        let names = [mira.storage_name(), theo.storage_name()];
        let place = |root: &PathBuf| Place::new(root.join("stores"), || Held);

        let mut stores = Stores::new(Some(place(&first)), || true);
        let (told, tells) = mpsc::channel();
        for (account, owner) in [(1, &mira), (2, &theo)] {
            stores.carry_out(Errand::Open {
                account,
                owner: owner.clone(),
            });
            let told = told.clone();
            let write = |store: &mut Store| {
                store.authorize()?;
                store.save_draft("chat:general", "", 0, "a thought")
            };
            let done = move |saved: Result<_, _>| told.send(saved.is_ok()).unwrap();
            stores.shelves[owner].run(write, done);
            assert!(tells.recv_timeout(SOON).unwrap());
        }
        for name in &names {
            for copies in ["copies", "copies-drive"] {
                let own = first.join(copies).join(name);
                fs::create_dir_all(&own).unwrap();
                fs::write(own.join("photo"), "private").unwrap();
            }
        }

        // The store has something else to do for as long as this waits.
        let (go_on, waits) = mpsc::channel::<()>();
        let slow = move |_: &mut Store| {
            told.send(true).unwrap();
            let _ = waits.recv_timeout(SOON);
        };
        stores.shelves[&mira].run(slow, |()| {});
        assert!(tells.recv_timeout(SOON).unwrap());
        stores.carry_out(Errand::Clear(1));

        // This is what the disk has if the app ends now.
        for name in &names {
            for folder in ["stores", "copies", "copies-drive"] {
                let (from, to) = (first.join(folder).join(name), next.join(folder).join(name));
                fs::create_dir_all(&to).unwrap();
                for file in fs::read_dir(from).unwrap() {
                    let file = file.unwrap();
                    // Nobody has the next one open, and some systems don't let others read it.
                    if file.file_name() != "lock" {
                        fs::copy(file.path(), to.join(file.file_name())).unwrap();
                    }
                }
            }
        }
        let has_key = |name: &String| HELD.lock().unwrap().contains(name);
        assert!(names.iter().all(has_key), "nothing is cleared yet");
        assert_eq!(SqliteBackend::marked(&next.join("stores")), names[..1]);

        // Nobody has opened anything when the next run begins.
        let again = Stores::new(Some(place(&next)), || true);
        let held = next.join("stores");
        let has_store = move |name: &str| SqliteBackend::holds(&held, name);
        let (copies, loads) = (next.join("copies"), next.join("loads"));
        let helper = Helper::start(copies, loads, has_store, || true).unwrap();
        let stays = |name: &String| {
            let files = ["stores", "copies", "copies-drive"].map(|folder| {
                let there = fs::read_dir(next.join(folder).join(name));
                let there = there.into_iter().flatten().flatten();
                // An empty file, so that nobody opens a store that another one removes.
                there.filter(|file| file.file_name() != "lock").count()
            });
            (files, has_key(name))
        };
        until("everything of hers goes", || {
            stays(&names[0]) == ([0; 3], false)
        });
        let (files, has_key) = stays(&names[1]);
        assert!(files[0] > 0 && files[1..] == [1, 1] && has_key, "{files:?}");
        assert!(again.events().is_empty());

        drop((again, helper, go_on));
        drop(stores);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_account_that_signed_in_again_keeps_its_store() {
        let root = folder().with_extension("again");
        let _ = fs::remove_dir_all(&root);
        let owner = Owner::new("https://chat.example.org", "nora").unwrap();
        let mut stores = Stores::new(Some(Place::new(root.clone(), || Held)), || true);
        for account in [1, 2] {
            stores.carry_out(Errand::Open {
                account,
                owner: owner.clone(),
            });
        }
        stores.carry_out(Errand::Clear(1));
        assert!(SqliteBackend::marked(&root).is_empty());
        assert!(stores.shelves.contains_key(&owner));
        drop(stores);
        let _ = fs::remove_dir_all(&root);
    }
}
