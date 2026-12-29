//! One account's store, in a thread of its own. It waits for the disk, and sometimes for a
//! prompt of the key store, so nothing that draws or talks to a server may touch it.

use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use aulora_storage::{
    Account as Owner, DataKey, Error, KeyError, KeyProvider, MemoryBackend, Options, Persistence,
    SqliteBackend, Store,
};

/// How long to wait for an earlier store of the same account to go: a little longer than
/// signing out can take.
const WAIT: Duration = Duration::from_millis(200);
const WAITS: u32 = 175;

/// Where the stores of all accounts are.
pub struct Place<K> {
    /// Private to the app, and left out of backups.
    root: PathBuf,
    keys: fn() -> K,
}

impl<K: KeyProvider + 'static> Place<K> {
    pub fn new(root: PathBuf, keys: fn() -> K) -> Self {
        Self { root, keys }
    }

    fn open(&self, owner: &Owner) -> Result<Store, Error> {
        let mut disk = SqliteBackend::open(&self.root, owner);
        // Someone can sign out and in again before the server has answered the first.
        for _ in 0..WAITS {
            if !matches!(disk, Err(Error::InUse)) {
                break;
            }
            thread::sleep(WAIT);
            disk = SqliteBackend::open(&self.root, owner);
        }
        Store::open(disk?, (self.keys)(), owner.clone(), Options::default())
    }

    /// Also if it can't be opened.
    fn clear(&self, owner: &Owner) -> bool {
        let Ok(mut disk) = SqliteBackend::open_to_clear(&self.root, owner) else {
            return false;
        };
        Store::clear(&mut disk, &(self.keys)(), owner).confirmed()
    }

    /// Marks this account's store as one that has to go. Call it before anything that could
    /// take a while, and before the sign-in is forgotten: if the app ends then,
    /// [`Place::finish`] does the rest at the next start. It only waits for one small file.
    pub fn mark(&self, owner: &Owner) -> bool {
        SqliteBackend::mark(&self.root, owner).is_ok()
    }

    /// Clears every store that is marked, such as when the app ended while someone signed out.
    /// Call it at each start, in a thread that may wait. False if some of the data may still be
    /// there. Then the mark is too, and the next start tries again.
    pub fn finish(&self) -> bool {
        let mut is_done = true;
        for name in SqliteBackend::marked(&self.root) {
            is_done &= match SqliteBackend::open_marked(&self.root, &name) {
                Ok(mut disk) => {
                    let keys = (self.keys)();
                    Store::clear_marked(&mut disk, &keys, &name).confirmed()
                }
                // Whoever has it open sees the mark, or is clearing it.
                Err(Error::InUse) => true,
                Err(_) => false,
            };
        }
        is_done
    }
}

/// Keeps nothing, so the store stays in memory.
struct NoKeys;

impl KeyProvider for NoKeys {
    fn wrap(&self, _: &Owner, _: &DataKey) -> Result<Vec<u8>, KeyError> {
        Err(KeyError::Unavailable("nothing is kept".into()))
    }
    fn unwrap(&self, _: &Owner, _: &[u8]) -> Result<DataKey, KeyError> {
        Err(KeyError::Missing)
    }
    fn destroy(&self, _: &Owner) -> Result<(), KeyError> {
        Ok(())
    }
}

type Job = Box<dyn FnOnce(&mut Store) + Send>;

enum Order {
    Do(Job),
    SignOut {
        revoke: Box<dyn FnOnce() -> bool + Send>,
        done: Box<dyn FnOnce(bool) + Send>,
    },
}

/// The app's end. The store closes once this is dropped and the work before that is done.
pub struct Shelf {
    orders: mpsc::Sender<Order>,
}

