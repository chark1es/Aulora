//! The sign-ins, in one item of the keychain. It never leaves this phone, not even in a
//! backup or with iCloud.
//!
//! **iOS keeps the keychain when someone deletes the app.** Whoever installs it again, perhaps
//! after giving the phone away, must not find themselves signed in. So a file in the app's
//! own folder, which iOS does delete, says that the item is ours. Without the file, the item
//! is from an earlier installation and goes.

use std::{
    fs,
    path::{Path, PathBuf},
};

use aulora_account::{Kept, Left, Saved, Unopened, thread};
use aulora_api::Id;
use aulora_api_client::Secret;

/// The one item in the keychain.
pub trait Item {
    /// Nothing if there is none. An error if the keychain doesn't give it out now.
    fn read(&self) -> Result<Option<Vec<u8>>, Locked>;
    /// Replaces what was there. False if nothing was written.
    fn write(&self, data: &[u8]) -> bool;
    /// False if it may still be there.
    fn delete(&self) -> bool;
}

/// Such as before someone has unlocked the phone after a restart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Locked;

pub struct Vault<I> {
    item: I,
    /// Exists for as long as the item is ours.
    mark: PathBuf,
    /// Whose sign-ins the item holds, as far as this process knows.
    holds: Vec<Kept>,
    left: Left,
}

/// Where it stands who has signed out, beside the `mark`.
pub fn left(mark: &Path) -> Left {
    Left::new(mark.with_file_name("signed-out"))
}

impl<I: Item> Vault<I> {
    /// `mark` is a file in a folder of the app that iOS deletes with it. `left` is what [`left`]
    /// says about it.
    pub fn new(item: I, mark: PathBuf, left: Left) -> Self {
        Self {
            left,
            item,
            mark,
            holds: Vec::new(),
        }
    }

    fn make_mark(&self) -> bool {
        let folder = self.mark.parent();
        folder.is_none_or(|folder| fs::create_dir_all(folder).is_ok())
            && fs::write(&self.mark, b"").is_ok()
    }

    /// Whether nothing is left that could sign anyone in again.
    fn clear(&mut self) -> bool {
        let deleted = self.item.delete();
        // Without it, an item that couldn't be deleted now goes with the next start.
        let unmarked = fs::remove_file(&self.mark).is_ok() || !self.mark.exists();
        if deleted || unmarked {
            self.holds.clear();
        }
        deleted || unmarked
    }
}

impl<I: Item> thread::Vault for Vault<I> {
    fn left(&self) -> Option<&Left> {
        Some(&self.left)
    }

    fn has(&self, session: &Id) -> bool {
        self.holds.iter().any(|held| held.session == *session)
    }

    fn read(&mut self) -> Result<Saved, Unopened> {
        let found = self.item.read().map_err(|Locked| Unopened::Busy)?;
        let ours = self.mark.exists();
        let data = match found {
            Some(data) if ours => data,
            Some(_) => {
                self.item.delete();
                return Ok(Saved::default());
            }
            // A backup on another phone brings the file, and never the item.
            None if ours => {
                self.clear();
                return Err(Unopened::Lost);
            }
            None => return Ok(Saved::default()),
        };
        let text = String::from_utf8(data).map_err(|_| Unopened::Lost)?;
        let text = Secret::new(text);
        let saved: Saved = serde_json::from_str(text.expose()).map_err(|_| Unopened::Lost)?;
        self.holds.clone_from(&saved.accounts);
        // Nobody gave up a visit that is still here: iOS ended the app during it. The sheet was
        // a part of the app, so nothing comes back from it.
        Ok(Saved {
            visit: None,
            ..saved
        })
    }

    fn write(&mut self, saved: &Saved) -> bool {
        if saved.accounts.is_empty() && saved.visit.is_none() {
            return self.clear();
        }
        let Ok(text) = serde_json::to_string(saved).map(Secret::new) else {
            return false;
        };
        // The file first. An item without it would be taken for an old one.
        if self.make_mark() && self.item.write(text.expose().as_bytes()) {
            self.holds.clone_from(&saved.accounts);
            return true;
        }
        // What was there is better than nothing, unless it would bring back an account that
        // left this phone, or there was nothing.
        let left = |held: &Kept| !saved.accounts.iter().any(|kept| kept.is_same(held));
        if self.holds.is_empty() || self.holds.iter().any(left) {
            self.clear();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use aulora_account::thread::Vault as _;
    use aulora_api_client::Origin;

    use super::*;

    /// A keychain that outlives the vault, like the real one outlives the app.
    #[derive(Default)]
    struct Fake {
        data: RefCell<Option<Vec<u8>>>,
        locked: Cell<bool>,
        full: Cell<bool>,
    }

    impl Item for &Fake {
        fn read(&self) -> Result<Option<Vec<u8>>, Locked> {
            if self.locked.get() {
                return Err(Locked);
            }
            Ok(self.data.borrow().clone())
        }

        fn write(&self, data: &[u8]) -> bool {
            let works = !self.locked.get() && !self.full.get();
            if works {
                self.data.replace(Some(data.to_vec()));
            }
            works
        }

        fn delete(&self) -> bool {
            if !self.locked.get() {
                self.data.replace(None);
            }
            !self.locked.get()
        }
    }

    /// The app's own folder.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("aulora-vault-{name}-{}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn vault<'a>(&self, keychain: &'a Fake) -> Vault<&'a Fake> {
            let mark = self.0.join("app").join("signed-in");
            let left = left(&mark);
            Vault::new(keychain, mark, left)
        }

        /// What iOS does when someone deletes the app.
        fn delete(&self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            self.delete();
        }
    }

