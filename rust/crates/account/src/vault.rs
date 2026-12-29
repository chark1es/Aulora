//! The sign-ins in a computer's key store, which holds small secrets. Windows takes 2,560
//! bytes for one, so each account has an entry of its own, and another one lists them. A
//! key store can't list them itself.

use std::{collections::BTreeMap, fs, path::PathBuf};

use aulora_api::Id;
use aulora_api_client::{Secret, sign_in::PendingVisit};
use aulora_storage::{Account as Owner, KeyError, SecretVault};

use crate::{Kept, Left, Saved, Unopened, thread};

const INDEX: &str = "accounts";
const VISIT: &str = "accounts.visit";
/// The list has 33 bytes for each and has to fit an entry.
const MOST: usize = 64;

pub struct Vault<V> {
    keys: V,
    /// This file is there while the key store has anything. It has no content. Without it, a
    /// computer that has no key store would look like one whose key store doesn't answer.
    mark: Option<PathBuf>,
    /// What the key store has, as far as this process knows.
    holds: Option<Holds>,
    left: Option<Left>,
}

impl<V: SecretVault> thread::Vault for Vault<V> {
    fn read(&mut self) -> Result<Saved, Unopened> {
        Self::read(self)
    }
    fn write(&mut self, saved: &Saved) -> bool {
        Self::write(self, saved)
    }
    fn has(&self, session: &Id) -> bool {
        let holds = self.holds.iter();
        let mut all = holds.flat_map(|holds| holds.accounts.values());
        all.any(|kept| kept.session == *session)
    }
    fn left(&self) -> Option<&Left> {
        self.left.as_ref()
    }
}

#[derive(Clone, Default)]
struct Holds {
    /// The names in the list. Those that aren't in `accounts` can't be read.
    names: Vec<String>,
    accounts: BTreeMap<String, Kept>,
    visit: Option<PendingVisit>,
}

/// The same name as the account's store, which says nothing about whose it is.
fn name(kept: &Kept) -> Option<String> {
    let owner = Owner::new(kept.origin.as_str(), kept.user.as_str()).ok()?;
    Some(owner.storage_name())
}

fn entry(name: &str) -> String {
    format!("accounts.{name}")
}

impl<V: SecretVault> Vault<V> {
    pub fn new(keys: V, mark: Option<PathBuf>) -> Self {
        Self {
            keys,
            mark,
            holds: None,
            left: None,
        }
    }

    pub fn noting(self, left: Option<Left>) -> Self {
        Self { left, ..self }
    }

    fn marked(&self) -> bool {
        self.mark.as_ref().is_some_and(|mark| mark.exists())
    }

    /// Can wait for a prompt of the system.
    pub fn read(&mut self) -> Result<Saved, Unopened> {
        let marked = self.marked();
        match self.look() {
            Ok(None) if marked => {
                // Such as after someone emptied the key store.
                self.holds = Some(Holds::default());
                Err(Unopened::Lost)
            }
            Ok(found) => {
                let found = found.unwrap_or_default();
                let broken = !found.names.is_empty() && found.accounts.is_empty();
                let saved = Saved {
                    accounts: found
                        .names
                        .iter()
                        .filter_map(|name| found.accounts.get(name).cloned())
                        .collect(),
                    visit: found.visit.clone(),
                };
                self.holds = Some(found);
                if broken {
                    Err(Unopened::Lost)
                } else {
                    Ok(saved)
                }
            }
            // Nothing was ever saved here, so nothing is out of reach.
            Err(KeyError::Unavailable(_)) if !marked => Ok(Saved::default()),
            Err(KeyError::Unavailable(_)) => Err(Unopened::Busy),
            Err(_) => {
                self.holds = Some(Holds::default());
                Err(Unopened::Lost)
            }
        }
    }

