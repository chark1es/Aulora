//! What the 1.x app has left for 2.0: the workspaces that somebody had, what they wrote and
//! never sent, and what they chose for this device. `docs/rust-redesign/client-handoff.md` is the contract.
//!
//! **The files of 1.x are only read,** so somebody who goes back finds everything as it was.
//! The one exception is an account that somebody deletes: see [`Past::forget`].
//! What is done with is written down in a file of our own, which never has a word of a message.
//! Nothing here sends anything.
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use aulora_api::Id;
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod choices;
mod gone;
mod places;
mod read;

use choices::Choices;
use read::Found;
pub use {
    choices::{Part, Theme},
    gone::{Gone, Removal, remove},
    places::{Places, Store},
    read::{Elsewhere, State, Work, Workspace},
};

const FILE: &str = "from-1x.json";

/// Say this if [`Past::is_unreadable`].
pub const UNREADABLE: &str = "The earlier app left unsent messages that this version can’t read. \
    They are still on this device, in the earlier app’s folder.";

/// Say this if [`Past::is_older`].
pub const OLDER: &str = "It may also have messages that you never sent. This app can’t read them, \
    and they are still on this computer. To get them, install Aulora 1.9.2 over this app, open it \
    once, and then install this one again. Aulora 1.9.2 is at \
    github.com/chark1es/Aulora/releases/tag/v1.9.2.";

/// What our own file says.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    /// Those where nobody has signed in here. Read once: what 1.x changes later is its own.
    workspaces: Vec<Workspace>,
    /// Those that nobody can open here where they were. Read once, too.
    #[serde(default)]
    elsewhere: Vec<Elsewhere>,
    /// 1.x was here and left no list, because it was older than 1.9.2.
    unlisted: bool,
    /// The keys of what somebody has taken over, or doesn't want to see any more.
    #[serde(default)]
    done: BTreeSet<String>,
    /// The parts of the choices that 2.0 has taken over, or doesn't need.
    #[serde(default)]
    chosen: BTreeSet<String>,
    /// The accounts that were deleted, and of which 1.x still has something or can write
    /// something again.
    #[serde(default)]
    gone: Vec<Gone>,
}

/// What 1.x may still have of accounts that were deleted, for a thread that may wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leftovers {
    gone: Vec<Gone>,
    theirs: Option<PathBuf>,
    stores: Vec<Store>,
}

impl Leftovers {
    /// Removes it as far as that is possible, see [`Past::forget`]. Give the outcome to
    /// [`Past::removed`]. Never do this twice at once.
    pub fn remove(&self, runs: bool) -> Removal {
        if runs {
            return Removal::Later;
        }
        remove(&self.gone, self.theirs.as_deref(), &self.stores)
    }

    /// What to say of the outcome on a computer, where people can go to a folder themselves. If
    /// the store of 1.x stays for good, this says where it is.
    pub fn words(&self, how: Removal) -> Option<String> {
        let words = how.words()?;
        let places = places(&gone::parts(&self.stores));
        let (Removal::Shared, Some(places)) = (how, places) else {
            return Some(words.to_owned());
        };
        Some(format!(
            "{words} It can be in {places}. If nobody needs that any more, you can close the \
             earlier app and delete it yourself. {OTHERS}"
        ))
    }

    /// What to say if nobody can find out whether 1.x runs, since nothing is removed then: that
    /// something can still be there, and where, so that people can delete it themselves. Nothing
    /// if nothing is there.
    pub fn where_they_are(&self) -> Option<String> {
        // `migration/v1` has the files, and 1.x has nothing else in `migration`.
        let files = self.theirs.as_deref().and_then(Path::parent);
        let files = files.filter(|files| fs::symlink_metadata(files).is_ok());
        let mut all: Vec<PathBuf> = files.into_iter().map(Path::to_owned).collect();
        all.extend(gone::parts(&self.stores));
        let places = places(&all)?;
        Some(format!(
            "This app couldn’t find out whether the earlier Aulora app is running, so it removed \
             nothing of what that one may still have of this account. It tries again at its next \
             start. You can also close the earlier app and delete this yourself: {places}. \
             {OTHERS}"
        ))
    }
}