impl Shelf {
    /// Opens the account's store, or makes one in memory without a `place` or if that can't be
    /// opened. `opened` says which, in the store's thread. An error means that there is an
    /// earlier store that stays as it is.
    pub fn open<K: KeyProvider + 'static>(
        place: Option<Arc<Place<K>>>,
        owner: Owner,
        opened: impl FnOnce(Result<Persistence, Error>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (orders, received) = mpsc::channel();
        thread::Builder::new().name("store".into()).spawn(move || {
            let (store, said) = match place.as_deref().map(|place| place.open(&owner)) {
                Some(Ok(store)) => {
                    let how = store.persistence().clone();
                    (Ok(store), Ok(how))
                }
                Some(Err(error)) => (in_memory(&owner), Err(error)),
                None => {
                    let store = in_memory(&owner);
                    let how = store.as_ref().map(|store| store.persistence().clone());
                    let how = how.map_err(Clone::clone);
                    (store, how)
                }
            };
            let broken = said.is_err();
            opened(said);
            if let Ok(store) = store {
                let clear = move || place.is_none_or(|place| place.clear(&owner));
                serve(store, received, broken, clear);
            }
        })?;
        Ok(Self { orders })
    }

    /// Runs `work` on the store, after all that was asked for before, and hands `done` what
    /// came of it. Both run in the store's thread.
    pub fn run<T>(
        &self,
        work: impl FnOnce(&mut Store) -> T + Send + 'static,
        done: impl FnOnce(T) + Send + 'static,
    ) {
        let job = Box::new(move |store: &mut Store| done(work(store)));
        // Fails only if not even a store in memory could be made. Then `done` never runs.
        let _ = self.orders.send(Order::Do(job));
    }

    /// Marks the store, lets `revoke` end the server's session, and then deletes the key and
    /// the data. `revoke` says whether that worked, and needs a time limit of its own. `done`
    /// gets false if some of the data may still be there.
    pub fn sign_out(
        self,
        revoke: impl FnOnce() -> bool + Send + 'static,
        done: impl FnOnce(bool) + Send + 'static,
    ) {
        let order = Order::SignOut {
            revoke: Box::new(revoke),
            done: Box::new(done),
        };
        if let Err(mpsc::SendError(Order::SignOut { revoke, done })) = self.orders.send(order) {
            // There is no store, but there still is a session.
            thread::spawn(move || {
                revoke();
                done(false);
            });
        }
    }
}

fn in_memory(owner: &Owner) -> Result<Store, Error> {
    let options = Options::default();
    Store::open(MemoryBackend::default(), NoKeys, owner.clone(), options)
}

