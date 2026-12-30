//! Which sessions somebody has left on this device, until their sign-ins are gone from it too. The
//! key store can take a while for that, or not answer, and the app can end at any moment. Without
//! this, the next start would sign them in again.

use std::{
    collections::BTreeSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use aulora_api::Id;

use crate::{Departed, Do, Saved, Unopened, thread::Vault};

/// Which sessions are signed in on this device, for another process of the same app that reads the
/// key store too. What it finds there can be older than what somebody has done since. So it takes
/// only those that are here as well. A folder that is missing or can't be read has none.
///
/// It is as empty of meaning as [`Left`].
#[derive(Clone, Debug)]
pub struct Here(PathBuf);

impl Here {
    /// `folder` is for nothing else, and both processes can reach it.
    pub fn new(folder: PathBuf) -> Self {
        Self(folder)
    }

    /// These sign-ins without those that aren't here any more.
    #[must_use]
    pub fn only(&self, mut saved: Saved) -> Saved {
        let is_here = |session: &str| self.0.join(session).is_file();
        saved.accounts.retain(|kept| is_here(kept.session.as_str()));
        saved
    }

    /// Once it returns, the disk has it.
    fn set(&self, saved: &Saved) {
        let accounts = saved.accounts.iter();
        let own = accounts.filter(|kept| kept.lapsed.is_none());
        let own: BTreeSet<String> = own.map(|kept| kept.session.as_str().to_owned()).collect();
        let there = names(&self.0);
        if own == there {
            return;
        }
        for session in there.difference(&own) {
            if fs::remove_file(self.0.join(session)).is_err() {
                // Rather nobody than somebody who has left.
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _ = fs::create_dir_all(&self.0);
        for session in own.difference(&there) {
            let _ = File::create(self.0.join(session));
        }
        sync(&self.0);
    }
}

fn names(folder: &Path) -> BTreeSet<String> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let names = files.filter_map(|file| file.file_name().into_string().ok());
    names.collect()
}

fn sync(folder: &Path) {
    // Not every system lets a folder be opened.
    let _ = File::open(folder).and_then(|folder| folder.sync_all());
}

/// A folder with an empty file for each, by the session's ID. That says nothing about whose it is,
/// and opens nothing.
#[derive(Clone, Debug)]
pub struct Left(PathBuf, Option<Here>);

impl Left {
    /// `folder` is private to the app, left out of backups, and for nothing else.
    pub fn new(folder: PathBuf) -> Self {
        Self(folder, None)
    }

    /// Also keeps `here` as it is, for another process.
    #[must_use]
    pub fn telling(self, here: Here) -> Self {
        Self(self.0, Some(here))
    }

    /// The disk has these once it returns true. It can wait for that, so never call it where
    /// something is drawn.
    pub(crate) fn note(&self, gone: &[Id]) -> bool {
        if gone.is_empty() {
            return true;
        }
        let write = |session: &Id| File::create(self.0.join(session.as_str()))?.sync_all();
        let written = fs::create_dir_all(&self.0).and_then(|()| gone.iter().try_for_each(write));
        sync(&self.0);
        written.is_ok()
    }

    /// The same for an order on its way to whoever carries it out.
    pub fn note_order(&self, order: &Do) {
        let Do::Keep { gone, saved, .. } = order else {
            return;
        };
        if let Some(here) = &self.1 {
            here.set(saved);
        }
        // `keep` tries once more if it has to, and says what came of it.
        self.note(gone);
    }

    /// An error means that nobody knows. That isn't the same as none.
    fn all(&self) -> io::Result<BTreeSet<String>> {
        let files = match fs::read_dir(&self.0) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
            files => files?,
        };
        let mut all = BTreeSet::new();
        for file in files {
            all.extend(file?.file_name().into_string().ok());
        }
        Ok(all)
    }

    fn done<'a>(&self, sessions: impl IntoIterator<Item = &'a str>) {
        for session in sessions {
            let _ = fs::remove_file(self.0.join(session));
        }
    }
}

