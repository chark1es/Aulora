//! What coming from 1.x needs from the disk, in a thread of its own.
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use aulora_from_1x::Past;
use aulora_from_1x_phone::{Store, find, leave};

enum Order {
    Look,
    Leave { messages: bool },
}

/// It ends with this. Nothing here waits for the disk.
pub struct Disk {
    orders: Sender<Order>,
    found: Receiver<Past>,
}

impl Disk {
    /// `store` is that of 1.x, and `theirs` the folder in which it has `migration/v1`. `folder`
    /// is the one of this app, and `wake` asks the main thread to look at [`Disk::found`].
    pub fn start(
        store: Store,
        theirs: PathBuf,
        folder: &Path,
        wake: impl Fn() -> bool + Send + 'static,
    ) -> Self {
        let ours = folder.join("from-1x");
        let (orders, todo) = channel();
        let (sender, found) = channel();
        let work = move || {
            let mut is_found = false;
            for order in todo {
                match order {
                    Order::Look if is_found => {}
                    Order::Look => {
                        // Or else it is asked again: nobody may have unlocked the phone yet.
                        if let Ok(past) = find(&store, &theirs, &ours) {
                            is_found = true;
                            let _ = sender.send(past);
                            wake();
                        }
                    }
                    // What stays behind is asked for again at the next start.
                    Order::Leave { messages } => {
                        let _ = leave(&store, &ours, messages);
                    }
                }
            }
        };
        // Without a thread, this run of the app knows nothing of 1.x, and the next one does.
        let _ = thread::Builder::new().name("from 1.x".into()).spawn(work);
        let this = Self { orders, found };
        this.look();
        this
    }

    /// Call it whenever the app comes to the front. It looks until it has found something.
    pub fn look(&self) {
        let _ = self.orders.send(Order::Look);
    }

    /// For [`Client::found_past`](crate::Client::found_past), once.
    pub fn found(&self) -> Option<Past> {
        self.found.try_recv().ok()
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
        let disk = Disk::start(store, folder.join("theirs"), &folder, move || {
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
        assert_eq!(disk.found().unwrap().work().count(), 1);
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
        let _ = fs::remove_dir_all(&folder);
    }
}
