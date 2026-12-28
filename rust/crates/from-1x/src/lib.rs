//! What the 1.x app has left for 2.0: the workspaces that somebody had, what they wrote and
//! never sent, and what they chose for this device. `docs/rust-redesign/client-handoff.md` is the contract.
//!
//! **The files of 1.x are only read,** so somebody who goes back finds everything as it was.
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
mod places;
mod read;

use choices::Choices;
use read::Found;
pub use {
    choices::{Part, Theme},
    places::Places,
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
}

pub struct Past {
    file: PathBuf,
    kept: Kept,
    work: Vec<Work>,
    unreadable: bool,
    /// The 1.x that was here never wrote its unsent messages down for us.
    older: bool,
    choices: Choices,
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
        };
        let known = fs::read(&past.file).ok();
        let known: Option<Kept> = known.and_then(|text| serde_json::from_slice(&text).ok());
        let first = known.is_none();
        past.kept = known.unwrap_or_default();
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