/// The sign-ins without those that somebody has left. What is still there of them goes now.
pub(crate) fn recall(vault: &mut impl Vault) -> Result<Saved, Unopened> {
    let Some(left) = vault.left().cloned() else {
        return vault.read();
    };
    // Whoever has left must not come back, so without that nobody does for now.
    let gone = left.all().map_err(|_| Unopened::Busy)?;
    let read = vault.read();
    if let (Some(here), Err(Unopened::Lost)) = (&left.1, &read) {
        here.set(&Saved::default());
    }
    let mut saved = read?;
    let before = saved.accounts.len();
    let stays = |session: &str| !gone.contains(session);
    saved.accounts.retain(|kept| stays(kept.session.as_str()));
    if saved.accounts.len() == before || vault.write(&saved) {
        left.done(gone.iter().map(String::as_str));
    }
    if let Some(here) = &left.1 {
        here.set(&saved);
    }
    Ok(saved)
}

/// Writes these down. `gone` are sessions that were there before. Says whether those who stay are
/// kept, and what is still there of those who left.
pub(crate) fn keep(vault: &mut impl Vault, saved: &Saved, gone: &[Id]) -> (bool, Departed) {
    if vault.write(saved) {
        if let Some(left) = vault.left() {
            left.done(gone.iter().map(Id::as_str));
        }
        return (true, Departed::Gone);
    }
    // Some vaults give up all of it then, so that nobody comes back who has left. Others have what
    // they had before, and then nothing is wrong for whoever stays.
    let mut stay = saved.accounts.iter();
    let kept = !gone.is_empty() && stay.all(|kept| vault.has(&kept.session));
    let departed = if !gone.iter().any(|session| vault.has(session)) {
        Departed::Gone
    } else if vault.left().is_some_and(|left| left.note(gone)) {
        Departed::Noted
    } else {
        Departed::Unsure
    };
    (kept, departed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kept, fixtures::id};
    use aulora_api_client::{Origin, Secret};

    /// One that outlives the app, as the key store does.
    struct Slow {
        has: Saved,
        /// It doesn't delete anything now.
        stuck: bool,
        left: Left,
    }

    impl Vault for Slow {
        fn read(&mut self) -> Result<Saved, Unopened> {
            Ok(self.has.clone())
        }
        fn write(&mut self, saved: &Saved) -> bool {
            if !self.stuck {
                self.has = saved.clone();
            }
            !self.stuck
        }
        fn has(&self, session: &Id) -> bool {
            self.has
                .accounts
                .iter()
                .any(|kept| kept.session == *session)
        }
        fn left(&self) -> Option<&Left> {
            Some(&self.left)
        }
    }

    fn saved(sessions: &[&str]) -> Saved {
        let kept = |session: &&str| Kept {
            origin: Origin::parse("https://chat.example.org").unwrap(),
            user: id("mira"),
            session: id(session),
            token: Secret::new("t0ken"),
            deleting: false,
            lapsed: None,
        };
        Saved {
            accounts: sessions.iter().map(kept).collect(),
            visit: None,
        }
    }

    fn vault(test: &str) -> Slow {
        let name = format!("aulora-left-{test}-{}", std::process::id());
        Slow {
            has: saved(&["s1", "s2"]),
            stuck: false,
            left: Left::new(std::env::temp_dir().join(name)),
        }
    }

    fn leaves(sessions: &[&str], stays: &[&str]) -> Do {
        Do::Keep {
            ticket: 1,
            saved: saved(stays),
            gone: sessions.iter().map(|one| id(one)).collect(),
        }
    }

    #[test]
    fn whoever_has_left_isnt_signed_in_again_after_a_restart() {
        // The app ends before the key store has heard of it, or it doesn't answer.
        for stuck in [false, true] {
            let mut vault = vault(if stuck { "stuck" } else { "ends" });
            vault.left.note_order(&leaves(&["s1"], &["s2"]));
            vault.stuck = stuck;
            assert_eq!(recall(&mut vault), Ok(saved(&["s2"])));
            let still = if stuck { 1 } else { 0 };
            assert_eq!(vault.left.all().unwrap().len(), still);
            // Also the last one of all.
            vault.left.note_order(&leaves(&["s2"], &[]));
            assert_eq!(recall(&mut vault), Ok(saved(&[])));
            vault.stuck = false;
            assert_eq!(recall(&mut vault), Ok(saved(&[])));
            assert!(vault.has.accounts.is_empty() && vault.left.all().unwrap().is_empty());
            fs::remove_dir_all(&vault.left.0).unwrap();
        }
    }

    /// It reads the key store beside the app, which still has whoever has just left.
    #[test]
    fn another_process_takes_nobody_who_has_left() {
        let mut vault = vault("beside");
        let folder = vault.left.0.with_extension("here");
        let here = Here::new(folder.clone());
        assert_eq!(here.only(vault.has.clone()), saved(&[]), "nothing is said");
        vault.left = vault.left.clone().telling(here.clone());
        assert_eq!(recall(&mut vault), Ok(saved(&["s1", "s2"])));
        assert_eq!(here.only(vault.has.clone()), saved(&["s1", "s2"]));

        // The app ends here, before the key store has heard of it.
        vault.left.note_order(&leaves(&["s1"], &["s2"]));
        assert_eq!(vault.has, saved(&["s1", "s2"]));
        assert_eq!(here.only(vault.has.clone()), saved(&["s2"]));
        // The next start doesn't bring them back either, whatever the key store does.
        vault.stuck = true;
        assert_eq!(recall(&mut vault), Ok(saved(&["s2"])));
        assert_eq!(here.only(vault.has.clone()), saved(&["s2"]));

        // Somebody who has to sign in again hears nothing meanwhile.
        let mut over = saved(&["s2"]);
        over.accounts[0].lapsed = Some(crate::Lapsed {
            why: crate::Lapse::RanOut,
            name: "Ridge".into(),
        });
        vault.left.note_order(&Do::Keep {
            ticket: 2,
            saved: over,
            gone: vec![],
        });
        assert_eq!(here.only(vault.has.clone()), saved(&[]));
        fs::remove_dir_all(&vault.left.0).unwrap();
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_mark_stays_until_its_own_sign_in_is_gone() {
        let mut vault = vault("order");
        let order = leaves(&["s1"], &["s2", "s3"]);
        vault.left.note_order(&order);
        // Something older is written first, and still has it.
        assert_eq!(
            keep(&mut vault, &saved(&["s1", "s2"]), &[]),
            (true, Departed::Gone)
        );
        assert_eq!(vault.left.all().unwrap().len(), 1);
        let Do::Keep { saved, gone, .. } = &order else {
            unreachable!()
        };
        assert_eq!(keep(&mut vault, saved, gone), (true, Departed::Gone));
        assert!(vault.left.all().unwrap().is_empty());
        // The same person has signed in once more, which is another session.
        assert_eq!(recall(&mut vault).as_ref(), Ok(saved));
        fs::remove_dir_all(&vault.left.0).unwrap();
    }

    /// The disk is full or can't be reached, and the key store doesn't answer either.
    #[test]
    fn a_mark_that_cannot_be_written_or_read_is_no_silent_success() {
        let mut vault = vault("blocked");
        // Nothing can be made below a file.
        let file = vault.left.0.clone();
        fs::write(&file, "").unwrap();
        vault.left = Left::new(file.join("signed-out"));
        let gone = [id("s1")];
        vault.stuck = true;
        let stays = saved(&["s2"]);
        assert_eq!(keep(&mut vault, &stays, &gone), (true, Departed::Unsure));
        // Nobody knows who has left, so nobody is signed in by that.
        #[cfg(unix)]
        assert_eq!(recall(&mut vault), Err(Unopened::Busy));
        // The key store alone is enough.
        vault.stuck = false;
        assert_eq!(
            keep(&mut vault, &saved(&["s2"]), &gone),
            (true, Departed::Gone)
        );
        fs::remove_file(&file).unwrap();
        // And so is the mark alone.
        vault.left = Left::new(file.clone());
        vault.stuck = true;
        let last = keep(&mut vault, &saved(&[]), &[id("s2")]);
        assert_eq!(last, (true, Departed::Noted));
        assert_eq!(recall(&mut vault), Ok(saved(&[])));
        fs::remove_dir_all(&file).unwrap();
    }

    /// A phone's vault deletes its file then, because that could bring somebody back.
    #[test]
    fn a_vault_that_gave_up_everything_loses_those_who_stay() {
        let mut vault = vault("gives-up");
        vault.stuck = true;
        vault.has = saved(&[]);
        let came = keep(&mut vault, &saved(&["s2"]), &[id("s1")]);
        assert_eq!(came, (false, Departed::Gone));
        // And somebody new isn't in it, whoever has left before.
        vault.has = saved(&["s1", "s2"]);
        let came = keep(&mut vault, &saved(&["s2", "s3"]), &[id("s1")]);
        assert_eq!(came, (false, Departed::Noted));
        assert_eq!(
            keep(&mut vault, &saved(&["s2", "s3"]), &[]),
            (false, Departed::Gone)
        );
        fs::remove_dir_all(&vault.left.0).unwrap();
    }
}
