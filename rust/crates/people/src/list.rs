//! Lists of members: all of them in their sections, or those whose name fits. The server sorts
//! them and gives them a page at a time, so a large workspace opens as fast as a small one.

use std::collections::BTreeSet;

use aulora_account::{Accounts, Do, Now, read};
use aulora_api::{
    Failure, Id,
    people::{After, Directory, Person, Section, SectionCount, Sections},
};

use crate::people::{NEWER, pause};

/// How long someone has to stop typing before the server is asked.
const SETTLE: u64 = 250;
/// People come and go all the time. So long after the first of them the list is read again.
const GATHER: u64 = 2_000;
/// So many are read before anything is shown, if there are as many.
const FIRST: usize = 60;

/// Each has its own search and its own place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Of {
    /// Everybody, in sections.
    Members,
    /// To choose some of them, by name.
    Choice,
    /// What a search across the workspace finds among them. See
    /// [`People::find`](crate::People::find).
    Found,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Listed<'a> {
    pub groups: Vec<Group<'a>>,
    /// Nothing has come yet.
    pub loading: bool,
    /// It can be another by now, because nobody could ask again.
    pub old: bool,
    pub problem: Option<&'a str>,
    /// The list goes on. See [`People::more`](crate::People::more).
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group<'a> {
    pub section: &'a Section,
    /// How many are in it, also those that aren't here yet. Nothing for what a search found.
    pub count: Option<i64>,
    pub people: Vec<&'a Person>,
}

struct Part {
    section: Section,
    count: Option<i64>,
    people: Vec<Id>,
    /// Where it goes on.
    after: Option<After>,
    is_whole: bool,
}

impl Part {
    fn new(section: Section, count: Option<i64>) -> Self {
        Self {
            section,
            count,
            people: vec![],
            after: None,
            is_whole: false,
        }
    }
}

/// What a newer list has so far.
enum Fresh {
    /// Which sections there are.
    Asking,
    Parts(Vec<Part>),
}

pub(crate) struct List {
    views: usize,
    name: String,
    /// What someone types, until they stop.
    typed: Option<(String, u64)>,
    parts: Option<Vec<Part>>,
    /// It takes the place of `parts` once it is as long, so that nobody loses their place.
    fresh: Option<Fresh>,
    ticket: Option<u64>,
    /// Someone wants to see more of it.
    adds: bool,
    dirty: bool,
    again: Option<u64>,
    problem: Option<String>,
}

fn count(parts: &[Part]) -> usize {
    parts.iter().map(|part| part.people.len()).sum()
}

/// Adds a page to the first part that isn't whole. Someone who moved meanwhile stands only
/// where they were first.
fn add(parts: &mut [Part], found: Vec<Id>, next: Option<After>) {
    let here: BTreeSet<Id> = parts
        .iter()
        .flat_map(|p| p.people.iter().cloned())
        .collect();
    if let Some(part) = parts.iter_mut().find(|part| !part.is_whole) {
        let new = found.into_iter().filter(|user| !here.contains(user));
        part.people.extend(new);
        part.is_whole = next.is_none();
        part.after = next;
    }
}

impl Default for List {
    fn default() -> Self {
        Self {
            views: 0,
            name: String::new(),
            typed: None,
            parts: None,
            fresh: None,
            ticket: None,
            adds: false,
            dirty: true,
            again: None,
            problem: None,
        }
    }
}

impl List {
    /// One that looks for this name from the start.
    pub fn named(name: &str) -> Self {
        Self {
            views: 1,
            name: name.to_owned(),
            ..Self::default()
        }
    }

    pub fn open(&mut self) {
        self.views += 1;
    }

    /// False once nobody looks at it any more.
    pub fn close(&mut self) -> bool {
        self.views = self.views.saturating_sub(1);
        self.views > 0
    }

    /// What someone looks for now, as they typed it.
    pub fn name(&self) -> &str {
        let typed = self.typed.as_ref().map(|(name, _)| name.as_str());
        typed.unwrap_or(&self.name)
    }

    pub fn search(&mut self, name: &str, now: Now) {
        self.typed = Some((name.to_owned(), now.ticks + SETTLE));
    }

    pub fn more(&mut self) {
        self.adds = self.has_more();
    }

    fn has_more(&self) -> bool {
        self.parts.iter().flatten().any(|part| !part.is_whole)
    }

    /// Someone in it came, went or is called something else.
    pub fn stir(&mut self, now: Now) {
        self.dirty = true;
        self.again.get_or_insert(now.ticks + GATHER);
    }

    /// Nobody knows what happened meanwhile.
    pub fn doubt(&mut self) {
        self.dirty = true;
        self.again = None;
        self.fresh = None;
        self.ticket = None;
    }

    /// Nothing in it may be seen any more. Its views stay open.
    pub fn clear(&mut self) {
        *self = Self {
            views: self.views,
            ..Self::default()
        };
    }

    pub fn remove(&mut self, user: &Id) {
        let fresh = match &mut self.fresh {
            Some(Fresh::Parts(parts)) => parts.as_mut_slice(),
            _ => &mut [],
        };
        for part in self.parts.iter_mut().flatten().chain(fresh) {
            let before = part.people.len();
            part.people.retain(|other| other != user);
            if part.people.len() < before
                && let Some(count) = &mut part.count
            {
                *count -= 1;
            }
        }
    }

