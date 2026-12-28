//! What coming from 1.x needs from the disk, in a thread of its own.
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use aulora_from_1x::Removal;
use aulora_from_1x_phone::{
    Left, Store, find, forget, forget_again, leave, returned, took_choices,
};

enum Order {
    Look,
    Leave {
        messages: bool,
    },
    TookChoices,
    /// Everybody who is signed in.
    Here(Vec<String>),
    Forget {
        user: String,
        address: String,
    },
}

/// It ends with this. Nothing here waits for the disk.
pub struct Disk {
    orders: Sender<Order>,
    found: Receiver<Left>,
    /// What to say about something that is still there.
    says: Receiver<&'static str>,
    here: RefCell<Option<Vec<String>>>,
}

impl Disk {
    /// `store` is that of 1.x, and `theirs` the folder in which it has `migration/v1`. `folder`
    /// is the one of this app, `cache` the system's one for it, and `wake` asks the main thread
    /// to look at [`Disk::found`] and [`Disk::left_behind`].
    pub fn start(
        store: Store,
        theirs: PathBuf,
        folder: &Path,
        cache: PathBuf,
        wake: impl Fn() -> bool + Send + 'static,
    ) -> Self {
        let ours = folder.join("from-1x");
        let (orders, todo) = channel();
        let (sender, found) = channel();
        let (tells, says) = channel();
        let work = move || {
            let mut is_found = false;
            for order in todo {
                match order {
                    Order::Look if is_found => {}
                    Order::Look => {
                        // Or else it is asked again: nobody may have unlocked the phone yet.
                        if let Ok(left) = find(&store, &theirs, &ours) {
                            is_found = true;
                            let _ = sender.send(left);
                            wake();
                        }
                    }
                    // What stays behind is asked for again at the next start.
                    Order::Leave { messages } => {
                        let _ = leave(&store, &ours, messages);
                    }
                    Order::TookChoices => {
                        let _ = took_choices(&ours);
                    }
                    Order::Here(users) => {
                        // Who is signed in has an account. If that can't be written down, nothing
                        // is removed in this run.
                        if users.iter().all(|user| returned(&ours, user).is_ok()) {
                            let _ = forget_again(&store, &theirs, &ours, &cache);
                        }
                    }
                    Order::Forget { user, address } => {
                        let how = forget(&store, &theirs, &ours, &cache, &user, &address);
                        if let Some(words) = how.unwrap_or(Removal::Later).words() {
                            let _ = tells.send(words);
                            wake();
                        }
                    }
                }
            }
        };
        // Without a thread, this run of the app knows nothing of 1.x, and the next one does.
        let _ = thread::Builder::new().name("from 1.x".into()).spawn(work);
        let this = Self {
            orders,
            found,
            says,
            here: RefCell::default(),
        };
        this.look();
        this
    }

    /// Call it whenever the app comes to the front. It looks until it has found something.
    pub fn look(&self) {
        let _ = self.orders.send(Order::Look);
    }

    /// What there is of 1.x, once in each run. Its `past` is for
    /// [`Client::found_past`](crate::Client::found_past).
    pub fn found(&self) -> Option<Left> {
        self.found.try_recv().ok()
    }

    /// This app has the choices of 1.x on its own disk now. Until then they come at every start.
    pub fn took_choices(&self) {
        let _ = self.orders.send(Order::TookChoices);
    }

    /// Everybody who is signed in, from [`Client::signed_in`](crate::Client::signed_in). Call it
    /// whenever that can have changed. After it, whatever is left of deleted accounts is removed.
    pub fn signed_in(&self, users: Vec<String>) {
        let mut here = self.here.borrow_mut();
        if here.as_ref() != Some(&users) {
            let _ = self.orders.send(Order::Here(users.clone()));
            *here = Some(users);
        }
    }

    /// Does what [`Hint::Forget1x`](crate::chat::Hint::Forget1x) asks for.
    pub fn forget(&self, user: &str, address: &str) {
        let (user, address) = (user.to_owned(), address.to_owned());
        let _ = self.orders.send(Order::Forget { user, address });
    }

    /// Something of a deleted account is still there. It is for
    /// [`Client::say_left_behind`](crate::Client::say_left_behind).
    pub fn left_behind(&self) -> Option<&'static str> {
        self.says.try_recv().ok()
    }

    /// Does what [`Hint::Leave1x`](crate::chat::Hint::Leave1x) asks for.
    pub fn leave(&self, messages: bool) {
        let _ = self.orders.send(Order::Leave { messages });
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::mpsc, time::Duration};

    use super::*;

    #[test]
    fn it_looks_until_it_has_found_something_and_tidies_up_after_that() {
        let name = format!("aulora-screens-1x-disk-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        let support = folder.join("support");
        let manifest = support.join("RCTAsyncLocalStorage_V1/manifest.json");
        // The phone is locked: something is there, and nobody can read it.
        fs::create_dir_all(&manifest).unwrap();
        let (sender, woke) = mpsc::channel();
        let store = Store::of_iphone(&support);
        let cache = folder.join("cache");
        let disk = Disk::start(store, folder.join("theirs"), &folder, cache, move || {
            sender.send(()).is_ok()
        });
        assert!(woke.recv_timeout(Duration::from_millis(300)).is_err());
        assert!(disk.found().is_none());

        fs::remove_dir(&manifest).unwrap();
        let store = "{\"aulora.auth.cookie\":\"made-up\",\"aulora/draft/s/mira/c1\":\"Tiles\"}";
        fs::write(&manifest, store).unwrap();
        disk.look();
        disk.look();
        woke.recv_timeout(Duration::from_secs(30)).unwrap();
        assert_eq!(disk.found().unwrap().past.work().count(), 1);
        disk.leave(true);
        for _ in 0..300 {
            if !fs::read_to_string(&manifest).unwrap().contains("made-up") {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let left = fs::read_to_string(&manifest).unwrap();
        assert!(!left.contains("made-up") && left.contains("Tiles"));
        assert!(!folder.join("from-1x/migration").exists());
        assert!(disk.found().is_none(), "it is found once");

        // Whoever is still signed in keeps everything, and then they delete their account.
        disk.signed_in(vec!["mira".into()]);
        disk.forget("mira", "https://a.example.com");
        for _ in 0..300 {
            if !fs::read_to_string(&manifest).unwrap().contains("Tiles") {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert!(!fs::read_to_string(&manifest).unwrap().contains("Tiles"));
        assert_eq!(disk.left_behind(), None);
        let _ = fs::remove_dir_all(&folder);
    }
}