    /// Nothing if there is no list.
    fn look(&self) -> Result<Option<Holds>, KeyError> {
        let mut holds = Holds::default();
        let list = self.keys.read(INDEX)?;
        let has_list = list.is_some();
        if let Some(list) = list {
            let list = std::str::from_utf8(&list).map_err(|_| KeyError::Rejected)?;
            holds.names = list.split_whitespace().map(str::to_owned).collect();
        }
        for one in &holds.names {
            let Some(found) = self.keys.read(&entry(one))? else {
                // The app ended before it was written, or after it was deleted.
                continue;
            };
            if let Ok(kept) = serde_json::from_slice::<Kept>(&found)
                && name(&kept).as_ref() == Some(one)
            {
                holds.accounts.insert(one.clone(), kept);
            }
        }
        if let Some(visit) = self.keys.read(VISIT)? {
            holds.visit = serde_json::from_slice(&visit).ok();
        }
        Ok((has_list || holds.visit.is_some()).then_some(holds))
    }

    /// False if these sign-ins last only until the app ends. Nothing is ever written
    /// anywhere else.
    pub fn write(&mut self, saved: &Saved) -> bool {
        if self.holds.is_none() {
            // Someone would rather sign in again than wait. What is there gets replaced.
            match self.look() {
                Ok(found) => self.holds = Some(found.unwrap_or_default()),
                Err(KeyError::Unavailable(_)) => {
                    let nothing = saved.accounts.is_empty() && saved.visit.is_none();
                    return nothing && !self.marked();
                }
                Err(_) => self.holds = Some(Holds::default()),
            }
        }
        let Some(mut holds) = self.holds.take() else {
            return false;
        };
        let done = self.put(saved, &mut holds);
        // Also what a failure left, so that the next call goes on from there.
        self.holds = Some(holds);
        done.is_ok()
    }

    /// The list always names every entry that is there, whenever the app ends. A name
    /// without an entry does no harm, but nobody would find an entry without a name.
    fn put(&self, saved: &Saved, holds: &mut Holds) -> Result<(), KeyError> {
        let wanted: Vec<_> = saved
            .accounts
            .iter()
            .filter_map(|kept| Some((name(kept)?, kept)))
            .collect();
        if wanted.len() > MOST {
            return Err(KeyError::Unavailable("too many accounts".into()));
        }
        if !wanted.is_empty() || saved.visit.is_some() {
            self.set_mark();
        }
        let mut names = holds.names.clone();
        let new = wanted.iter().map(|(name, _)| name);
        let new: Vec<_> = new.filter(|name| !names.contains(name)).cloned().collect();
        names.extend(new);
        self.list(names, holds)?;
        for (name, kept) in &wanted {
            if holds.accounts.get(name) != Some(*kept) {
                self.keep(&entry(name), kept)?;
                holds.accounts.insert(name.clone(), (*kept).clone());
            }
        }
        let gone = |name: &String| !wanted.iter().any(|(wanted, _)| wanted == name);
        for name in holds.names.iter().filter(|name| gone(name)) {
            self.keys.delete(&entry(name))?;
            holds.accounts.remove(name);
        }
        self.list(wanted.iter().map(|(name, _)| name.clone()).collect(), holds)?;
        if holds.visit != saved.visit {
            match &saved.visit {
                Some(visit) => self.keep(VISIT, visit)?,
                None => self.keys.delete(VISIT)?,
            }
            holds.visit.clone_from(&saved.visit);
        }
        if wanted.is_empty()
            && saved.visit.is_none()
            && let Some(mark) = &self.mark
        {
            let _ = fs::remove_file(mark);
        }
        Ok(())
    }

    fn list(&self, names: Vec<String>, holds: &mut Holds) -> Result<(), KeyError> {
        if holds.names == names {
            return Ok(());
        }
        if names.is_empty() {
            self.keys.delete(INDEX)?;
        } else {
            self.keys.write(INDEX, names.join(" ").as_bytes())?;
        }
        holds.names = names;
        Ok(())
    }

