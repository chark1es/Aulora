//! `aulora-drive` for every account that is signed in, and what its screens need of it.

use std::collections::{BTreeMap, VecDeque};

use aulora_account::{Account, Accounts, Bytes, Now, Told};
use aulora_api::{Failure, Id, access::Section, files::Shelf};
use aulora_client_files::{
    pages::MOST_BYTES,
    viewer::{Can, Pdf},
};
use aulora_drive::{Disk, Drive, Runner, Say, Step, To};
use aulora_storage::{Account as Owner, Store};

use super::{
    Pane,
    loads::{Loads, State},
    reading::Reading,
};
use crate::{
    Errand,
    chat::Hint,
    files::{self, Chore},
    finding::PAUSE,
    people::time,
    pictures::What,
    sections::{self, Outcome, is_there},
    stores::Work,
};

/// A phone shows files, and the desktop changes them.
const CAN: Can = Can {
    edit: false,
    pdf: Pdf::Server,
};
/// There is one search at a time.
pub(super) const VIEW: u64 = 1;
const OFFLINE: &str = "This page can’t be loaded without a connection.";
const NEWER: &str = "There is a newer version of this file.";
const NOT_LOADED: &str = "This page didn’t load.";
/// So often something is said about a file while one of its pages waits for an address.
const MOST_TRIES: u8 = 8;

/// Work for an account's store, in its thread.
#[derive(Debug, PartialEq)]
pub enum Job {
    Run(aulora_drive::Job),
    /// Comes back after everything that was given before it.
    Rest,
}

#[derive(Debug, PartialEq)]
pub enum Back {
    Done(aulora_drive::Back),
    Rested,
}

impl Job {
    pub(crate) fn run(self, keeper: &mut aulora_drive::Keeper, store: &mut Store) -> Option<Back> {
        match self {
            Self::Run(job) => keeper.run(store, job).map(Back::Done),
            Self::Rest => Some(Back::Rested),
        }
    }
}

/// What the screens of one account need now.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Wanted {
    pub lists: Vec<Shelf>,
    pub files: Vec<Id>,
    /// The first screen, with its search.
    pub is_searched: bool,
}

pub(crate) struct Desk {
    number: u64,
    /// Names the folder for the copies of picked files. Nothing if the account can't have one.
    owner: Option<String>,
    runner: Runner,
    wake: Option<u64>,
    wanted: Wanted,
    /// What someone looks for, and when that begins.
    pub words: String,
    look_at: Option<u64>,
    readings: BTreeMap<Id, Reading>,
    loads: Loads,
    channels: Vec<Id>,
    is_resting: bool,
}

/// A part of a file that doesn't come.
fn lost(load: u64, why: String) -> files::Part {
    files::Part {
        load,
        from: 0,
        bytes: Err(why),
        is_last: false,
    }
}

impl Desk {
    fn new(accounts: &mut Accounts, number: u64, now: Now) -> Option<(Self, Outcome)> {
        let kept = &accounts.account(number)?.kept;
        let owner = Owner::new(kept.origin.as_str(), kept.user.as_str());
        let me = kept.user.clone();
        let (runner, first) = Runner::new(accounts, number, me, CAN, now);
        let mut this = Self {
            number,
            owner: owner.ok().map(|owner| owner.storage_name()),
            runner,
            wake: None,
            wanted: Wanted::default(),
            words: String::new(),
            look_at: None,
            readings: BTreeMap::new(),
            loads: Loads::default(),
            channels: vec![],
            is_resting: false,
        };
        let out = this.carried(accounts, first, now);
        Some((this, out))
    }

    pub fn drive(&self) -> &Drive {
        self.runner.drive()
    }

    pub fn reading(&self, file: &Id) -> Option<&Reading> {
        self.readings.get(file)
    }

    pub fn reading_mut(&mut self, file: &Id) -> Option<&mut Reading> {
        self.readings.get_mut(file)
    }

    /// Whether what stands in the field hasn't been looked for yet.
    pub fn is_waiting(&self) -> bool {
        self.look_at.is_some()
    }

    fn store(&self, job: Job) -> Errand {
        Errand::Run {
            account: self.number,
            work: Work::Drive(job),
        }
    }