    pub fn has(&self, user: &Id) -> bool {
        let mut parts = self.parts.iter().flatten();
        parts.any(|part| part.people.contains(user))
    }

    pub fn wake(&self) -> Option<u64> {
        let again = self.again.filter(|_| self.dirty && self.ticket.is_none());
        let typed = self.typed.as_ref().map(|(_, at)| *at);
        again.into_iter().chain(typed).min()
    }

    /// Asks for whatever is missing, one question at a time.
    pub fn ask(&mut self, of: Of, accounts: &mut Accounts, number: u64, now: Now) -> Vec<Do> {
        if let Some((name, _)) = self.typed.take_if(|(_, at)| *at <= now.ticks) {
            let is_other = name.trim() != self.name.trim();
            self.name = name;
            if is_other {
                self.parts = None;
                self.adds = false;
                self.problem = None;
                self.doubt();
            }
        }
        if self.ticket.is_some() {
            return vec![];
        }
        if self.fresh.is_none() && self.dirty && self.again.is_none_or(|at| at <= now.ticks) {
            self.dirty = false;
            self.again = None;
            let is_split = of == Of::Members && self.name.trim().is_empty();
            self.fresh = Some(if is_split {
                Fresh::Asking
            } else {
                Fresh::Parts(vec![Part::new(Section::All, None)])
            });
        }
        let asked = match &self.fresh {
            Some(Fresh::Asking) => accounts.ask(number, &Sections {}),
            Some(Fresh::Parts(parts)) => self.ask_page(parts, accounts, number),
            None if self.adds => {
                let parts = self.parts.as_deref().unwrap_or_default();
                self.ask_page(parts, accounts, number)
            }
            None => None,
        };
        let Some((ticket, dos)) = asked else {
            return vec![];
        };
        self.ticket = Some(ticket);
        dos
    }

    fn ask_page(
        &self,
        parts: &[Part],
        accounts: &mut Accounts,
        number: u64,
    ) -> Option<(u64, Vec<Do>)> {
        let part = parts.iter().find(|part| !part.is_whole)?;
        let name = self.name.trim();
        let question = Directory {
            section: part.section.clone(),
            search: (!name.is_empty()).then(|| name.to_owned()),
            after: part.after.clone(),
        };
        accounts.ask(number, &question)
    }

    /// The people in the answer, if it was one to this list.
    pub fn answered(
        &mut self,
        ticket: u64,
        answer: &Result<String, Failure>,
        now: Now,
    ) -> Option<Vec<Person>> {
        self.ticket.take_if(|own| *own == ticket)?;
        let text = match answer {
            Ok(text) => text,
            Err(failure) => {
                self.problem = Some(failure.message.clone());
                self.fresh = None;
                self.adds = false;
                if let Some(after) = pause(failure) {
                    self.dirty = true;
                    self.again = Some(now.ticks + after);
                }
                return Some(vec![]);
            }
        };
        let is_first = matches!(self.fresh, Some(Fresh::Asking));
        let found = if is_first {
            read::<Sections>(text).map(|counts| {
                let part = |one: SectionCount| Part::new(one.section, Some(one.count));
                self.fresh = Some(Fresh::Parts(counts.into_iter().map(part).collect()));
                vec![]
            })
        } else {
            read::<Directory>(text).map(|page| {
                let users = page.items.iter().map(|person| person.user.clone());
                let users = users.collect();
                match &mut self.fresh {
                    Some(Fresh::Parts(parts)) => add(parts, users, page.next),
                    _ => {
                        self.adds = false;
                        add(
                            self.parts.as_deref_mut().unwrap_or_default(),
                            users,
                            page.next,
                        );
                    }
                }
                page.items
            })
        };
        let Some(found) = found else {
            self.problem = Some(NEWER.to_owned());
            self.fresh = None;
            self.adds = false;
            return Some(vec![]);
        };
        self.problem = None;
        let wanted = count(self.parts.as_deref().unwrap_or_default()).max(FIRST);
        self.fresh = match self.fresh.take() {
            Some(Fresh::Parts(parts))
                if count(&parts) >= wanted || parts.iter().all(|part| part.is_whole) =>
            {
                self.parts = Some(parts);
                None
            }
            other => other,
        };
        Some(found)
    }

    pub fn listed<'a>(
        &'a self,
        online: bool,
        person: impl Fn(&Id) -> Option<&'a Person>,
    ) -> Listed<'a> {
        let group = |part: &'a Part| Group {
            section: &part.section,
            count: part.count,
            people: part.people.iter().filter_map(&person).collect(),
        };
        let parts = self.parts.iter().flatten();
        // Those further down come with the next pages.
        let parts = parts.filter(|part| !part.people.is_empty());
        Listed {
            groups: parts.map(group).collect(),
            loading: self.parts.is_none() && self.problem.is_none(),
            old: !online || self.problem.is_some(),
            problem: self.problem.as_deref(),
            more: self.has_more(),
        }
    }
}