    fn keep(&self, name: &str, what: &impl serde::Serialize) -> Result<(), KeyError> {
        let text = serde_json::to_string(what).map_err(|_| KeyError::Rejected)?;
        let text = Secret::new(text);
        self.keys.write(name, text.expose().as_bytes())?;
        // Some services accept a secret and drop it.
        let kept = self.keys.read(name)?;
        if kept.is_some_and(|kept| kept[..] == *text.expose().as_bytes()) {
            Ok(())
        } else {
            Err(KeyError::Unavailable("the entry wasn't kept".into()))
        }
    }

    fn set_mark(&self) {
        if let Some(mark) = &self.mark
            && !mark.exists()
        {
            if let Some(folder) = mark.parent() {
                let _ = fs::create_dir_all(folder);
            }
            let _ = fs::write(mark, "");
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};

    use aulora_api_client::Origin;

    use super::*;
    use crate::fixtures::id;

    #[derive(Default)]
    struct Service {
        entries: BTreeMap<String, Vec<u8>>,
        /// Doesn't answer.
        locked: bool,
        /// Answers this many more calls that change something.
        left: Option<usize>,
    }

    /// A key store in memory. Clones are the same one.
    #[derive(Clone, Default)]
    pub(crate) struct Fake(Arc<Mutex<Service>>);

    impl Fake {
        fn change(&self, change: impl FnOnce(&mut Service)) -> Result<(), KeyError> {
            let mut service = self.0.lock().unwrap();
            let failed = || KeyError::Unavailable("not now".into());
            if service.locked || service.left == Some(0) {
                return Err(failed());
            }
            service.left = service.left.map(|left| left - 1);
            change(&mut service);
            Ok(())
        }
        pub(crate) fn lock(&self, locked: bool) {
            self.0.lock().unwrap().locked = locked;
        }
        pub(crate) fn names(&self) -> Vec<String> {
            self.0.lock().unwrap().entries.keys().cloned().collect()
        }
    }

    impl SecretVault for Fake {
        fn read(&self, name: &str) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, KeyError> {
            let service = self.0.lock().unwrap();
            if service.locked {
                return Err(KeyError::Unavailable("not now".into()));
            }
            Ok(service
                .entries
                .get(name)
                .cloned()
                .map(zeroize::Zeroizing::new))
        }
        fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
            assert!(secret.len() <= 2_560, "Windows takes no more");
            self.change(|service| {
                service.entries.insert(name.to_owned(), secret.to_vec());
            })
        }
        fn delete(&self, name: &str) -> Result<(), KeyError> {
            self.change(|service| {
                service.entries.remove(name);
            })
        }
    }

    fn kept(server: &str, user: &str) -> Kept {
        Kept {
            origin: Origin::parse(server).unwrap(),
            user: id(user),
            session: id("s1"),
            token: Secret::new(format!("token of {user}")),
            deleting: false,
            lapsed: None,
        }
    }

    fn saved(accounts: &[Kept]) -> Saved {
        Saved {
            accounts: accounts.to_vec(),
            visit: None,
        }
    }

    /// A file under `target` that is removed when the test ends.
    struct Mark(PathBuf);
    impl Mark {
        fn new(test: &str) -> Self {
            let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target");
            let mark = Self(folder.join(format!("mark-{test}-{}", std::process::id())));
            let _ = fs::remove_file(&mark.0);
            mark
        }
        fn vault(&self, keys: &Fake) -> Vault<Fake> {
            Vault::new(keys.clone(), Some(self.0.clone()))
        }
    }
    impl Drop for Mark {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn sign_ins_come_back_in_their_order_and_go_without_a_trace() {
        let (keys, mark) = (Fake::default(), Mark::new("order"));
        let mira = kept("https://chat.example.org", "mira");
        let theo = kept("https://chat.example.org", "theo");
        let other = kept("https://a.example.org", "mira");
        let all = saved(&[mira.clone(), theo.clone(), other.clone()]);
        assert!(mark.vault(&keys).write(&all));
        let mut vault = mark.vault(&keys);
        assert_eq!(vault.read(), Ok(all));
        // An entry of its own for each, and nothing in a name says whose it is.
        assert_eq!(keys.names().len(), 4);
        assert!(!keys.names().concat().contains("mira"));
        let newer = Kept {
            token: Secret::new("newer"),
            ..mira
        };
        let rest = saved(&[other, newer]);
        assert!(vault.write(&rest));
        assert_eq!(mark.vault(&keys).read(), Ok(rest));
        assert_eq!(keys.names().len(), 3, "nothing of Theo stays");
        assert!(vault.write(&Saved::default()));
        assert!(keys.names().is_empty() && !mark.0.exists());
        assert_eq!(mark.vault(&keys).read(), Ok(Saved::default()));
    }

