//! Which sessions somebody has left on this device, until their sign-ins are gone from it too. The
//! key store can take a while for that, or not answer, and the app can end at any moment. Without
//! this, the next start would sign them in again.

use std::{
    collections::BTreeSet,
    fs::{self, File},
    io,
    path::PathBuf,
};

use aulora_api::Id;

use crate::{Do, Saved, Unopened, thread::Vault};

/// A folder with an empty file for each, by the session's ID. That says nothing about whose it is,
/// and opens nothing.
#[derive(Clone, Debug)]
pub struct Left(PathBuf);

impl Left {
    /// `folder` is private to the app, left out of backups, and for nothing else.
    pub fn new(folder: PathBuf) -> Self {
        Self(folder)
    }

    /// The disk has these once it returns true. It can wait for that, so never call it where
    /// something is drawn.
    pub(crate) fn note(&self, gone: &[Id]) -> bool {
        if gone.is_empty() {
            return true;
        }
        let write = |session: &Id| File::create(self.0.join(session.as_str()))?.sync_all();
        let written = fs::create_dir_all(&self.0).and_then(|()| gone.iter().try_for_each(write));
        // Not every system lets a folder be opened.
        let _ = File::open(&self.0).and_then(|folder| folder.sync_all());
        written.is_ok()
    }

    /// The same for an order on its way to whoever carries it out.
    pub fn note_order(&self, order: &Do) {
        if let Do::Keep { gone, .. } = order {
            // `keep` tries once more if it has to, and says what came of it.
            self.note(gone);
        }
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
    let mut saved = vault.read()?;
    let before = saved.accounts.len();
    let stays = |session: &str| !gone.contains(session);
    saved.accounts.retain(|kept| stays(kept.session.as_str()));
    if saved.accounts.len() == before || vault.write(&saved) {
        left.done(gone.iter().map(String::as_str));
    }
    Ok(saved)
}

/// Writes these down. `gone` are sessions that were there before. Says whether it is kept, and if
/// not, whether at least the next start knows who has left.
pub(crate) fn keep(vault: &mut impl Vault, saved: &Saved, gone: &[Id]) -> (bool, bool) {
    if vault.write(saved) {
        if let Some(left) = vault.left() {
            left.done(gone.iter().map(Id::as_str));
        }
        return (true, true);
    }
    // Without a folder this device never keeps a sign-in, so there is none to come back.
    (false, vault.left().is_none_or(|left| left.note(gone)))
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

    #[test]
    fn a_mark_stays_until_its_own_sign_in_is_gone() {
        let mut vault = vault("order");
        let order = leaves(&["s1"], &["s2", "s3"]);
        vault.left.note_order(&order);
        // Something older is written first, and still has it.
        assert_eq!(keep(&mut vault, &saved(&["s1", "s2"]), &[]), (true, true));
        assert_eq!(vault.left.all().unwrap().len(), 1);
        let Do::Keep { saved, gone, .. } = &order else {
            unreachable!()
        };
        assert_eq!(keep(&mut vault, saved, gone), (true, true));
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
        assert_eq!(keep(&mut vault, &saved(&["s2"]), &gone), (false, false));
        // Nobody knows who has left, so nobody is signed in by that.
        #[cfg(unix)]
        assert_eq!(recall(&mut vault), Err(Unopened::Busy));
        // The key store alone is enough.
        vault.stuck = false;
        assert_eq!(keep(&mut vault, &saved(&["s2"]), &gone), (true, true));
        fs::remove_file(&file).unwrap();
        // And so is the mark alone.
        vault.left = Left::new(file.clone());
        vault.stuck = true;
        assert_eq!(keep(&mut vault, &saved(&[]), &[id("s2")]), (false, true));
        assert_eq!(recall(&mut vault), Ok(saved(&[])));
        fs::remove_dir_all(&file).unwrap();
    }
}