    fn part(&self, part: files::Part) -> Chore {
        Chore::Part {
            account: self.number,
            part,
        }
    }

    /// Does what the shared state wants, and what comes of that.
    fn carried(&mut self, accounts: &mut Accounts, step: Step, now: Now) -> Outcome {
        let mut out = Outcome::default();
        let mut steps = VecDeque::from([step]);
        let mut says = vec![];
        while let Some(step) = steps.pop_front() {
            self.wake = step.wake.map(|after| now.ticks + after);
            out.dos.extend(step.dos);
            let jobs = step.jobs.into_iter().map(|job| self.store(Job::Run(job)));
            out.errands.extend(jobs);
            let mut whole = vec![];
            for work in step.disk {
                whole.extend(self.touch(work, &mut out));
            }
            for load in whole {
                // The app doesn't come back after the last part.
                steps.push_back(
                    self.runner
                        .call(accounts, now, |drive, now| drive.wrote(load, Ok(()), now)),
                );
                steps.push_back(
                    self.runner
                        .call(accounts, now, |drive, now| drive.cancel(load, now)),
                );
            }
            says.extend(step.says);
        }
        // Only now, because each can bring more, and what comes last says when to wake.
        for say in says {
            self.hear(accounts, say, &mut out, now);
        }
        out
    }

    /// Returns the number of a load that is whole now.
    fn touch(&mut self, work: Disk, out: &mut Outcome) -> Option<u64> {
        match work {
            Disk::Write(part) => {
                let whole = part.is_last.then_some(part.load);
                let part = self.loads.arrived(part)?;
                out.chores.push(self.part(part));
                return whole;
            }
            Disk::Free(source) => {
                let free = |owner: &String| Chore::Free {
                    owner: owner.clone(),
                    source,
                };
                out.chores.extend(self.owner.as_ref().map(free));
            }
            Disk::Read(_) | Disk::Look { .. } | Disk::Drop { .. } => {}
        }
        None
    }

    fn hear(&mut self, accounts: &mut Accounts, say: Say, out: &mut Outcome, now: Now) {
        match say {
            Say::Tell(text) => out.tells.push(text),
            Say::Speak(text) => out.hints.push(Hint::Say(text)),
            Say::Rescue(all) => {
                let words = all.into_iter().map(|one| (self.number, one.text));
                out.rescued.extend(words);
            }
            Say::File(file) => {
                for load in self.loads.waiting(&file) {
                    out.join(self.fetch(accounts, load, now));
                }
            }
            Say::Moving => {
                for (load, why) in self.loads.lost(&self.runner.drive().loads()) {
                    self.loads.remove(load);
                    out.chores.push(self.part(lost(load, why)));
                }
            }
            Say::Acted {
                result: Err(why), ..
            } => out.tells.push(why),
            // Whoever draws a screen asks for the others.
            _ => {}
        }
    }

    /// Lets the files of this account decide something.
    pub fn call(
        &mut self,
        accounts: &mut Accounts,
        now: Now,
        act: impl FnOnce(&mut Drive, aulora_drive::Now) -> aulora_drive::Out,
    ) -> Outcome {
        let step = self.runner.call(accounts, now, act);
        self.carried(accounts, step, now)
    }

    pub fn with<R>(
        &mut self,
        accounts: &mut Accounts,
        now: Now,
        act: impl FnOnce(&mut Drive, aulora_drive::Now) -> (R, aulora_drive::Out),
    ) -> (R, Outcome) {
        let (result, step) = self.runner.with(accounts, now, act);
        (result, self.carried(accounts, step, now))
    }

    // What an app loads.

    pub fn load(
        &mut self,
        accounts: &mut Accounts,
        what: &What,
        side: u32,
        now: Now,
    ) -> (Option<u64>, Outcome) {
        match what {
            What::Message(..) => (None, Outcome::default()),
            What::Page(file, _, page) => {
                let load = self.loads.add(what.clone(), side, State::Waiting);
                let mut out = self.fetch(accounts, load, now);
                // For whoever listens to it. The picture says nothing.
                let (file, page) = (file.clone(), *page);
                out.join(self.call(accounts, now, |drive, now| {
                    drive.read_page(&file, page, now)
                }));
                (Some(load), out)
            }
            What::Drive(file, revision) => {
                let load = self.loads.add(what.clone(), side, State::Coming(None));
                let (file, revision) = ([file.clone()], *revision);
                let (begun, mut out) = self.with(accounts, now, |drive, now| {
                    drive.load(&file, Some(revision), &To::View(load), now)
                });
                if let Err(why) = begun
                    && self.loads.remove(load).is_some()
                {
                    out.chores.push(self.part(lost(load, why)));
                }
                (Some(load), out)
            }
        }
    }