const OTHERS: &str = "What others kept with it on this computer goes too, such as messages that \
    they never sent.";

/// Each folder with the parts in it by their names, because files of 2.0 can be in the same one.
fn places(all: &[PathBuf]) -> Option<String> {
    let mut folders: Vec<(&Path, Vec<String>)> = vec![];
    for path in all {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            continue;
        };
        let name = name.to_string_lossy().into_owned();
        match folders.iter_mut().find(|(known, _)| *known == folder) {
            Some((_, names)) => names.push(name),
            None => folders.push((folder, vec![name])),
        }
    }
    let places = folders
        .iter()
        .map(|(folder, names)| format!("{}: {}", folder.display(), names.join(", ")));
    let places = places.collect::<Vec<_>>().join("; ");
    (!places.is_empty()).then_some(places)
}

pub struct Past {
    file: PathBuf,
    kept: Kept,
    work: Vec<Work>,
    unreadable: bool,
    /// The 1.x that was here never wrote its unsent messages down for us.
    older: bool,
    choices: Choices,
    /// The folder with 1.x's files, and what its web view keeps.
    theirs: Option<PathBuf>,
    stores: Vec<Store>,
}

impl Past {
    /// `folder` is one of our own. It reads the disk, so call it away from the interface.
    ///
    /// # Errors
    ///
    /// If our own file can't be written. Then the same is asked again at the next start.
    pub fn open(folder: &Path, places: &Places) -> io::Result<Self> {
        let file = folder.join(FILE);
        let theirs = places.data.as_ref().map(|data| data.join("migration/v1"));
        let work = theirs.as_deref().map_or(Found::Nothing, read::work);
        let unreadable = work == Found::Unreadable;
        let was_here = places.web.as_ref().is_some_and(|web| web.is_dir());
        let older = was_here && work == Found::Nothing;
        let mut past = Self {
            file,
            kept: Kept::default(),
            work: if let Found::Here(work) = work {
                work
            } else {
                vec![]
            },
            unreadable,
            older,
            choices: theirs.as_deref().map(choices::choices).unwrap_or_default(),
            theirs: theirs.clone(),
            stores: places.stores(),
        };
        let known = fs::read(&past.file).ok();
        let known: Option<Kept> = known.and_then(|text| serde_json::from_slice(&text).ok());
        let first = known.is_none();
        past.kept = known.unwrap_or_default();
        past.hide_gone();
        // Without a list it looks again: somebody can have gone back to 1.x, and that one
        // leaves a list once it has been updated.
        if !first && !past.kept.unlisted {
            return Ok(past);
        }
        let list = theirs.as_deref().map_or(Found::Nothing, read::workspaces);
        let found = match list {
            Found::Here(workspaces) => {
                past.kept.workspaces = workspaces.open;
                past.kept.elsewhere = workspaces.elsewhere;
                past.kept.unlisted = false;
                true
            }
            Found::Unreadable => {
                past.kept.unlisted = true;
                false
            }
            Found::Nothing => {
                past.kept.unlisted |= was_here || past.unreadable || !past.work.is_empty();
                false
            }
        };
        if first || found {
            past.hide_gone();
            past.save()?;
        }
        Ok(past)
    }

    /// Where somebody can sign in again. The one that was open last comes first.
    pub fn workspaces(&self) -> &[Workspace] {
        &self.kept.workspaces
    }

    /// Those that nobody can open here where they were. Say [`Elsewhere::words`] of each.
    pub fn elsewhere(&self) -> &[Elsewhere] {
        &self.kept.elsewhere
    }

    /// Somebody had workspaces, and nobody knows which.
    pub fn is_unlisted(&self) -> bool {
        self.kept.unlisted
    }

    /// 1.x was here before 1.9.2, and nobody has signed in since. What somebody never sent is
    /// then only in its own store, which only 1.x can read. Say [`OLDER`].
    pub fn is_older(&self) -> bool {
        self.older && self.kept.unlisted
    }

