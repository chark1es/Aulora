//! Pictures, pages and whole files on their way to the phone. An app loads them like the files
//! of messages: under a number, part after part.

use std::collections::BTreeMap;

use aulora_api::Id;
use aulora_drive::{Leaving, Part, To};

use crate::{files, pictures::What};

/// The numbers of messages begin at one, and never get here.
const FIRST: u64 = 1 << 62;

const GONE: &str = "This file is gone, or you can’t see it any more.";

/// Whether this number is one of those here.
pub(crate) fn is_load(number: u64) -> bool {
    number >= FIRST
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum State {
    /// The shared state brings it. The number is of the last part, until the app has written it.
    Coming(Option<u64>),
    /// A page is asked for with this ticket.
    Fetching(u64),
    /// A page whose address has ended, until there is a new one.
    Waiting,
}

#[derive(Debug)]
pub(super) struct Load {
    pub what: What,
    /// The longest side of a picture, in pixels.
    pub side: u32,
    pub state: State,
    /// How often there was no address for it.
    pub tries: u8,
    /// Where a page was asked for last.
    pub path: String,
    /// The server gave nothing under this address any more.
    pub refused: Option<String>,
}

#[derive(Default)]
pub(super) struct Loads {
    all: BTreeMap<u64, Load>,
    last: u64,
}

impl Loads {
    pub fn add(&mut self, what: What, side: u32, state: State) -> u64 {
        self.last += 1;
        let number = FIRST + self.last;
        let load = Load {
            what,
            side,
            state,
            tries: 0,
            path: String::new(),
            refused: None,
        };
        self.all.insert(number, load);
        number
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn get_mut(&mut self, number: u64) -> Option<&mut Load> {
        self.all.get_mut(&number)
    }

    pub fn remove(&mut self, number: u64) -> Option<Load> {
        self.all.remove(&number)
    }

    pub fn fetched(&self, ticket: u64) -> Option<u64> {
        let mut all = self.all.iter();
        let own = all.find(|(_, load)| load.state == State::Fetching(ticket));
        own.map(|(number, _)| *number)
    }

    /// Pages of this file that wait for a new address.
    pub fn waiting(&self, file: &Id) -> Vec<u64> {
        let waits = |load: &Load| {
            let is_own = matches!(&load.what, What::Page(own, ..) if own == file);
            is_own && load.state == State::Waiting
        };
        let all = self.all.iter().filter(|(_, load)| waits(load));
        all.map(|(number, _)| *number).collect()
    }

    /// A part that the app has to take, unless nobody waits for it any more.
    pub fn arrived(&mut self, part: Part) -> Option<files::Part> {
        let To::View(number) = part.to else {
            return None;
        };
        let load = self.all.get_mut(&number)?;
        load.state = State::Coming(Some(part.load));
        if part.is_last {
            self.all.remove(&number);
        }
        Some(files::Part {
            load: number,
            from: part.from,
            bytes: Ok(part.bytes),
            is_last: part.is_last,
        })
    }

    /// Those that don't come any more, and why.
    pub fn lost(&self, going: &[Leaving]) -> Vec<(u64, String)> {
        let coming = |(number, load): (&u64, &Load)| {
            if !matches!(load.state, State::Coming(_)) {
                return None;
            }
            let own = going.iter().find(|own| own.to == To::View(*number));
            let why = match own {
                Some(own) => own.failed.clone()?,
                None => GONE.to_owned(),
            };
            Some((*number, why))
        };
        self.all.iter().filter_map(coming).collect()
    }
}