    /// Asks for the picture of a page, or for a new address if the old one has ended.
    fn fetch(&mut self, accounts: &mut Accounts, number: u64, now: Now) -> Outcome {
        let mut out = Outcome::default();
        let Some(load) = self.loads.get_mut(number) else {
            return out;
        };
        let What::Page(file, revision, page) = load.what.clone() else {
            return out;
        };
        let drive = self.runner.drive();
        let sheet = drive.file(&file);
        let is_current = sheet
            .and_then(|sheet| sheet.file())
            .is_some_and(|own| own.revision == revision);
        let problem = sheet.and_then(|sheet| sheet.problem(revision));
        let why = match problem {
            _ if !is_current => Some(NEWER.to_owned()),
            Some(problem) => Some(problem.to_owned()),
            None => (!drive.is_online()).then(|| OFFLINE.to_owned()),
        };
        if let Some(why) = why {
            self.loads.remove(number);
            out.chores.push(self.part(lost(number, why)));
            return out;
        }
        let clock = accounts.account(self.number);
        let clock = clock.map_or(now.unix, |account| time(account, now));
        let at = page as usize;
        let path = sheet.and_then(|sheet| sheet.pages()).and_then(|column| {
            // It is asked for by its width, and most pages are higher than that.
            let width = load.side as f32 / column.height(at, 1.).max(1.);
            let pictures = column.pictures(at..at + 1, width.ceil() as u32, clock);
            pictures.into_iter().find(|own| own.page == page)
        });
        let path = path.map(|own| own.path);
        let Some(path) = path.filter(|own| load.refused.as_ref() != Some(own)) else {
            load.state = State::Waiting;
            load.tries += 1;
            if load.tries > MOST_TRIES {
                self.loads.remove(number);
                out.chores
                    .push(self.part(lost(number, NOT_LOADED.to_owned())));
                return out;
            }
            // It is only asked for once, however many pages wait for it.
            let is_refused = load.refused.is_some();
            return self.call(accounts, now, |drive, now| {
                drive.renew_pages(&file, is_refused, now)
            });
        };
        let whole = Some(0..MOST_BYTES);
        if let Some((ticket, dos)) = accounts.fetch(self.number, &path, whole) {
            load.path = path;
            load.state = State::Fetching(ticket);
            out.dos.extend(dos);
        }
        out
    }

    fn fetched(
        &mut self,
        accounts: &mut Accounts,
        number: u64,
        answer: &Result<Bytes, Failure>,
        now: Now,
    ) -> Outcome {
        let mut out = Outcome::default();
        let Some(load) = self.loads.get_mut(number) else {
            return out;
        };
        let is_first = load.refused.is_none();
        let part = match answer {
            // With so many, the end is missing.
            Ok(bytes) if (bytes.0.len() as u64) < MOST_BYTES => files::Part {
                load: number,
                from: 0,
                bytes: Ok(bytes.clone()),
                is_last: true,
            },
            Err(_) if is_first && self.runner.drive().is_online() => {
                // Mostly its address has ended.
                load.refused = Some(std::mem::take(&mut load.path));
                return self.fetch(accounts, number, now);
            }
            _ => lost(number, NOT_LOADED.to_owned()),
        };
        self.loads.remove(number);
        out.chores.push(self.part(part));
        out
    }

    /// The app has written the last part.
    pub fn wrote(&mut self, accounts: &mut Accounts, load: u64, now: Now) -> Outcome {
        let state = self.loads.get_mut(load).map(|load| &mut load.state);
        let Some(State::Coming(part)) = state else {
            return Outcome::default();
        };
        match part.take() {
            Some(part) => self.call(accounts, now, |drive, now| drive.wrote(part, Ok(()), now)),
            None => Outcome::default(),
        }
    }

