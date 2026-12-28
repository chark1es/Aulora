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
use aulora_client_files::rights::{Allowed, Rights};

use crate::{
    Act, Say,
    hub::{Acted, Hub, OFFLINE},
};

const NO_NAME: &str = "Enter a name.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Rename(String),
    Move(FilePlace),
    /// Everybody but its owner who may use it wherever it is.
    Share(Vec<Person>),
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
            Self::Share(_) => rights.share(),
            Self::Delete => rights.delete(),
            Self::Undelete => rights.undelete(),
        }
    }

    fn act(self, file: Id) -> Act {
        match self {
            Self::Rename(name) => Rename { file, name }.into(),
            Self::Move(place) => Move { file, place }.into(),
            Self::Share(people) => Share { file, people }.into(),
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

    pub fn start(&mut self, hub: &mut Hub, file: &Id, known: Option<&File>, change: Change) -> u64 {
        let change = match change {
            Change::Rename(name) => Change::Rename(name.trim().to_owned()),
            other => other,
        };
        let refused = if change == Change::Rename(String::new()) {
            Some(NO_NAME.to_owned())
        } else if !hub.is_online() {
            Some(OFFLINE.to_owned())
        } else {
            let allowed = known.map_or(Ok(()), |file| change.allowed(file, &hub.me));
            allowed.err().map(|why| why.message().to_owned())
        };
        if let Some(why) = refused {
            let act = hub.number();
            let result = Err(why);
            hub.say(Say::Acted { act, result });
            return act;
        }
        let acted = Acted::Change {
            file: file.clone(),
            change: change.clone(),
        };
        let act = hub.change(change.clone().act(file.clone()), acted);
        self.going.insert(act, (file.clone(), change));
        act
    }

    pub fn done(&mut self, hub: &mut Hub, act: u64, result: Result<(), &Failure>) {
        self.going.remove(&act);
        let result = result.map_err(|why| why.message.clone());
        hub.say(Say::Acted { act, result });
    }
}