    #[test]
    fn without_a_key_store_nobody_has_to_wait_for_one() {
        let (keys, mark) = (Fake::default(), Mark::new("none"));
        keys.lock(true);
        let mut vault = mark.vault(&keys);
        assert_eq!(vault.read(), Ok(Saved::default()));
        let mira = saved(&[kept("https://chat.example.org", "mira")]);
        assert!(!vault.write(&mira), "it lasts until the app ends");
        assert!(vault.write(&Saved::default()), "there is nothing to forget");
        assert!(!mark.0.exists());
    }

    #[test]
    fn a_locked_key_store_keeps_what_it_has() {
        let (keys, mark) = (Fake::default(), Mark::new("locked"));
        let mira = saved(&[kept("https://chat.example.org", "mira")]);
        assert!(mark.vault(&keys).write(&mira));
        keys.lock(true);
        let mut vault = mark.vault(&keys);
        assert_eq!(vault.read(), Err(Unopened::Busy));
        keys.lock(false);
        assert_eq!(vault.read(), Ok(mira));
        // Someone who would rather begin anew leaves nothing of the old ones.
        keys.lock(true);
        let mut vault = mark.vault(&keys);
        assert_eq!(vault.read(), Err(Unopened::Busy));
        keys.lock(false);
        let theo = saved(&[kept("https://chat.example.org", "theo")]);
        assert!(vault.write(&theo));
        assert_eq!(mark.vault(&keys).read(), Ok(theo));
        assert_eq!(keys.names().len(), 2);
    }

    #[test]
    fn an_emptied_or_damaged_key_store_says_so_once() {
        let (keys, mark) = (Fake::default(), Mark::new("emptied"));
        let mira = saved(&[kept("https://chat.example.org", "mira")]);
        assert!(mark.vault(&keys).write(&mira));
        keys.0.lock().unwrap().entries.clear();
        let mut vault = mark.vault(&keys);
        assert_eq!(vault.read(), Err(Unopened::Lost));
        assert!(vault.write(&mira));
        assert_eq!(mark.vault(&keys).read(), Ok(mira));
        for (name, entry) in &mut keys.0.lock().unwrap().entries {
            if name != INDEX {
                *entry = b"{".to_vec();
            }
        }
        assert_eq!(mark.vault(&keys).read(), Err(Unopened::Lost));
    }

    /// The app can end after any step.
    #[test]
    fn no_entry_is_ever_left_without_its_name() {
        let mira = kept("https://chat.example.org", "mira");
        let theo = kept("https://chat.example.org", "theo");
        let steps = [
            saved(std::slice::from_ref(&mira)),
            saved(&[theo]),
            Saved::default(),
        ];
        for calls in 0..12 {
            let (keys, mark) = (Fake::default(), Mark::new("steps"));
            keys.0.lock().unwrap().left = Some(calls);
            for step in &steps {
                mark.vault(&keys).write(step);
            }
            let entries = &keys.0.lock().unwrap().entries;
            let list = entries.get(INDEX).cloned().unwrap_or_default();
            let list = String::from_utf8(list).unwrap();
            for name in entries.keys().filter(|name| *name != INDEX) {
                let named = list.split(' ').any(|it| entry(it) == *name);
                assert!(named, "{name} after {calls} calls");
            }
        }
    }
}
