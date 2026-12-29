//! What someone changes about a file: its name, its place, who may use it, and whether it is
//! there at all. Its content is another matter, see `file` and `saves`.
//!
//! These need a connection. Without one they are refused at once, because nobody can say what
//! the file is like by the time that there is one again.

use std::collections::BTreeMap;

use aulora_api::{
    Failure, Id,
    files::{Delete, File, FilePlace, Move, Person, Rename, Share, Undelete},
};
use aulora_client_files::{
    rights::{Allowed, Rights},
    sharing::{is_looked_at, opens},
};

use crate::{
    Act, Say,
    hub::{Acted, Hub, OFFLINE},
};

const NO_NAME: &str = "Enter a name.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Rename(String),
    Move(FilePlace),
    /// Everybody but its owner who may use it wherever it is, and who that was when somebody
    /// decided this. The server takes no list that was made of an older one.
    Share {
        seen: Vec<Person>,
        people: Vec<Person>,
    },
    /// It can be brought back for 30 days.
    Delete,
    Undelete,
}

impl Change {
    /// Whether this person may do it, as far as this device knows. The server checks again.
    pub fn allowed(&self, file: &File, me: &Id) -> Allowed {
        let rights = Rights { file, user: me };
        match self {
            Self::Rename(_) => rights.rename(),
            Self::Move(place) => rights.move_to(place),
            Self::Share { .. } => rights.share(),
            Self::Delete => rights.delete(),
            Self::Undelete => rights.undelete(),
        }
    }

    /// Whether somebody could read a picture, a film or the like after it who can't now. Also if nobody knows.
    pub(crate) fn opens(&self, file: Option<&File>) -> bool {
        let (place, people) = match self {
            Self::Move(place) => (Some(place), None),
            Self::Share { people, .. } => (None, Some(people)),
            Self::Rename(_) | Self::Delete | Self::Undelete => return false,
        };
        let Some(file) = file else {
            return place != Some(&FilePlace::Private);
        };
        let people = people.unwrap_or(&file.people);
        is_looked_at(file.format) && opens(file, place.unwrap_or(&file.place), people)
    }

    /// `looked` is how many versions there were when the server looked at them.
    fn act(self, file: Id, looked: Option<i64>) -> Act {
        match self {
            Self::Rename(name) => Rename { file, name }.into(),
            Self::Move(place) => Move {
                file,
                place,
                looked,
            }
            .into(),
            Self::Share { seen, people } => Share {
                file,
                seen,
                people,
                looked,
            }
            .into(),
            Self::Delete => Delete { file }.into(),
            Self::Undelete => Undelete { file }.into(),
        }
    }
}

/// Changes on their way.
#[derive(Default)]
pub(crate) struct Changes {
    going: BTreeMap<u64, (Id, Change)>,
}

impl Changes {
    /// What is on its way for a file, the first one first. Say so beside it.
    pub fn of<'a>(&'a self, file: &'a Id) -> impl Iterator<Item = &'a Change> + 'a {
        let own = self.going.values().filter(move |(of, _)| of == file);
        own.map(|(_, change)| change)
    }

    pub fn is_empty(&self) -> bool {
        self.going.is_empty()
    }

    /// Why it isn't even tried.
    pub fn refusal(hub: &Hub, known: Option<&File>, change: &Change) -> Option<String> {
        if matches!(change, Change::Rename(name) if name.trim().is_empty()) {
            Some(NO_NAME.to_owned())
        } else if !hub.is_online() {
            Some(OFFLINE.to_owned())
        } else {
            let allowed = known.map_or(Ok(()), |file| change.allowed(file, &hub.me));
            allowed.err().map(|why| why.message().to_owned())
        }
    }

    /// `act` is the number that whoever asked for it knows.
    pub fn start(
        &mut self,
        hub: &mut Hub,
        act: u64,
        file: &Id,
        known: Option<&File>,
        (change, looked): (Change, Option<i64>),
    ) {
        if let Some(why) = Self::refusal(hub, known, &change) {
            let result = Err(why);
            return hub.say(Say::Acted { act, result });
        }
        let change = match change {
            Change::Rename(name) => Change::Rename(name.trim().to_owned()),
            other => other,
        };
        let acted = Acted::Change {
            own: act,
            file: file.clone(),
            change: change.clone(),
        };
        hub.change(change.clone().act(file.clone(), looked), acted);
        self.going.insert(act, (file.clone(), change));
    }

    pub fn done(&mut self, hub: &mut Hub, act: u64, result: Result<(), &Failure>) {
        self.going.remove(&act);
        let result = result.map_err(|why| why.message.clone());
        hub.say(Say::Acted { act, result });
    }
}
