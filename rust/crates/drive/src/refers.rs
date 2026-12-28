//! Files that something else leads to, such as a card with a link. Whoever shows the link wants
//! to say what the file is called, and only the files know whether this person may see that.

use std::collections::BTreeMap;

use aulora_api::{
    Id,
    files::{File, Open},
};

use crate::{
    Say,
    hub::{Asked, Hub},
};

/// What there is to say about such a file.
#[derive(Clone, Debug, PartialEq)]
pub enum Referred {
    /// Nobody has said yet. It stays like this without a connection.
    Loading,
    Here(Box<File>),
    /// Deleted, or not for this person. The two are never told apart.
    Gone,
}

struct Refer {
    is: Referred,
    /// Since the connection is there.
    asked: bool,
}

#[derive(Default)]
pub(crate) struct Refers {
    all: BTreeMap<Id, Refer>,
}

impl Refers {
    pub fn get(&self, file: &Id) -> Option<&Referred> {
        self.all.get(file).map(|one| &one.is)
    }

    /// Asks once for each connection, however often it is called.
    pub fn need(&mut self, hub: &mut Hub, file: &Id) {
        let one = self.all.entry(file.clone()).or_insert(Refer {
            is: Referred::Loading,
            asked: false,
        });
        if hub.is_online() && !std::mem::replace(&mut one.asked, true) {
            let file = file.clone();
            hub.ask(Open { file: file.clone() }, Asked::Referred(file));
        }
    }

    fn set(&mut self, hub: &mut Hub, file: &Id, is: Referred) {
        if let Some(one) = self.all.get_mut(file)
            && one.is != is
        {
            one.is = is;
            hub.say(Say::Referred(file.clone()));
        }
    }

    /// The file was seen, for whatever reason.
    pub fn learn(&mut self, hub: &mut Hub, file: &File) {
        let is = match file.deleted_at {
            Some(_) => Referred::Gone,
            None => Referred::Here(Box::new(file.clone())),
        };
        self.set(hub, &file.id, is);
    }

    pub fn lose(&mut self, hub: &mut Hub, file: &Id) {
        self.set(hub, file, Referred::Gone);
    }

    /// Its access can have ended meanwhile. Only what is still shown is asked for again.
    pub fn online(&mut self, hub: &mut Hub) {
        for (file, one) in &mut self.all {
            one.asked = false;
            hub.say(Say::Referred(file.clone()));
        }
    }

    pub fn all_gone(&mut self) {
        self.all.clear();
    }
}
