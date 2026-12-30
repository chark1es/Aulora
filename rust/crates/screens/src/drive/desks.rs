//! `aulora-drive` for every account that is signed in, and what its screens need of it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use aulora_account::{Accounts, Bytes, Now, Told};
use aulora_api::{
    Failure, Id,
    files::{File, Person, Shelf},
};
use aulora_client_edit::region::Region;
use aulora_client_files::{
    link::{HAS_ENDED, ends},
    pages::MOST_BYTES,
    viewer::{Can, Pdf, Viewer},
    words::clean,
};
use aulora_drive::{
    Change, Disk, Drive, Finding, Going, Runner, Say, Stage, Step, Take, To, others_read,
};
use aulora_storage::{Account as Owner, Store};

use super::{
    Goes, Pane, Text,
    adding::{self, Adding, Settled},
    changing::{CLEANED, Doing, MOST_IN_NAME, known_name},
    google,
    loads::{Loads, State},
    paging::Paging,
    reading::Reading,
};
use crate::{
    Errand,
    chat::Hint,
    files::{self, Chore, Picked},
    finding::PAUSE,
    input::Held,
    keeping::{Keeper, What as Kept},
    paper::{self, At, Paper, Typing},
    people::time,
    pictures::What,
    sections::{self, Outcome},
    stores::Work,
    view::Button,
};

/// A phone shows files, and the desktop changes them.
const CAN: Can = Can {
    edit: false,
    pdf: Pdf::Server,
};
/// The names that somebody has typed and not saved.
pub(crate) const SLOT: &str = "drive/names";
/// There is one search at a time.
pub(super) const VIEW: u64 = 1;
const OFFLINE: &str = "This page can’t be loaded without a connection.";
const NEWER: &str = "There is a newer version of this file.";
pub(super) const UNKEPT: &str = "This phone can’t save anything right now, so nothing new is sent \
    either. Make some room on it.";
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
    /// The answer if there is no store that could do it. Without one, nothing would ever leave.
    pub(crate) fn lost(&self) -> Option<Back> {
        match self {
            Self::Run(job) => job.lost().map(Back::Done),
            Self::Rest => Some(Back::Rested),
        }
    }

    pub(crate) fn run(self, keeper: &mut aulora_drive::Keeper, store: &mut Store) -> Option<Back> {
        match self {
            Self::Run(job) => keeper.run(store, job).map(Back::Done),
            Self::Rest => Some(Back::Rested),
        }
    }
}

/// Work with the copies of files that someone adds, away from the main thread.
#[derive(Debug, PartialEq)]
pub enum Copying {
    /// These bytes for the server.
    Read {
        account: u64,
        read: aulora_drive::Read,
    },
    /// Whether it says where it was taken.
    Look {
        account: u64,
        file: u64,
        source: String,
    },
    /// Take that out.
    Clean {
        account: u64,
        file: u64,
        source: String,
    },
    /// Nobody needs this copy any more.
    Free(String),
    /// Once after a start: delete every other one, but none that this run has made.
    KeepOnly(BTreeSet<String>),
}

/// What came of it.
#[derive(Debug, PartialEq)]
pub enum Copied {
    /// Nothing if it can't be read any more.
    Read {
        read: aulora_drive::Read,
        bytes: Option<Bytes>,
    },
    Looked {
        file: u64,
        finding: Finding,
    },
    /// Its new size, or nothing if that didn't work.
    Cleaned {
        file: u64,
        size: Option<u64>,
    },
}

/// What the screens of one account need now.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Wanted {
    pub lists: Vec<Shelf>,
    pub files: Vec<Id>,
    pub names: Vec<Id>,
    /// Files whose versions are listed, and older versions that are shown.
    pub versions: Vec<Id>,
    pub old: Vec<(Id, i64)>,
    pub questions: Vec<u64>,
    /// The same about files that someone adds.
    pub tellings: Vec<u64>,
    /// The same about loaded pictures that leave Aulora.
    pub handing: Vec<u64>,
    /// The first screen, with its search.
    pub is_searched: bool,
    /// Anything about Google Drive, and whether its page is on top.
    pub is_google: bool,
    pub is_picking: bool,
    /// The file that someone reads the terms for.
    pub linking: Option<String>,
    pub docs: Vec<Id>,
    /// Links that someone is asked about, each with its file.
    pub endings: Vec<(Id, Id)>,
}

/// Screens that have nothing to show any more.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Gone {
    Name(Id),
    File(Id),
    Question(u64),
    Telling(u64),
    Doc(Id),
    /// The question about this link of a file.
    Ending(Id),
    Handing(u64),
}

impl Gone {
    pub fn fits(&self, pane: &Pane) -> bool {
        match self {
            Self::Name(file) => *pane == Pane::Name(file.clone()),
            Self::File(file) => pane.file() == Some(file),
            Self::Question(act) => *pane == Pane::Question(*act),
            Self::Telling(group) => *pane == Pane::Telling(*group),
            Self::Doc(doc) => matches!(pane, Pane::Doc(own) | Pane::DocRow(own, ..) if own == doc),
            Self::Ending(link) => matches!(pane, Pane::Ending(_, own) if own == link),
            Self::Handing(load) => *pane == Pane::Handing(*load),
        }
    }
}