    /// Say [`UNREADABLE`].
    pub fn is_unreadable(&self) -> bool {
        self.unreadable
    }

    /// Everything unsent, whoever wrote it. Without anybody signed in it can only be copied.
    pub fn work(&self) -> impl Iterator<Item = &Work> {
        let done = &self.kept.done;
        self.work.iter().filter(|work| !done.contains(&work.key))
    }

    /// What this person wrote.
    pub fn work_of<'a>(&'a self, user: &'a Id) -> impl Iterator<Item = &'a Work> {
        self.work()
            .filter(move |work| work.user.as_ref() == Some(user))
    }

    /// What 1.x knew no owner of. It belongs to no account, whoever is signed in: say that, and
    /// let people only copy it.
    pub fn unowned(&self) -> impl Iterator<Item = &Work> {
        self.work().filter(|work| work.user.is_none())
    }

    fn waits(&self, part: Part) -> bool {
        !self.kept.chosen.contains(part.name())
    }

    /// How 1.x looked. This and the next two are nothing if nobody changed them there, and
    /// after [`Past::chosen`].
    pub fn theme(&self) -> Option<Theme> {
        self.choices.theme.filter(|_| self.waits(Part::Theme))
    }

    /// The settings for calls as 1.x wrote them, for `Settings::from_1x_voice` of
    /// `aulora-media`, which checks every value.
    /// Empty if there is a file that can't be read: then nobody knows whether this person had
    /// hidden their room, and has to ask before a camera shows it.
    pub fn voice(&self) -> Option<&str> {
        let voice = self.choices.voice.as_deref();
        voice.filter(|_| self.waits(Part::Voice))
    }

    /// Whether this person's room was blurred in calls, also after [`Past::chosen`]. 1.x says the
    /// same if they had a picture of their own there, which it keeps.
    pub fn was_blurred(&self) -> bool {
        let voice = self.choices.voice.as_deref();
        let voice = voice.and_then(|voice| serde_json::from_str::<Value>(voice).ok());
        voice.is_some_and(|voice| voice["backgroundEffect"] == "blur")
    }

    /// The sounds of notices and calls as 1.x wrote them, for `Sounds::of_1x` of
    /// `aulora-notices`, which checks every value.
    pub fn sounds(&self) -> Option<&Value> {
        let sounds = self.choices.sounds.as_ref();
        sounds.filter(|_| self.waits(Part::Sounds))
    }

    /// 2.0 has taken this over, or somebody has chosen something in 2.0 already, which always
    /// counts more. It is never offered again.
    ///
    /// # Errors
    ///
    /// If this can't be written down. It counts until the app ends.
    pub fn chosen(&mut self, part: Part) -> io::Result<()> {
        if self.kept.chosen.insert(part.name().to_owned()) {
            self.save()?;
        }
        Ok(())
    }

    /// Somebody is signed in there now. True if anything is different.
    ///
    /// # Errors
    ///
    /// If this can't be written down. It counts until the app ends.
    pub fn arrived(&mut self, address: &str) -> io::Result<bool> {
        let before = self.kept.clone();
        self.kept.workspaces.retain(|one| one.address != address);
        // Whoever has found one address knows how it goes.
        self.kept.unlisted = false;
        if self.kept == before {
            return Ok(false);
        }
        self.save().map(|()| true)
    }

    /// Somebody has taken this over, or doesn't want to see it any more. It stays in 1.x's file.
    ///
    /// # Errors
    ///
    /// The same.
    pub fn done(&mut self, key: &str) -> io::Result<()> {
        if self.kept.done.insert(key.to_owned()) {
            self.save()?;
        }
        Ok(())
    }