    fn saved(users: &[&str]) -> Saved {
        let kept = |user: &&str| Kept {
            origin: Origin::parse("chat.example.org").unwrap(),
            user: Id::new(*user).unwrap(),
            session: Id::new("s1").unwrap(),
            token: Secret::new("t0ken"),
            deleting: false,
            lapsed: None,
        };
        Saved {
            accounts: users.iter().map(kept).collect(),
            visit: None,
        }
    }

    #[test]
    fn sign_ins_come_back_until_the_last_one_leaves() {
        let (keychain, folder) = (Fake::default(), Folder::new("back"));
        let mut vault = folder.vault(&keychain);
        assert_eq!(vault.read(), Ok(Saved::default()));
        assert!(vault.write(&saved(&["mira", "theo"])));
        assert_eq!(folder.vault(&keychain).read(), Ok(saved(&["mira", "theo"])));
        assert!(vault.write(&Saved::default()));
        assert_eq!(*keychain.data.borrow(), None);
        assert_eq!(folder.vault(&keychain).read(), Ok(Saved::default()));
    }

    #[test]
    fn whoever_installs_the_app_again_is_not_signed_in() {
        let (keychain, folder) = (Fake::default(), Folder::new("again"));
        assert!(folder.vault(&keychain).write(&saved(&["mira"])));
        folder.delete();
        assert_eq!(folder.vault(&keychain).read(), Ok(Saved::default()));
        assert_eq!(*keychain.data.borrow(), None);
    }

    #[test]
    fn a_backup_on_another_phone_says_once_that_one_has_to_sign_in_again() {
        let (old, folder) = (Fake::default(), Folder::new("backup"));
        assert!(folder.vault(&old).write(&saved(&["mira"])));
        let new = Fake::default();
        assert_eq!(folder.vault(&new).read(), Err(Unopened::Lost));
        assert_eq!(folder.vault(&new).read(), Ok(Saved::default()));
    }

    #[test]
    fn a_locked_phone_loses_nothing() {
        let (keychain, folder) = (Fake::default(), Folder::new("locked"));
        assert!(folder.vault(&keychain).write(&saved(&["mira"])));
        keychain.locked.set(true);
        assert_eq!(folder.vault(&keychain).read(), Err(Unopened::Busy));
        keychain.locked.set(false);
        assert_eq!(folder.vault(&keychain).read(), Ok(saved(&["mira"])));
    }

    #[test]
    fn a_failed_write_keeps_what_is_there_unless_someone_left() {
        let (keychain, folder) = (Fake::default(), Folder::new("full"));
        let mut vault = folder.vault(&keychain);
        assert!(vault.write(&saved(&["mira"])));
        keychain.full.set(true);
        assert!(!vault.write(&saved(&["mira", "theo"])));
        assert_eq!(folder.vault(&keychain).read(), Ok(saved(&["mira"])));
        assert!(vault.has(&saved(&["mira"]).accounts[0].session));
        assert!(!vault.write(&saved(&["theo"])));
        assert!(vault.holds.is_empty());
        assert_eq!(folder.vault(&keychain).read(), Ok(Saved::default()));
        // The first sign-in on a phone that can't keep it leaves no trace either.
        assert!(!folder.vault(&keychain).write(&saved(&["mira"])));
        assert_eq!(folder.vault(&keychain).read(), Ok(Saved::default()));
    }

    #[test]
    fn a_locked_keychain_brings_nobody_back_who_signed_out() {
        let (keychain, folder) = (Fake::default(), Folder::new("out"));
        let mut vault = folder.vault(&keychain);
        assert!(vault.write(&saved(&["mira"])));
        keychain.locked.set(true);
        assert!(vault.write(&Saved::default()));
        keychain.locked.set(false);
        assert_eq!(folder.vault(&keychain).read(), Ok(Saved::default()));
        assert_eq!(*keychain.data.borrow(), None);
    }

    #[test]
    fn a_damaged_item_is_lost_and_no_crash() {
        let (keychain, folder) = (Fake::default(), Folder::new("damaged"));
        assert!(folder.vault(&keychain).write(&saved(&["mira"])));
        for damaged in [&b"{"[..], &[0xff, 0xfe]] {
            keychain.data.replace(Some(damaged.to_vec()));
            assert_eq!(folder.vault(&keychain).read(), Err(Unopened::Lost));
        }
    }
}