/// What someone does with something of Google Drive, by its name for them.
#[derive(Debug)]
pub(super) enum Deed {
    Import(String),
    Add(String),
    Link(String),
    Remove(Id),
    /// Ends this link.
    End(Id),
}

impl Deed {
    /// What to say once it is done. Nothing if the screen shows it by itself.
    fn words(&self) -> Option<String> {
        match self {
            Self::Import(name) => Some(format!("{name} is in My files now.")),
            Self::Add(name) => Some(format!("{name} is among your Google documents now.")),
            Self::Link(name) => Some(format!("{name} is linked with Google Drive now.")),
            Self::Remove(_) => None,
            Self::End(_) => Some(HAS_ENDED.to_owned()),
        }
    }
}

/// People who may use a file by name.
#[derive(Debug)]
struct Shared {
    before: Vec<Person>,
    now: Vec<Person>,
}

pub(crate) struct Desk {
    pub(super) number: u64,
    /// Names the folder for the copies of picked files. Nothing if the account can't have one.
    owner: Option<String>,
    runner: Runner,
    wake: Option<u64>,
    wanted: Wanted,
    /// What someone looks for, and when that begins.
    pub words: String,
    look_at: Option<u64>,
    readings: BTreeMap<Id, Reading>,
    pub(super) paging: Paging,
    loads: Loads,
    pub(super) adding: Adding,
    /// The copies that an earlier run left are looked through.
    has_swept: bool,
    /// This person isn't in the workspace any more, and nothing of its files is here.
    has_left: bool,
    old: BTreeMap<(Id, i64), Reading>,
    /// Open Google documents.
    docs: BTreeMap<Id, Reading>,
    deeds: BTreeMap<u64, Deed>,
    /// What was picked at Google has been asked for since someone came to the page for it.
    has_picks: bool,
    /// All that there were when the files heard of them last.
    channels: Option<Vec<Id>>,
    /// What someone changes, until the server has answered.
    acts: BTreeMap<u64, (Id, Doing)>,
    /// Who has the file by name after such a change, and who had it before.
    sharing: BTreeMap<u64, Shared>,
    /// The same once the server has taken it, until the file says so itself.
    shared: BTreeMap<Id, Shared>,
    /// Changes that wait for an answer of this person.
    asking: Vec<u64>,
    /// Loaded pictures that wait for one before they leave Aulora, and whether their place can be
    /// taken out.
    pub(super) handing: BTreeMap<u64, bool>,
    gone: Vec<Gone>,
    names: BTreeMap<Id, String>,
    held: BTreeMap<Id, Held>,
    keeper: Keeper,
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
        let account = accounts.account(number)?;
        let keeper = Keeper::new(account, SLOT);
        let kept = &account.kept;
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
            paging: Paging::default(),
            loads: Loads::default(),
            adding: Adding::default(),
            has_swept: false,
            has_left: false,
            old: BTreeMap::new(),
            docs: BTreeMap::new(),
            deeds: BTreeMap::new(),
            has_picks: false,
            channels: None,
            acts: BTreeMap::new(),
            sharing: BTreeMap::new(),
            shared: BTreeMap::new(),
            asking: vec![],
            handing: BTreeMap::new(),
            gone: vec![],
            names: BTreeMap::new(),
            held: BTreeMap::new(),
            keeper,
            is_resting: false,
        };
        let mut out = this.carried(accounts, first, now);
        out.errands.push(this.keeper.open());
        Some((this, out))
    }

    pub fn drive(&self) -> &Drive {
        self.runner.drive()
    }

    pub fn reading(&self, file: &Id) -> Option<&Reading> {
        self.readings.get(file)
    }

    pub fn reading_mut(&mut self, file: &Id) -> Option<&mut Reading> {
        // Every ID is there only once, whatever it names.
        let own = self.readings.get_mut(file);
        own.or_else(|| self.docs.get_mut(file))
    }

    /// Someone has said yes, and the server hasn't answered yet.
    pub fn is_ending(&self, link: &Id) -> bool {
        let mut deeds = self.deeds.values();
        deeds.any(|deed| matches!(deed, Deed::End(own) if own == link))
    }

    pub fn doc_reading(&self, doc: &Id) -> Option<&Reading> {
        self.docs.get(doc)
    }

    pub fn old(&self, file: &Id, revision: i64) -> Option<&Reading> {
        self.old.get(&(file.clone(), revision))
    }

    /// An open file, if this person may still see it.
    pub fn known(&self, file: &Id) -> Option<&File> {
        let sheet = self.drive().file(file)?;
        sheet.file().filter(|_| !sheet.fresh().is_gone())
    }

    /// The name in its field, or the one that it has.
    pub fn name_of(&self, file: &Id) -> String {
        let typed = self.names.get(file).cloned();
        typed.unwrap_or_else(|| self.known(file).map(known_name).unwrap_or_default())
    }

    fn acts_on(&self, file: &Id) -> impl Iterator<Item = (u64, Doing)> {
        let own = self.acts.iter().filter(move |(_, (own, _))| own == file);
        own.map(|(act, (_, doing))| (*act, *doing))
    }

    /// Something is on its way for this file.
    pub fn is_changing(&self, file: &Id) -> bool {
        self.acts_on(file).next().is_some()
    }

    pub fn is_looking(&self, file: &Id) -> bool {
        self.acts_on(file)
            .any(|(act, _)| self.drive().is_looking(act))
    }

    pub(super) fn closing(&mut self) -> Vec<Gone> {
        std::mem::take(&mut self.gone)
    }

    /// Somebody has answered the question about this change.
    pub fn answered(&mut self, act: u64, take: Option<Take>) {
        self.asking.retain(|own| *own != act);
        if take == Some(Take::Leave) {
            // Nothing more comes of it.
            self.acts.remove(&act);
            self.sharing.remove(&act);
        }
    }

    /// Who has this file by name. The next change begins with these, because each one names all
    /// of them.
    pub fn people_of<'a>(&'a self, file: &'a File) -> &'a [Person] {
        match self.shared.get(&file.id) {
            Some(shared) if shared.before == file.people => &shared.now,
            _ => &file.people,
        }
    }

    /// Lets these people have the file by name, and nobody else. `seen` is who had it when
    /// somebody decided that.
    pub(super) fn share(
        &mut self,
        accounts: &mut Accounts,
        file: &Id,
        (seen, people): (Vec<Person>, Vec<Person>),
        now: Now,
    ) -> Outcome {
        let before = self.known(file).map(|own| own.people.clone());
        let shared = Shared {
            before: before.unwrap_or_default(),
            now: people.clone(),
        };
        let change = Change::Share { seen, people };
        let (act, step) = self
            .runner
            .with(accounts, now, |drive, now| drive.change(file, change, now));
        self.acts.insert(act, (file.clone(), Doing::Other));
        self.sharing.insert(act, shared);
        self.carried(accounts, step, now)
    }

    /// Something is on its way, in either direction.
    fn is_moving(&self) -> bool {
        let is_going = |own: &Going| matches!(own.stage, Stage::Going | Stage::Saving);
        let is_sending = self.drive().uploads().iter().any(is_going);
        is_sending || self.adding.is_busy() || !self.loads.is_empty()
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
            Disk::Free(source) => out.chores.extend(self.copying(Copying::Free(source))),
            Disk::Read(read) => {
                let account = self.number;
                let read = Copying::Read { account, read };
                out.chores.extend(self.copying(read));
            }
            // Whatever a phone loads goes to a view, which has no place on the disk.
            Disk::Reserve { .. } | Disk::Look { .. } | Disk::Drop { .. } => {}
        }
        None
    }

    fn hear(&mut self, accounts: &mut Accounts, say: Say, out: &mut Outcome, now: Now) {
        match say {
            Say::Tell(text) => out.tells.push(text),
            Say::Speak(text) => out.hints.push(Hint::Say(text)),
            Say::Rescue(all) => {
                for one in all {
                    out.rescued.push((self.number, one.text));
                    // From now on the screen for that has them.
                    out.join(self.call(accounts, now, |drive, now| {
                        drive.take_rescued(&one.file, now)
                    }));
                }
            }
            Say::Unkept if self.drive().is_unkept() => out.tells.push(UNKEPT.to_owned()),
            Say::Moving => {
                for (load, why) in self.loads.lost(&self.runner.drive().loads()) {
                    self.loads.remove(load);
                    out.chores.push(self.part(lost(load, why)));
                }
                let is_done = |own: &Going| matches!(own.stage, Stage::Done(_));
                for own in self.runner.drive().uploads() {
                    // Taking one out can have dealt with the others already.
                    let still = self.runner.drive().uploads();
                    let is_there = still.iter().any(|one| one.number == own.number);
                    if is_done(&own) && is_there {
                        let words = format!("{} is in Drive now.", clean(&own.name));
                        out.hints.push(Hint::Say(words));
                        // It is in its list, so it needs no line of its own.
                        out.join(
                            self.call(accounts, now, |drive, now| drive.cancel(own.number, now)),
                        );
                    }
                }
            }
            Say::Asks(act) => {
                self.asking.push(act);
                let question = crate::Pane::Drive(Pane::Question(act));
                out.opens.push((self.number, question));
            }
            Say::Acted { act, result } if self.deeds.contains_key(&act) => {
                let deed = self.deeds.remove(&act);
                match (result, deed) {
                    (Err(why), _) => out.tells.push(why),
                    (Ok(()), Some(Deed::Remove(doc))) => self.gone.push(Gone::Doc(doc)),
                    (Ok(()), deed) => {
                        out.tells.extend(deed.as_ref().and_then(Deed::words));
                        if let Some(Deed::End(link)) = deed {
                            self.gone.push(Gone::Ending(link));
                        }
                    }
                }
            }
            Say::Acted { act, result } => {
                let own = self.acts.remove(&act);
                let shared = self.sharing.remove(&act);
                self.answered(act, None);
                if let (Ok(()), Some((file, _)), Some(shared)) = (&result, &own, shared) {
                    self.shared.insert(file.clone(), shared);
                }
                match (result, own) {
                    (Err(why), _) => out.tells.push(why),
                    (Ok(()), Some((file, doing))) => {
                        out.tells.extend(doing.words().map(str::to_owned));
                        match doing {
                            Doing::Name => self.gone.push(Gone::Name(file)),
                            Doing::Delete => self.gone.push(Gone::File(file)),
                            Doing::Restore | Doing::Refresh | Doing::Other => {}
                        }
                    }
                    (Ok(()), None) => {}
                }
            }
            Say::Saved { act, .. } => {
                let deed = self.deeds.remove(&act);
                out.tells.extend(deed.and_then(|deed| deed.words()));
                self.sharing.remove(&act);
                if let Some((_, doing)) = self.acts.remove(&act) {
                    // Whoever wanted others to see a picture has a copy for them now.
                    let words = doing.words().unwrap_or(CLEANED);
                    out.tells.push(words.to_owned());
                }
            }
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

    /// Lets someone change this file, and remembers what they wait for.
    pub(super) fn begin(
        &mut self,
        accounts: &mut Accounts,
        file: &Id,
        doing: Doing,
        now: Now,
        act: impl FnOnce(&mut Drive, aulora_drive::Now) -> (u64, aulora_drive::Out),
    ) -> Outcome {
        let (number, step) = self.runner.with(accounts, now, act);
        self.acts.insert(number, (file.clone(), doing));
        self.carried(accounts, step, now)
    }

    /// The same with something of Google Drive.
    pub(super) fn deed(
        &mut self,
        accounts: &mut Accounts,
        deed: Deed,
        now: Now,
        act: impl FnOnce(&mut Drive, aulora_drive::Now) -> (u64, aulora_drive::Out),
    ) -> Outcome {
        let (number, step) = self.runner.with(accounts, now, act);
        self.deeds.insert(number, deed);
        self.carried(accounts, step, now)
    }

    /// Asks for what the pages about Google Drive show.
    fn follow_google(
        &mut self,
        accounts: &mut Accounts,
        old: &Wanted,
        region: Region,
        now: Now,
    ) -> Outcome {
        let mut out = Outcome::default();
        if self.wanted.is_google && !old.is_google {
            out.join(self.call(accounts, now, |drive, now| drive.open_google(now)));
        }
        if old.is_google && !self.wanted.is_google {
            out.join(self.call(accounts, now, |drive, now| drive.close_google(now)));
        }
        // Once each time that someone comes to the page, or gets a connection there.
        let drive = self.runner.drive();
        let is_ready = self.wanted.is_picking && drive.is_online() && drive.google().is_connected();
        let had_picks = std::mem::replace(&mut self.has_picks, is_ready);
        if is_ready && !had_picks {
            out.join(self.call(accounts, now, |drive, now| drive.ask_picks(now)));
        }
        if let Some(file) = self.wanted.linking.clone()
            && old.linking.as_ref() != Some(&file)
        {
            let pick = google::pick_of(self.runner.drive().google(), &file).cloned();
            if let Some(pick) = pick {
                out.join(self.call(accounts, now, |drive, now| drive.ask_terms(&pick, now)));
            }
        }
        // Somebody else has ended it, or this person may not any more. Nothing is left to be asked.
        let over = self.wanted.endings.iter().filter(|(file, link)| {
            let sheet = self.runner.drive().file(file);
            let Some(sheet) = sheet.filter(|own| own.file().is_some()) else {
                return false;
            };
            let known = sheet.links().find(|(own, _)| *own == link);
            let may_end =
                known.is_some_and(|(_, known)| known.is_none_or(|own| ends(own).is_some()));
            !may_end && !self.is_ending(link)
        });
        let over: Vec<Id> = over.map(|(_, link)| link.clone()).collect();
        self.gone.extend(over.into_iter().map(Gone::Ending));
        let docs = self.wanted.docs.clone();
        for doc in docs.iter().filter(|own| !old.docs.contains(own)) {
            self.docs.insert(doc.clone(), Reading::default());
            out.join(self.call(accounts, now, |drive, now| drive.open_doc(doc, now)));
        }
        for doc in old.docs.iter().filter(|own| !docs.contains(own)) {
            self.docs.remove(doc);
            out.join(self.call(accounts, now, |drive, now| drive.close_doc(doc, now)));
        }
        for doc in &docs {
            if self
                .runner
                .drive()
                .doc(doc)
                .is_some_and(google::needs_reading)
            {
                out.join(self.call(accounts, now, |drive, now| drive.show_all(doc, now)));
            }
        }
        let drive = self.runner.drive();
        for (doc, reading) in &mut self.docs {
            reading.follow_doc(drive.doc(doc), region);
        }
        out
    }

    // Files that someone adds.

    fn copying(&self, what: Copying) -> Option<Chore> {
        let owner = self.owner.clone()?;
        Some(Chore::Copy { owner, what })
    }

    pub fn picked(
        &mut self,
        accounts: &mut Accounts,
        file: u64,
        picked: Picked,
        now: Now,
    ) -> Outcome {
        let mut out = Outcome::default();
        let source = picked.source.clone();
        let goes = self.adding.get(file).map(|item| item.goes.clone());
        let drive = self.runner.drive();
        let is_read = goes.as_ref().is_none_or(|goes| match goes {
            Goes::New(place) => others_read(place, &[], drive.me()),
            Goes::Version(file, _) => drive.others_read(file),
        });
        if let Err(source) = self.adding.picked(file, picked, is_read) {
            out.chores.extend(self.copying(Copying::Free(source)));
            return out;
        }
        if is_read {
            let account = self.number;
            let look = Copying::Look {
                account,
                file,
                source,
            };
            out.chores.extend(self.copying(look));
        } else if let Some(goes) = goes {
            out.join(self.settle(accounts, &goes, now));
        }
        out
    }

    pub fn lost(&mut self, accounts: &mut Accounts, file: u64, why: String, now: Now) -> Outcome {
        let Some(item) = self.adding.get(file) else {
            return Outcome::default();
        };
        let (name, goes) = (clean(&item.name), item.goes.clone());
        let words = format!("{name}: {why}");
        self.adding.lost(file, why);
        let mut out = self.settle(accounts, &goes, now);
        out.tells.push(words);
        out
    }

    /// Nobody wants this file to go there any more.
    pub fn give_up(&mut self, accounts: &mut Accounts, file: u64, now: Now) -> Outcome {
        let Some(item) = self.adding.get(file) else {
            return self.call(accounts, now, |drive, now| drive.cancel(file, now));
        };
        let goes = item.goes.clone();
        let source = self.adding.remove(file);
        let mut out = Outcome::default();
        let free = source.and_then(|source| self.copying(Copying::Free(source)));
        out.chores.extend(free);
        // The others may only have waited for this one.
        out.join(self.settle(accounts, &goes, now));
        out
    }

    pub fn copied(&mut self, accounts: &mut Accounts, what: Copied, now: Now) -> Outcome {
        match what {
            Copied::Read { read, bytes } => {
                self.call(accounts, now, |drive, now| drive.read(&read, bytes, now))
            }
            Copied::Looked { file, finding } => {
                self.adding.looked(file, finding);
                let goes = self.adding.get(file).map(|item| item.goes.clone());
                match goes {
                    Some(goes) => self.settle(accounts, &goes, now),
                    None => Outcome::default(),
                }
            }
            Copied::Cleaned { file, size } => {
                let settled = self.adding.cleaned(file, size);
                self.settled(accounts, settled, now)
            }
        }
    }

    /// An answer about files that others will read. Without one nothing goes.
    pub fn tell(
        &mut self,
        accounts: &mut Accounts,
        (group, take): (u64, Option<Take>),
        now: Now,
    ) -> Outcome {
        let settled = self.adding.answer(group, take);
        self.settled(accounts, settled, now)
    }

    fn settle(&mut self, accounts: &mut Accounts, goes: &Goes, now: Now) -> Outcome {
        let settled = self.adding.settle(goes);
        self.settled(accounts, settled, now)
    }

    fn settled(&mut self, accounts: &mut Accounts, settled: Settled, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for source in settled.frees {
            out.chores.extend(self.copying(Copying::Free(source)));
        }
        let account = self.number;
        for (file, source) in settled.cleans {
            let clean = Copying::Clean {
                account,
                file,
                source,
            };
            out.chores.extend(self.copying(clean));
        }
        if let Some(group) = settled.asks {
            let question = crate::Pane::Drive(Pane::Telling(group));
            out.opens.push((account, question));
        }
        for (goes, sources) in settled.goes {
            match goes {
                Goes::New(place) => {
                    let files = sources.into_iter().map(|own| (own, String::new()));
                    let files = files.collect();
                    let (_, next) = self.with(accounts, now, |drive, now| {
                        drive.upload(None, files, &place, &[], now)
                    });
                    out.join(next);
                }
                Goes::Version(file, seen) => {
                    for source in sources {
                        let copy = source.source.clone();
                        let (begun, next) = self.with(accounts, now, |drive, now| {
                            drive.replace(&file, seen, source, now)
                        });
                        out.join(next);
                        if let Err(why) = begun {
                            out.tells.push(why);
                            out.chores.extend(self.copying(Copying::Free(copy)));
                        }
                    }
                }
            }
        }
        out
    }

    /// Once the store has said what still goes to the server: deletes every other copy that an
    /// earlier run left.
    pub fn sweep(&mut self) -> Option<Chore> {
        if self.has_swept || !self.drive().is_ready() {
            return None;
        }
        self.has_swept = true;
        let sources = self.drive().sources().map(str::to_owned).collect();
        self.copying(Copying::KeepOnly(sources))
    }

    /// Whether this person is in the workspace now.
    pub fn belongs(&mut self, accounts: &mut Accounts, is_in: bool, now: Now) -> Outcome {
        // Before that nobody knows what there is.
        if is_in || self.has_left || !self.drive().is_ready() {
            self.has_left &= !is_in;
            return Outcome::default();
        }
        self.has_left = true;
        self.call(accounts, now, |drive, now| drive.leave(now))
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
                let read = self.paging.read(accounts, self.number, (file, *page));
                out.dos.extend(read);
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
        let is_current = is_current && self.paging.is_of(&file, revision);
        let why = match self.paging.problem(&file) {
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
        let path = self.paging.column(&file).and_then(|column| {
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
            let renewed = (&file, is_refused);
            let paging = &mut self.paging;
            out.dos
                .extend(paging.renew(accounts, self.number, renewed, clock));
            return out;
        };
        let whole = Some(0..MOST_BYTES);
        if let Some((ticket, dos)) = accounts.fetch(self.number, &path, whole) {
            load.path = path;
            load.state = State::Fetching(ticket);
            out.dos.extend(dos);
        }
        out
    }

    /// An answer about the pages of a PDF. Nothing if it is about something else.
    fn paged(
        &mut self,
        accounts: &mut Accounts,
        ticket: u64,
        answer: &Result<String, Failure>,
        now: Now,
    ) -> Outcome {
        let clock = accounts.account(self.number);
        let clock = clock.map_or(now.unix, |account| time(account, now));
        let is_online = self.runner.drive().is_online();
        let mut out = Outcome::default();
        if let Some(file) = self.paging.answered(ticket, answer, is_online, clock) {
            for load in self.loads.waiting(&file) {
                out.join(self.fetch(accounts, load, now));
            }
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

    /// The same, and a player wants the part next that begins at `from`.
    pub fn wants(
        &mut self,
        accounts: &mut Accounts,
        (load, from): (u64, u64),
        now: Now,
    ) -> Outcome {
        let state = self.loads.get_mut(load).map(|load| &mut load.state);
        let Some(State::Coming(part)) = state else {
            return Outcome::default();
        };
        match part.take() {
            Some(part) => self.call(accounts, now, |drive, now| {
                drive.wrote_and_wants(part, from, now)
            }),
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
    pub(super) fn follow(
        &mut self,
        accounts: &mut Accounts,
        wanted: Wanted,
        region: Region,
        now: Now,
    ) -> Outcome {
        let mut out = Outcome::default();
        let old = std::mem::replace(&mut self.wanted, wanted);
        // Whoever goes away from a question has said no.
        for act in self.asking.clone() {
            if !self.wanted.questions.contains(&act) {
                self.answered(act, Some(Take::Leave));
                out.join(self.call(accounts, now, |drive, now| {
                    drive.answer(act, Take::Leave, now)
                }));
            }
        }
        let asked = self.wanted.questions.iter().copied();
        let over = asked.filter(|act| !self.asking.contains(act));
        self.gone.extend(over.map(Gone::Question));
        for group in self.adding.questions() {
            if !self.wanted.tellings.contains(&group) {
                out.join(self.tell(accounts, (group, None), now));
                out.tells.push("Nothing was added.".to_owned());
            }
        }
        let groups = self.adding.questions();
        let shown = self.wanted.tellings.iter().copied();
        let over = shown.filter(|group| !groups.contains(group));
        self.gone.extend(over.map(Gone::Telling));
        let left = self.handing.keys().copied();
        let left = left.filter(|load| !self.wanted.handing.contains(load));
        for load in left.collect::<Vec<_>>() {
            out.chores.extend(self.hand(load, Take::Leave));
        }
        let shown = self.wanted.handing.iter().copied();
        let over = shown.filter(|load| !self.handing.contains_key(load));
        self.gone.extend(over.map(Gone::Handing));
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
        for file in self.wanted.versions.clone() {
            if !old.versions.contains(&file) {
                out.join(self.call(accounts, now, |drive, now| drive.history(&file, now)));
            }
        }
        out.join(self.follow_google(accounts, &old, region, now));
        out.join(self.follow_old(accounts, now));
        self.follow_names(now);
        let drive = self.runner.drive();
        self.shared.retain(|file, shared| {
            let own = drive.file(file).and_then(|sheet| sheet.file());
            own.is_some_and(|own| own.people == shared.before)
        });
        let pdfs = self.wanted.files.iter().filter_map(|file| {
            let sheet = drive.file(file).filter(|sheet| !sheet.fresh().is_gone())?;
            let is_pdf = matches!(sheet.shown()?.viewer, Viewer::Pages(_));
            is_pdf.then(|| Some((file.clone(), sheet.file()?.revision)))?
        });
        let pdfs = pdfs.collect();
        let paging = &mut self.paging;
        out.dos
            .extend(paging.follow(accounts, self.number, pdfs, drive.is_online()));
        for (file, reading) in &mut self.readings {
            let sheet = drive.file(file);
            let revision = sheet.and_then(|sheet| Some(sheet.content()?.0));
            reading.follow(sheet, revision, region);
        }
        for ((file, revision), reading) in &mut self.old {
            reading.follow(drive.file(file), Some(*revision), region);
        }
        out
    }

    /// Reads older versions that are shown.
    fn follow_old(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        let wanted = self.wanted.old.clone();
        self.old.retain(|own, _| wanted.contains(own));
        for own in wanted {
            let (file, revision) = own.clone();
            self.old.entry(own).or_default();
            let drive = self.runner.drive();
            let waits = drive.file(&file).is_some_and(|sheet| {
                let is_new = sheet.content_of(revision).is_none();
                is_new && sheet.can_read() && sheet.problem(revision).is_none()
            });
            // Asking once more for one that is on its way changes nothing.
            if waits && drive.is_online() {
                out.join(self.call(accounts, now, |drive, now| {
                    drive.read_version(&file, revision, now)
                }));
            }
        }
        out
    }

    /// A name that somebody typed goes with its screen.
    fn follow_names(&mut self, now: Now) {
        let wanted = &self.wanted.names;
        self.names.retain(|file, _| wanted.contains(file));
        self.held.retain(|file, _| wanted.contains(file));
        self.remember(now);
    }

    fn words(&self) -> String {
        if self.names.is_empty() {
            return String::new();
        }
        let names: Vec<(&Id, &String)> = self.names.iter().collect();
        serde_json::to_string(&names).unwrap_or_default()
    }

    fn remember(&mut self, now: Now) {
        let words = self.words();
        self.keeper.remember(&words, now);
    }

    fn page(&self, file: &Id) -> Option<paper::Page> {
        let known = known_name(self.known(file)?);
        let name = self.name_of(file);
        let empty = Held::default();
        let held = self.held.get(file).unwrap_or(&empty);
        let is_saving = self.acts_on(file).any(|(_, doing)| doing == Doing::Name);
        let state = if is_saving {
            Some(("Saving…", false))
        } else if name.trim().is_empty() {
            Some(("Enter a name.", true))
        } else if name.trim().len() > MOST_IN_NAME {
            Some(("This name is too long.", true))
        } else {
            None
        };
        let mut buttons = vec![];
        if state.is_none() && name.trim() != known {
            let save = super::action(self.number, super::Act::Rename(file.clone()));
            buttons.push(Button::main(save, "Save"));
        }
        let field = paper::Field {
            label: "Name",
            fill: held.fill(&name),
            state: state.map(|(words, needs)| (words.to_owned(), needs)),
            ..paper::Field::default()
        };
        Some(paper::Page {
            fields: vec![field],
            buttons,
            has_marks: false,
            starts_in: (!is_saving).then_some(0),
        })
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
            let named = file.people.iter().map(|person| &person.user);
            for user in [&file.saved_by, &file.owner].into_iter().chain(named) {
                if !all.contains(user) {
                    all.push(user.clone());
                }
            }
        }
        // Whom to ask about a link.
        let open = self.wanted.files.iter().filter_map(|file| drive.file(file));
        for holder in open
            .flat_map(|sheet| sheet.links())
            .filter_map(|(_, link)| link?.holder.as_ref())
        {
            if !all.contains(holder) {
                all.push(holder.clone());
            }
        }
        for file in &self.wanted.versions {
            let versions = drive.file(file).and_then(|sheet| sheet.versions());
            for version in versions.into_iter().flat_map(|own| own.latest_first()) {
                if !all.contains(&version.author) {
                    all.push(version.author.clone());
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
        let is_same = self.channels.as_ref().is_some_and(|before| {
            let there = account.lists.channels().map(|own| &own.id);
            there.eq(before)
        });
        if is_same {
            return Outcome::default();
        }
        let all: Vec<_> = account.lists.channels().cloned().collect();
        self.channels = Some(all.iter().map(|own| own.id.clone()).collect());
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

    /// The store has the names that somebody typed. Returns what the person has to know of it.
    pub fn kept(&mut self, account: u64, what: Kept, now: Now) -> Option<String> {
        let desk = self.0.get_mut(&account)?;
        match what {
            Kept::Opened(words) => {
                let names: Vec<(Id, String)> = serde_json::from_str(&words).unwrap_or_default();
                // Nothing that was typed since is replaced.
                for (file, name) in names {
                    desk.names.entry(file).or_insert(name);
                }
                desk.keeper.opened(&words);
                desk.remember(now);
                None
            }
            other => desk.keeper.hear(other, now),
        }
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

impl Desks {
    /// Whether this phone has something for Drive that the server doesn't have, and that goes with
    /// the account: a file on its way, one that waits for an answer, or a change. Nothing until the
    /// store has said what an earlier run left.
    pub(crate) fn has_unsaved(&self, account: u64) -> Option<bool> {
        let desk = self.of(account)?;
        let is_sent = |own: &Going| matches!(own.stage, Stage::Done(_));
        let uploads = desk.drive().uploads();
        let mut coming = desk.adding.items();
        let mut names = desk.names.iter();
        let has = uploads.iter().any(|own| !is_sent(own))
            || coming.any(|(_, item)| !matches!(item.state, adding::State::Lost(_)))
            || !desk.acts.is_empty()
            || names.any(|(file, name)| {
                let known = desk.known(file).map(known_name);
                known.as_ref() != Some(name)
            });
        let is_known = desk.drive().is_ready() && desk.keeper.is_open();
        (has || is_known).then_some(has)
    }
}

impl sections::Part for Desks {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Outcome {
        let mut out = Outcome::default();
        match told {
            Told::Ready { .. } | Told::SignedIn { .. } => {
                let there: Vec<u64> = accounts.signed_in().map(|one| one.number).collect();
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
                    if let Told::Answer { ticket, answer, .. } = told {
                        out.join(desk.paged(accounts, *ticket, answer, now));
                    }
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
        let desks = self.0.values();
        let wakes = desks.flat_map(|desk| [desk.wake, desk.look_at, desk.keeper.wake()]);
        wakes.flatten().min()
    }

    fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for desk in self.0.values_mut() {
            out.join(desk.look_now(accounts, now));
            if desk.keeper.is_due(now) {
                let words = desk.words();
                out.errands.extend(desk.keeper.write_down(words));
            }
            if desk.wake.is_some_and(|at| at <= now.ticks) {
                out.join(desk.call(accounts, now, Drive::tick));
            }
        }
        out
    }

    fn is_busy(&self) -> bool {
        self.0.values().any(|desk| {
            let drive = desk.drive();
            drive.has_changes() || drive.is_writing() || desk.is_moving()
        })
    }

    /// The shared state writes down each thing as soon as the store is done with the one before.
    fn pause(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for desk in self.0.values_mut() {
            // Before the mark that says when the store has everything.
            out.join(desk.call(accounts, now, Drive::rest));
            let words = desk.words();
            out.errands.extend(desk.keeper.rest(words));
            desk.is_resting = true;
            out.errands.push(desk.store(Job::Rest));
        }
        out
    }

    fn is_resting(&self) -> bool {
        let mut desks = self.0.values();
        desks.any(|desk| desk.is_resting || desk.keeper.is_resting())
    }

    fn go_on(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        for desk in self.0.values_mut() {
            desk.is_resting = false;
            desk.keeper.go_on();
        }
        Outcome::default()
    }

    fn page(&self, _: &Accounts, (account, paper): (u64, &Paper), _: Now) -> Option<paper::Page> {
        let Paper::Drive(Text::Name(file)) = paper else {
            return None;
        };
        self.of(account)?.page(file)
    }

    fn held(&mut self, (account, paper, field): At<'_>) -> Option<&mut Held> {
        let Paper::Drive(Text::Name(file)) = paper else {
            return None;
        };
        let desk = self.0.get_mut(&account).filter(|_| field == 0)?;
        Some(desk.held.entry(file.clone()).or_default())
    }

    fn wrote(
        &mut self,
        _: &mut Accounts,
        (account, paper, field): At<'_>,
        typing: Typing,
        now: Now,
    ) -> Outcome {
        if let (Paper::Drive(Text::Name(file)), Some(desk)) = (paper, self.0.get_mut(&account))
            && field == 0
        {
            let known = desk.name_of(file);
            let held = desk.held.entry(file.clone()).or_default();
            let both = held.wrote(typing.text, typing.chosen, typing.is_composing, &known);
            if both != known {
                desk.names.insert(file.clone(), both);
                desk.remember(now);
            }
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
            Self::Name(file) => wanted.names.push(file.clone()),
            Self::Versions(file) => wanted.versions.push(file.clone()),
            Self::Version(file, revision) => {
                // It says who saved it, and when.
                wanted.versions.push(file.clone());
                wanted.old.push((file.clone(), *revision));
            }
            Self::Question(act) => wanted.questions.push(*act),
            Self::Telling(group) => wanted.tellings.push(*group),
            Self::Google => wanted.is_google = true,
            Self::Ending(file, link) => wanted.endings.push((file.clone(), link.clone())),
            Self::Linking(file) => {
                wanted.is_google = true;
                wanted.linking = Some(file.clone());
            }
            Self::Doc(doc) | Self::DocRow(doc, ..) => {
                if !wanted.docs.contains(doc) {
                    wanted.docs.push(doc.clone());
                }
            }
            Self::Handing(load) => wanted.handing.push(*load),
            Self::Moving | Self::Transfer(_) => {}
            Self::File(_)
            | Self::Film(_)
            | Self::About(_)
            | Self::Row(..)
            | Self::Page(..)
            | Self::Sharing(_) => {}
        }
        if let Some(file) = self.file()
            && !wanted.files.contains(file)
        {
            wanted.files.push(file.clone());
        }
    }
}