    /// Somebody has deleted this account from here. What this app offers of it is gone at once,
    /// and what 1.x has on the disk too, as far as that is possible. Nobody else loses anything.
    /// `runs` says whether 1.x is running: then it would write all of it again. Say
    /// [`Removal::words`]. It works on the disk, so call it away from the interface.
    ///
    /// Not for somebody who signs out, or whose session ends: they can come back.
    ///
    /// # Errors
    ///
    /// If this can't be written down. Then the next start knows nothing of it.
    pub fn forget(&mut self, user: &Id, address: &str, runs: bool) -> io::Result<Removal> {
        // First, in case the app ends meanwhile.
        let saved = self.leave(user, address);
        let how = self.remove_gone(runs)?;
        saved.map(|()| how)
    }

    /// The first half of [`Past::forget`]. It only writes our own file, and what 1.x has is in
    /// [`Past::leftovers`] from then on. For an app that can't give its `Past` away while a large
    /// store goes.
    ///
    /// # Errors
    ///
    /// The same. It counts until the app ends.
    pub fn leave(&mut self, user: &Id, address: &str) -> io::Result<()> {
        let gone = Gone::new(user.as_str(), address);
        if !self.kept.gone.contains(&gone) {
            self.kept.gone.push(gone);
        }
        self.hide_gone();
        self.save()
    }

    /// What 1.x may still have of deleted accounts. Look only after [`Past::returned`] for
    /// everybody who is signed in, as for [`Past::forget_again`].
    pub fn leftovers(&self) -> Option<Leftovers> {
        let gone = &self.kept.gone;
        (!gone.is_empty()).then(|| Leftovers {
            gone: gone.clone(),
            theirs: self.theirs.clone(),
            stores: self.stores.clone(),
        })
    }

    /// What came of [`Leftovers::remove`].
    ///
    /// # Errors
    ///
    /// If this can't be written down. Then the next start looks again, and finds nothing.
    pub fn removed(&mut self, leftovers: &Leftovers, how: Removal) -> io::Result<()> {
        if how != Removal::Done {
            return Ok(());
        }
        // Somebody can have deleted another account meanwhile.
        let gone = &mut self.kept.gone;
        gone.retain(|one| !leftovers.gone.contains(one));
        self.save()
    }

    /// Goes on with what [`Past::forget`] couldn't remove, and removes what 1.x has written
    /// again since then. Call it once after each start, away from the interface too, and only
    /// after [`Past::returned`] for everybody who is signed in: an account that was perhaps
    /// deleted can still be there, and would lose what is left.
    ///
    /// # Errors
    ///
    /// The same.
    pub fn forget_again(&mut self, runs: bool) -> io::Result<()> {
        self.remove_gone(runs).map(|_| ())
    }

    /// This person is signed in, so the account wasn't deleted after all, or it is there again.
    /// Nothing more of it is removed. Call it for each sign-in, like [`Past::arrived`].
    ///
    /// # Errors
    ///
    /// The same.
    pub fn returned(&mut self, user: &Id) -> io::Result<()> {
        let before = self.kept.gone.len();
        self.kept.gone.retain(|gone| !gone.is_user(user.as_str()));
        if self.kept.gone.len() == before {
            return Ok(());
        }
        self.save()
    }

    fn hide_gone(&mut self) {
        let gone = &self.kept.gone;
        self.work.retain(|work| {
            let user = work.user.as_ref();
            !user.is_some_and(|user| gone.iter().any(|gone| gone.is_user(user.as_str())))
        });
        self.kept
            .workspaces
            .retain(|one| !gone.iter().any(|gone| gone.is_address(&one.address)));
    }

    fn remove_gone(&mut self, runs: bool) -> io::Result<Removal> {
        let Some(leftovers) = self.leftovers() else {
            return Ok(Removal::Done);
        };
        let how = leftovers.remove(runs);
        self.removed(&leftovers, how)?;
        Ok(how)
    }

    fn save(&self) -> io::Result<()> {
        if let Some(folder) = self.file.parent() {
            fs::create_dir_all(folder)?;
        }
        let beside = self.file.with_extension("new");
        fs::write(&beside, serde_json::to_vec(&self.kept)?)?;
        fs::rename(&beside, &self.file)
    }
}

#[cfg(test)]
mod tests;