    /// Nobody wants the rest any more.
    pub fn stop(&mut self, accounts: &mut Accounts, load: u64, now: Now) -> Outcome {
        if self.loads.remove(load).is_none() {
            return Outcome::default();
        }
        let going = self.runner.drive().loads();
        let own = going.into_iter().find(|own| own.to == To::View(load));
        match own {
            Some(own) => self.call(accounts, now, |drive, now| drive.cancel(own.number, now)),
            None => Outcome::default(),
        }
    }

    // What the screens show.

    /// Someone types in the field above the first screen.
    pub fn look_for(&mut self, words: &str, now: Now) {
        if self.words == words {
            return;
        }
        words.clone_into(&mut self.words);
        // Without words there is nothing to wait for.
        let after = if words.trim().is_empty() { 0 } else { PAUSE };
        self.look_at = Some(now.ticks + after);
    }

    fn look_now(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        if self.look_at.take_if(|at| *at <= now.ticks).is_none() {
            return Outcome::default();
        }
        let words = self.words.clone();
        self.call(accounts, now, |drive, now| drive.search(VIEW, &words, now))
    }

    /// Opens what these screens need, and closes what only the others did.
    pub(super) fn follow(&mut self, accounts: &mut Accounts, wanted: Wanted, now: Now) -> Outcome {
        let mut out = Outcome::default();
        let old = std::mem::replace(&mut self.wanted, wanted);
        let new_lists = self.wanted.lists.clone();
        for shelf in new_lists.iter().filter(|own| !old.lists.contains(own)) {
            out.join(self.call(accounts, now, |drive, now| drive.open_list(shelf, now)));
        }
        let new_files = self.wanted.files.clone();
        for file in new_files.iter().filter(|own| !old.files.contains(own)) {
            self.readings.insert(file.clone(), Reading::default());
            out.join(self.call(accounts, now, |drive, now| drive.open_file(file, now)));
        }
        for shelf in old.lists.iter().filter(|own| !new_lists.contains(own)) {
            out.join(self.call(accounts, now, |drive, now| drive.close_list(shelf, now)));
        }
        for file in old.files.iter().filter(|own| !new_files.contains(own)) {
            self.readings.remove(file);
            for load in self.loads.waiting(file) {
                self.loads.remove(load);
                out.chores.push(self.part(lost(load, String::new())));
            }
            out.join(self.call(accounts, now, |drive, now| drive.close_file(file, now)));
        }
        if old.is_searched && !self.wanted.is_searched {
            (self.words, self.look_at) = (String::new(), None);
            out.join(self.call(accounts, now, |drive, now| {
                drive.end_search(VIEW);
                drive.tick(now)
            }));
        }
        let drive = self.runner.drive();
        for (file, reading) in &mut self.readings {
            match drive.file(file) {
                Some(sheet) => reading.follow(sheet),
                None => *reading = Reading::default(),
            }
        }
        out
    }

    /// Everyone whose name stands on these screens.
    pub(super) fn people(&self) -> Vec<Id> {
        let drive = self.runner.drive();
        let lists = self.wanted.lists.iter().filter_map(|own| drive.list(own));
        let lists = lists.flat_map(|list| list.files());
        let found = drive.found(VIEW).into_iter();
        let found = found.flat_map(|search| search.files());
        let open = self.wanted.files.iter();
        let open = open.filter_map(|file| drive.file(file)?.file());
        let mut all = vec![];
        for file in lists.chain(found).chain(open) {
            for user in [&file.saved_by, &file.owner] {
                if !all.contains(user) {
                    all.push(user.clone());
                }
            }
        }
        all
    }

    /// The device keeps nothing of a channel that this person doesn't see any more.
    fn follow_channels(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let Some(account) = accounts.account(self.number) else {
            return Outcome::default();
        };
        // Before that a channel can only be missing because it isn't here yet.
        if !account.lists.has_all_channels() {
            return Outcome::default();
        }
        let there = account.lists.channels();
        if there.map(|own| &own.id).eq(self.channels.iter()) {
            return Outcome::default();
        }
        let all: Vec<_> = account.lists.channels().cloned().collect();
        self.channels = all.iter().map(|own| own.id.clone()).collect();
        self.call(accounts, now, |drive, now| drive.channels(&all, now))
    }
}