/// `clear` is for an earlier store that is `broken`, and so isn't the one that is open.
fn serve(
    mut store: Store,
    orders: mpsc::Receiver<Order>,
    broken: bool,
    clear: impl FnOnce() -> bool,
) {
    for order in orders {
        match order {
            Order::Do(job) => job(&mut store),
            Order::SignOut { revoke, done } => {
                let out = store.sign_out(|| if revoke() { Ok(()) } else { Err(()) });
                let cleared = out.cleared.confirmed();
                drop(store);
                return done(cleared && (!broken || clear()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::mpsc::channel};

    use aulora_storage::{SecretVault, VaultKeys};
    use zeroize::Zeroizing;

    use super::*;

    const SOON: Duration = Duration::from_secs(20);

    /// The same key for every account, which a real key store would never have.
    struct Plain;
    impl SecretVault for Plain {
        fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
            Ok(fs::read(file(name)).ok().map(Zeroizing::new))
        }
        fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
            fs::create_dir_all(folder()).unwrap();
            fs::write(file(name), secret).map_err(|_| KeyError::Rejected)
        }
        fn delete(&self, name: &str) -> Result<(), KeyError> {
            let _ = fs::remove_file(file(name));
            Ok(())
        }
    }
    fn folder() -> PathBuf {
        let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target");
        target.join(format!("shelf-{}", std::process::id()))
    }
    fn file(name: &str) -> PathBuf {
        folder().join(format!("{name}.key"))
    }
    fn place() -> Arc<Place<VaultKeys<Plain>>> {
        Arc::new(Place::new(folder(), || VaultKeys(Plain)))
    }
    fn owner(user: &str) -> Owner {
        Owner::new("https://chat.example.org", user).unwrap()
    }

    fn open(user: &str) -> (Shelf, Result<Persistence, Error>) {
        let (sender, opened) = channel();
        let tell = move |how| sender.send(how).unwrap();
        let shelf = Shelf::open(Some(place()), owner(user), tell).unwrap();
        (shelf, opened.recv_timeout(SOON).unwrap())
    }
    fn ask<T: Send + 'static>(
        shelf: &Shelf,
        work: impl FnOnce(&mut Store) -> T + Send + 'static,
    ) -> T {
        let (sender, done) = channel();
        shelf.run(work, move |it| sender.send(it).unwrap());
        done.recv_timeout(SOON).unwrap()
    }
    /// Dropping a shelf closes the store a moment later.
    fn close(shelf: Shelf, user: &str) {
        ask(&shelf, |_| ());
        drop(shelf);
        for _ in 0..200 {
            if SqliteBackend::open(&folder(), &owner(user)).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("the store never closed");
    }

    #[test]
    fn a_store_outlives_its_thread_until_someone_signs_out() {
        let user = "mira";
        let (shelf, how) = open(user);
        assert_eq!(how, Ok(Persistence::Durable));
        ask(&shelf, |store| store.snapshot("s", 3, &[]).unwrap());
        close(shelf, user);
        let (shelf, _) = open(user);
        assert_eq!(ask(&shelf, |store| store.cursor("s").unwrap()), Some(3));

        // The server hears of it while the store is already closed to everyone.
        let (sender, steps) = channel();
        let (told, cleared) = (sender.clone(), sender);
        shelf.sign_out(
            move || {
                let marked = folder().join(owner("mira").storage_name()).join("denied");
                told.send(marked.exists()).unwrap();
                false
            },
            move |done| cleared.send(done).unwrap(),
        );
        assert!(steps.recv_timeout(SOON).unwrap(), "marked first");
        assert!(
            steps.recv_timeout(SOON).unwrap(),
            "cleared without the server"
        );
        assert!(!file(&owner(user).storage_name()).exists());
        let (shelf, _) = open(user);
        assert_eq!(ask(&shelf, |store| store.cursor("s").unwrap()), None);
        close(shelf, user);
    }

    #[test]
    fn signing_in_again_waits_for_the_old_store_to_go() {
        let user = "liv";
        let (shelf, _) = open(user);
        ask(&shelf, |store| store.snapshot("s", 3, &[]).unwrap());
        shelf.sign_out(
            || {
                thread::sleep(Duration::from_millis(500));
                true
            },
            |_| {},
        );
        let (shelf, how) = open(user);
        assert_eq!(how, Ok(Persistence::Durable));
        assert_eq!(ask(&shelf, |store| store.cursor("s").unwrap()), None);
        close(shelf, user);
    }

    #[test]
    fn a_store_without_its_key_stays_and_signing_out_clears_it() {
        let user = "theo";
        let (shelf, _) = open(user);
        close(shelf, user);
        fs::remove_file(file(&owner(user).storage_name())).unwrap();
        let (shelf, how) = open(user);
        assert_eq!(how, Err(Error::KeyMissing));
        // One in memory takes its place, so that the app works.
        ask(&shelf, |store| store.snapshot("s", 1, &[]).unwrap());
        let (sender, done) = channel();
        shelf.sign_out(|| true, move |cleared| sender.send(cleared).unwrap());
        assert!(done.recv_timeout(SOON).unwrap());
        let (shelf, how) = open(user);
        assert_eq!(how, Ok(Persistence::Durable));
        close(shelf, user);
    }

    #[test]
    fn a_run_without_a_place_keeps_nothing() {
        let (sender, opened) = channel();
        let none = None::<Arc<Place<VaultKeys<Plain>>>>;
        let shelf = Shelf::open(none, owner("nina"), move |how| sender.send(how).unwrap());
        let how = opened.recv_timeout(SOON).unwrap().unwrap();
        assert!(matches!(
            how,
            Persistence::MemoryOnly { waiting: false, .. }
        ));
        ask(&shelf.unwrap(), |store| {
            store.snapshot("s", 1, &[]).unwrap()
        });
    }
}
