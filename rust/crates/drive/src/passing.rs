//! Pictures, films and the like that are here already, before somebody new can read them. The server looks at the
//! file first. If any version of it says where it was taken, or could, the person is asked, and
//! until they have answered nothing changes. What is asked, `aulora-client-files` says.

use std::collections::BTreeMap;

use aulora_api::{
    Failure, Id,
    files::{CopyClean, File, FilePlace, Format, GetTells, Told},
};
use aulora_client_files::{
    conflict::name_beside,
    save::Work,
    sharing::{Ask, Take, ask},
};

use crate::{
    Change, Say, google,
    hub::{Asked, Hub, NO_CHANCE, OFFLINE, is_gone},
    saves::Saves,
    words::refusal,
};

const UNSEEN: &str = "Nothing was shared, because nobody could look at this file.";
const NO_NAME: &str = "Give the file a name first.";

pub(crate) struct Passing {
    pub file: Id,
    /// As far as this device knows it.
    format: Format,
    pub change: Change,
    /// Nothing while the server looks.
    told: Option<Told>,
}

impl Passing {
    /// So many versions the server has looked at. It lets nobody new read any other one.
    pub fn looked(&self) -> Option<i64> {
        self.told.as_ref().map(|told| told.versions)
    }

    /// What the others get instead of the file: a copy that says nothing and has no past.
    pub fn copy(&self, hub: &Hub, file: &File) -> Result<Work, String> {
        let name = file.name.clone().ok_or(NO_NAME)?;
        let (name, place, seen, mut people) = match &self.change {
            Change::Move(place) => {
                let people = file.people.clone();
                (name, place.clone(), people.clone(), people)
            }
            // It lies beside the first one, so it is called something else. If that is in a
            // channel, nobody there needs both.
            Change::Share { seen, people } => (
                name_beside(&name, "copy"),
                FilePlace::Private,
                seen.clone(),
                people.clone(),
            ),
            Change::Rename(_) | Change::Delete | Change::Undelete => {
                return Err(UNSEEN.into());
            }
        };
        // Whoever makes it owns it.
        people.retain(|person| person.user != hub.me);
        let revision = self.told.as_ref().map(|told| told.revision);
        Ok(Work::CopyClean(CopyClean {
            file: self.file.clone(),
            revision: revision.ok_or(UNSEEN)?,
            copy: hub.new_id().ok_or(NO_CHANCE)?,
            once: google::once(hub)?,
            name,
            place,
            seen,
            people,
        }))
    }
}

/// By the number of the change.
#[derive(Default)]
pub(crate) struct Passings {
    all: BTreeMap<u64, Passing>,
}

/// Somebody has saved another version since the server looked, and nobody knows what that says.
fn is_old(told: &Told, newest: Option<i64>) -> bool {
    newest.is_some_and(|newest| newest > told.revision)
}

impl Passings {
    pub fn file(&self, act: u64) -> Option<&Id> {
        self.all.get(&act).map(|passing| &passing.file)
    }

    /// The changes of a file that the server looks at.
    pub fn of<'a>(&'a self, file: &'a Id) -> impl Iterator<Item = &'a Change> + 'a {
        let own = self.all.values().filter(move |one| one.file == *file);
        own.filter(|one| one.told.is_none()).map(|one| &one.change)
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn is_looking(&self, act: u64) -> bool {
        self.all.get(&act).is_some_and(|one| one.told.is_none())
    }

    pub fn asks(&self, act: u64) -> Option<Ask> {
        let passing = self.all.get(&act)?;
        ask(passing.told.as_ref()?, passing.format)
    }

    /// `known` is the file, if this device knows it.
    pub fn look(
        &mut self,
        hub: &mut Hub,
        act: u64,
        file: &Id,
        known: Option<&File>,
        change: Change,
    ) {
        let passing = Passing {
            file: file.clone(),
            format: known.map_or(Format::Other, |known| known.format),
            change,
            told: None,
        };
        self.all.insert(act, passing);
        self.again(hub, act);
    }

    fn again(&mut self, hub: &mut Hub, act: u64) {
        if let Some(passing) = self.all.get_mut(&act) {
            passing.told = None;
            let file = passing.file.clone();
            hub.send(GetTells { file }, Asked::Tells(act));
        }
    }

    /// The server has looked. Gives the change back if it can go as it is. `newest` is the
    /// file's current version, as far as this device knows.
    pub fn told(
        &mut self,
        hub: &mut Hub,
        act: u64,
        answer: Result<Told, Failure>,
        newest: Option<i64>,
    ) -> Option<Passing> {
        // Somebody can have given it up meanwhile.
        let passing = self.all.get_mut(&act)?;
        match answer {
            Ok(told) if is_old(&told, newest) => self.again(hub, act),
            Ok(told) if ask(&told, passing.format).is_some() => {
                passing.told = Some(told);
                hub.say(Say::Asks(act));
            }
            Ok(told) => {
                passing.told = Some(told);
                return self.all.remove(&act);
            }
            Err(why) => {
                self.all.remove(&act);
                let why = if is_gone(&why) {
                    refusal(&why)
                } else {
                    format!("{UNSEEN} {}", why.message)
                };
                Saves::refused(hub, act, why);
            }
        }
        None
    }

    /// Gives the change back if something happens now.
    pub fn answer(
        &mut self,
        hub: &mut Hub,
        act: u64,
        take: Take,
        newest: Option<i64>,
    ) -> Option<Passing> {
        if take == Take::Leave {
            self.all.remove(&act);
            return None;
        }
        let answers = self.asks(act)?.answers;
        // One that wasn't offered changes nothing.
        answers.iter().find(|(own, _)| *own == take)?;
        if !hub.is_online() {
            // The question stays.
            hub.tell(OFFLINE);
            return None;
        }
        let told = self.all.get(&act)?.told.as_ref()?;
        if is_old(told, newest) {
            self.again(hub, act);
            return None;
        }
        self.all.remove(&act)
    }

    /// Nobody here may see this file any more.
    pub fn lose(&mut self, hub: &mut Hub, file: &Id, why: &str) {
        for (act, _) in self.all.extract_if(.., |_, one| one.file == *file) {
            Saves::refused(hub, act, why.into());
        }
    }

    pub fn all_gone(&mut self) {
        self.all.clear();
    }
}