#[derive(Default)]
pub(crate) struct Desks(BTreeMap<u64, Desk>);

impl Desks {
    pub fn of(&self, account: u64) -> Option<&Desk> {
        self.0.get(&account)
    }

    pub fn of_mut(&mut self, account: u64) -> Option<&mut Desk> {
        self.0.get_mut(&account)
    }

    pub fn accounts(&self) -> Vec<u64> {
        self.0.keys().copied().collect()
    }

    /// The store of an account has something to say.
    pub fn back(&mut self, accounts: &mut Accounts, account: u64, back: Back, now: Now) -> Outcome {
        let Some(desk) = self.0.get_mut(&account) else {
            return Outcome::default();
        };
        match back {
            Back::Rested => {
                desk.is_resting = false;
                Outcome::default()
            }
            Back::Done(back) => {
                let step = desk.runner.back(accounts, back, now);
                desk.carried(accounts, step, now)
            }
        }
    }
}

/// Whether this person can use the files here. Nobody knows before the workspace has said it.
pub(super) fn may(account: &Account) -> Option<bool> {
    account.lists.me()?;
    Some(is_there(account, Section::Drive))
}

impl sections::Part for Desks {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Outcome {
        let mut out = Outcome::default();
        match told {
            Told::Ready { .. } | Told::SignedIn { .. } => {
                let there: Vec<u64> = accounts.all().iter().map(|one| one.number).collect();
                self.0.retain(|number, _| there.contains(number));
                for number in there {
                    if !self.0.contains_key(&number)
                        && let Some((desk, first)) = Desk::new(accounts, number, now)
                    {
                        self.0.insert(number, desk);
                        out.join(first);
                    }
                }
            }
            Told::Left { number, .. } => {
                self.0.remove(number);
            }
            Told::News { number, .. } | Told::Answer { number, .. } => {
                if let Some(desk) = self.0.get_mut(number) {
                    let step = desk.runner.told(accounts, told, now);
                    out.join(desk.carried(accounts, step, now));
                    out.join(desk.follow_channels(accounts, now));
                }
            }
            Told::Fetched {
                number,
                ticket,
                bytes,
            } => {
                if let Some(desk) = self.0.get_mut(number) {
                    out.join(match desk.loads.fetched(*ticket) {
                        Some(load) => desk.fetched(accounts, load, bytes, now),
                        None => {
                            let step = desk.runner.told(accounts, told, now);
                            desk.carried(accounts, step, now)
                        }
                    });
                }
            }
            _ => {}
        }
        out
    }

    fn wake(&self) -> Option<u64> {
        let wakes = self.0.values().flat_map(|desk| [desk.wake, desk.look_at]);
        wakes.flatten().min()
    }

    fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for desk in self.0.values_mut() {
            out.join(desk.look_now(accounts, now));
            if desk.wake.is_some_and(|at| at <= now.ticks) {
                out.join(desk.call(accounts, now, Drive::tick));
            }
        }
        out
    }

    fn is_busy(&self) -> bool {
        self.0
            .values()
            .any(|desk| desk.drive().has_changes() || !desk.loads.is_empty())
    }

    fn pause(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for desk in self.0.values_mut() {
            out.join(desk.call(accounts, now, Drive::rest));
            desk.is_resting = true;
            out.errands.push(desk.store(Job::Rest));
        }
        out
    }

    fn is_resting(&self) -> bool {
        self.0.values().any(|desk| desk.is_resting)
    }

    fn go_on(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        for desk in self.0.values_mut() {
            desk.is_resting = false;
        }
        Outcome::default()
    }
}

impl Pane {
    pub(super) fn wants(&self, wanted: &mut Wanted) {
        match self {
            Self::Home => wanted.is_searched = true,
            Self::List(place) => {
                let shelf = place.shelf();
                if !wanted.lists.contains(&shelf) {
                    wanted.lists.push(shelf);
                }
            }
            Self::File(file) | Self::About(file) | Self::Row(file, ..) => {
                if !wanted.files.contains(file) {
                    wanted.files.push(file.clone());
                }
            }
        }
    }
}
