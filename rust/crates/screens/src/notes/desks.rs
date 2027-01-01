//! The notes of every account that is signed in: the notebook, what is open of it, and what
//! the fields have.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Accounts, Now as Clock, Told};
use aulora_api::{
    Id,
    notes::{Folder, Tag},
};
use aulora_notebook::{Against, Back, Doing, Notebook, Now, Out, Runner, Say, State, Step, words};

use super::{Name, Pane};
use crate::{
    Errand,
    chat::Hint,
    input::{Held, one_line},
    paper::{At, Page, Paper, Typing},
    prose::{Line, lines},
    sections::{Fits, Outcome, Part},
    stores::Work,
};

/// The fields of a note that someone writes in.
#[derive(Debug, Default)]
pub(super) struct Writing {
    pub title: Held,
    pub body: Held,
    /// The notebook knows that someone writes. That needs the note itself, which comes later
    /// after a restart.
    has_begun: bool,
}

/// What someone changes, as it was when they began. Others can change it meanwhile.
#[derive(Debug)]
pub(super) enum Began {
    /// It is something new, or gone.
    Nothing,
    Folder(Folder),
    Tag(Tag),
}

/// What someone gives a name to.
#[derive(Debug)]
pub(super) struct Naming {
    /// Tells it from any other one that was open, also for the same thing.
    pub number: u64,
    pub name: Name,
    pub began: Began,
    pub text: String,
    /// Only for a tag.
    pub color: String,
    pub held: Held,
    pub problem: Option<String>,
    /// The server hasn't answered yet about this name and color. Someone can write on meanwhile.
    pub sent: Option<(String, String)>,
    /// The name that the server has taken, if something else stood in the field by then.
    pub done: Option<String>,
    /// Whether this person may write in a note that they make.
    pub writes: bool,
}

/// What follows once the server has done something.
#[derive(Clone, Copy, Debug)]
pub(super) enum After {
    Nothing,
    /// Closes the first pane that fits, with everything on top of it.
    Close(Fits),
    /// What someone gave a name to is there. That is the [`Naming`] with this number.
    Named(u64),
}

/// A text as rows, for as long as it is the same.
#[derive(Debug, Default)]
struct Prose {
    text: String,
    lines: Vec<Line>,
}

pub(super) struct Desk {
    runner: Runner,
    wake: Option<u64>,
    /// What was open at the last look.
    panes: Vec<Pane>,
    /// The notes that are open for them. Each is held once, however many show it.
    notes: BTreeSet<Id>,
    /// Those whose history someone looks at.
    histories: BTreeSet<Id>,
    /// The version that is compared, and with what.
    version: Option<(Id, i64)>,
    pub against: Against,
    pub writing: BTreeMap<Id, Writing>,
    pub naming: Option<Naming>,
    /// How many there were.
    named: u64,
    /// The folder that someone chooses a place for, as it was when they began.
    placing: Option<Folder>,
    acts: BTreeMap<u64, After>,
    /// What someone wrote in a note becomes a note of its own.
    pub moves: bool,
    /// As it is in the field.
    pub search: String,
    prose: BTreeMap<Id, Prose>,
    is_resting: bool,
}

fn is_ours(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Notes(_))
}

pub(super) fn is_note(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Notes(Pane::Note(_)))
}

fn is_name(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Notes(Pane::Name(_)))
}

fn is_history(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Notes(Pane::History(_)))
}

impl Desk {
    fn new(runner: Runner) -> Self {
        Self {
            runner,
            wake: None,
            panes: vec![],
            notes: BTreeSet::new(),
            histories: BTreeSet::new(),
            version: None,
            against: Against::Before,
            writing: BTreeMap::new(),
            naming: None,
            named: 0,
            placing: None,
            acts: BTreeMap::new(),
            moves: false,
            search: String::new(),
            prose: BTreeMap::new(),
            is_resting: false,
        }
    }

    pub fn book(&self) -> &Notebook {
        self.runner.book()
    }

    pub fn clock(&self, accounts: &Accounts, now: Clock) -> Now {
        self.runner.clock(accounts, now)
    }

    /// Whether somebody else has moved this folder since someone began to choose a place for it.
    pub fn was_moved(&self, folder: &Id) -> bool {
        let seen = self.placing.as_ref().filter(|seen| seen.id == *folder);
        let both = seen.zip(self.book().shelves());
        // One's own move can be here before its answer.
        self.acts.is_empty() && both.is_some_and(|(seen, all)| all.folder_since(seen).moved)
    }

    /// Whether a screen closes with the next answer. Its rows have done what they are for.
    pub fn is_closing(&self) -> bool {
        let mut all = self.acts.values();
        all.any(|after| matches!(after, After::Close(_)))
    }

    /// The rows of a note that is open.
    pub fn lines(&self, note: &Id) -> &[Line] {
        self.prose.get(note).map_or(&[], |prose| &prose.lines)
    }

    /// Reads the texts that are others by now. That takes a while for a long one, so it isn't
    /// done with every letter that someone types: nobody sees it then.
    fn read(&mut self) {
        let Self {
            runner,
            notes,
            prose,
            ..
        } = self;
        prose.retain(|note, _| notes.contains(note));
        for note in &*notes {
            let Some(page) = runner.book().page(note) else {
                continue;
            };
            let own = prose.entry(note.clone()).or_default();
            if own.text != page.body() {
                page.body().clone_into(&mut own.text);
                own.lines = lines(page.body());
            }
        }
    }

    /// Passes on what a call wants.
    fn carried(&mut self, account: u64, step: Step, now: Clock) -> Outcome {
        self.wake = step.wake.map(|after| now.ticks + after);
        let jobs = step.jobs.into_iter();
        let mut out = Outcome {
            dos: step.dos,
            errands: jobs
                .map(|job| {
                    let work = Work::Notes(job);
                    Errand::Run { account, work }
                })
                .collect(),
            ..Outcome::default()
        };
        let mut says = step.says.into_iter().peekable();
        while let Some(say) = says.next() {
            // A new note comes right before what its act has to say.
            let act = match says.peek() {
                Some(Say::Acted { act, .. }) => Some(*act),
                _ => None,
            };
            match say {
                Say::Created(note) => self.created(account, note, act, &mut out),
                say => self.said(account, say, &mut out),
            }
        }
        out
    }

    /// The screen with this name, if what was sent from it still stands there.
    fn is_as_sent(&self, number: u64) -> bool {
        let naming = self.naming.as_ref().filter(|own| own.number == number);
        naming.is_some_and(Naming::is_as_sent)
    }

    /// A note is there that someone made here with this act, or of what they wrote in another one.
    fn created(&mut self, account: u64, note: Id, act: Option<u64>, out: &mut Outcome) {
        let pane = |pane| (account, crate::Pane::Notes(pane));
        if let Some(After::Named(number)) = act.and_then(|act| self.acts.get(&act)) {
            // Whoever has closed that screen or writes the next name isn't taken away from it.
            if !self.is_as_sent(*number) {
                return;
            }
            out.opens.push(pane(Pane::Note(note.clone())));
            // It is empty, so the next thing is to write in it.
            if self.naming.as_ref().is_some_and(|naming| naming.writes) {
                out.opens.push(pane(Pane::Write(note)));
            }
        } else if std::mem::take(&mut self.moves) {
            out.closes.push((account, is_note));
            out.opens.push(pane(Pane::Note(note)));
        }
    }

    /// Someone gives a name to this now, or to nothing.
    fn asks_name(&mut self, name: Option<&Name>) {
        if self.naming.as_ref().map(|naming| &naming.name) == name {
            return;
        }
        self.named += 1;
        let (number, book) = (self.named, self.runner.book());
        self.naming = name.map(|name| Naming::new(number, name.clone(), book));
    }

    /// The server has answered what was sent from the screen with this number. Only that one hears
    /// of it, and it closes only if nobody has written on there.
    fn answered(
        &mut self,
        account: u64,
        number: u64,
        result: Result<(), String>,
        out: &mut Outcome,
    ) {
        if result.is_ok() && self.is_as_sent(number) {
            self.naming = None;
            return out.closes.push((account, is_name));
        }
        let naming = self.naming.as_mut().filter(|own| own.number == number);
        match (result, naming) {
            (Ok(()), Some(naming)) => naming.goes_on(),
            (Err(why), Some(naming)) => {
                naming.sent = None;
                naming.problem = Some(why);
            }
            (Ok(()), None) => {}
            (Err(why), None) => out.tells.push(why),
        }
    }

    fn said(&mut self, account: u64, say: Say, out: &mut Outcome) {
        match say {
            // Access has ended, and only the stream itself says that for certain.
            Say::Library if self.book().state() == State::Hidden => {
                self.prose.clear();
                (self.naming, self.placing) = (None, None);
                out.closes.push((account, is_ours));
            }
            // The app draws again after each call.
            Say::Library | Say::Note(_) | Say::Found => {}
            Say::Acted { act, result } => match (self.acts.remove(&act), result) {
                (Some(After::Close(which)), Ok(())) => out.closes.push((account, which)),
                (Some(After::Named(number)), result) => {
                    self.answered(account, number, result, out);
                }
                (Some(_), Err(why)) => out.tells.push(why),
                (Some(After::Nothing), Ok(())) | (None, _) => {}
            },
            Say::Created(note) => self.created(account, note, None, out),
            Say::Restored(_) => {
                out.closes.push((account, is_history));
                let words = "This version is the note’s text again";
                out.hints.push(Hint::Say(words.into()));
            }
            Say::Tell { why, .. } => {
                self.moves = false;
                out.tells.push(why);
            }
            Say::Rescue(words) => {
                let words = words.into_iter().map(|own| (account, own.text));
                out.rescued.extend(words);
            }
            Say::Rested => self.is_resting = false,
        }
    }
}

#[derive(Default)]
pub(crate) struct Desks {
    desks: BTreeMap<u64, Desk>,
}

impl Desks {
    pub fn accounts(&self) -> Vec<u64> {
        self.desks.keys().copied().collect()
    }

    /// Whether someone wrote something in a note, open or not, that the server doesn't have.
    /// Nothing until the store has said what an earlier run left.
    pub fn has_unsaved(&self, account: u64) -> Option<bool> {
        let book = self.desks.get(&account)?.book();
        let has = book.unsaved().next().is_some();
        (has || book.knows_unsaved()).then_some(has)
    }

    pub(super) fn get(&self, account: u64) -> Option<&Desk> {
        self.desks.get(&account)
    }

    pub(super) fn get_mut(&mut self, account: u64) -> Option<&mut Desk> {
        self.desks.get_mut(&account)
    }

    /// Lets the notes of an account decide something. The rows of a text stay as they were.
    fn call(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        now: Clock,
        call: impl FnOnce(&mut Notebook, Now) -> Out,
    ) -> Outcome {
        let Some(desk) = self.desks.get_mut(&account) else {
            return Outcome::default();
        };
        let ((), step) = desk
            .runner
            .with(accounts, now, |book, now| ((), call(book, now)));
        desk.carried(account, step, now)
    }

    /// The same, and then everything is up to date.
    pub(super) fn with(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        now: Clock,
        call: impl FnOnce(&mut Notebook, Now) -> Out,
    ) -> Outcome {
        let mut out = self.call(accounts, account, now, call);
        out.join(self.keep_up(accounts, account, now));
        out
    }

    /// The same for something that the server has to do.
    pub(super) fn act(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        now: Clock,
        after: After,
        call: impl FnOnce(&mut Notebook, Now) -> (u64, Out),
    ) -> Outcome {
        let Some(desk) = self.desks.get_mut(&account) else {
            return Outcome::default();
        };
        let (act, step) = desk.runner.with(accounts, now, call);
        // The answer to one that can't even leave is in the step already.
        desk.acts.insert(act, after);
        let mut out = desk.carried(account, step, now);
        out.join(self.keep_up(accounts, account, now));
        out
    }

    /// Whatever has changed: begins to write where that waits for the note, ends it where
    /// nobody writes, and reads the texts and names that are new.
    fn keep_up(&mut self, accounts: &mut Accounts, account: u64, now: Clock) -> Outcome {
        let mut out = Outcome::default();
        let Some(desk) = self.desks.get_mut(&account) else {
            return out;
        };
        let clock = desk.clock(accounts, now);
        let (mut begins, mut ends, mut people) = (vec![], vec![], vec![]);
        let book = desk.runner.book();
        for note in &desk.notes {
            let Some(page) = book.page(note) else {
                continue;
            };
            people.extend(page.note().map(|note| note.summary.last_editor.clone()));
            let entries = page.history().and_then(|history| history.entries());
            people.extend(entries.into_iter().flatten().map(|one| one.actor.clone()));
            match desk.writing.get_mut(note) {
                Some(writing) if writing.has_begun => {}
                Some(writing) => {
                    let there = page.note().is_some() && !page.is_gone();
                    if there && book.may(Doing::Edit, clock).is_ok() {
                        writing.has_begun = true;
                        begins.push(note.clone());
                    }
                }
                // An earlier start left something unsaved, and someone only reads now.
                None if page.is_writing() => ends.push(note.clone()),
                None => {}
            }
        }
        if !people.is_empty() {
            out.dos.extend(accounts.ask_names(account, people));
        }
        for note in begins {
            out.join(self.call(accounts, account, now, |book, now| {
                book.begin_writing(&note, now)
            }));
        }
        for note in ends {
            out.join(self.call(accounts, account, now, |book, now| {
                book.end_writing(&note, now)
            }));
        }
        if let Some(desk) = self.desks.get_mut(&account) {
            desk.read();
        }
        out
    }

    /// Opens the notes of whatever is open now, and closes the others. Nothing if that is the
    /// same as before.
    pub fn follow(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        panes: Vec<Pane>,
        now: Clock,
    ) -> Option<Outcome> {
        let desk = self.desks.get_mut(&account)?;
        if desk.panes == panes {
            return None;
        }
        desk.panes.clone_from(&panes);
        let mut out = Outcome::default();
        let notes: BTreeSet<Id> = panes.iter().filter_map(Pane::note).cloned().collect();
        let old = std::mem::replace(&mut desk.notes, notes.clone());

        // Whoever stops writing is done before the note closes.
        let written: BTreeSet<&Id> = panes
            .iter()
            .filter_map(|pane| match pane {
                Pane::Write(note) => Some(note),
                _ => None,
            })
            .collect();
        let before: Vec<Id> = desk.writing.keys().cloned().collect();
        desk.writing.retain(|note, _| written.contains(note));
        for note in written {
            desk.writing.entry(note.clone()).or_default();
        }
        let done = before.into_iter();
        let done: Vec<Id> = done
            .filter(|note| !desk.writing.contains_key(note))
            .collect();

        let histories = panes.iter().filter_map(|pane| match pane {
            Pane::History(note) | Pane::Version(note, _) => Some(note.clone()),
            _ => None,
        });
        let histories: BTreeSet<Id> = histories.collect();
        let looked = std::mem::replace(&mut desk.histories, histories.clone());
        let version = panes.iter().rev().find_map(|pane| match pane {
            Pane::Version(note, number) => Some((note.clone(), *number)),
            _ => None,
        });
        let compared = std::mem::replace(&mut desk.version, version.clone());
        if version != compared {
            desk.against = Against::Before;
        }
        let against = desk.against;

        let name = panes.iter().rev().find_map(|pane| match pane {
            Pane::Name(name) => Some(name),
            _ => None,
        });
        desk.asks_name(name);
        let target = panes.iter().rev().find_map(|pane| match pane {
            Pane::Into(folder) => Some(folder),
            _ => None,
        });
        if desk.placing.as_ref().map(|seen| &seen.id) != target {
            let shelves = desk.runner.book().shelves();
            desk.placing = target.and_then(|id| shelves?.folder(id).cloned());
        }
        let ends_search = !panes.contains(&Pane::Search) && !desk.search.is_empty();
        if ends_search {
            desk.search.clear();
        }

        let mut run = |call: &mut dyn FnMut(&mut Notebook, Now) -> Out| {
            out.join(self.call(accounts, account, now, call));
        };
        if !panes.is_empty() {
            run(&mut |book, now| book.open_library(now));
        }
        for note in notes.difference(&old) {
            run(&mut |book, now| book.open(note, now));
        }
        for note in &done {
            run(&mut |book, now| book.end_writing(note, now));
        }
        for note in histories.difference(&looked) {
            run(&mut |book, now| book.look_back(note, now));
        }
        if version != compared {
            match (&version, &compared) {
                (Some((note, number)), _) => {
                    run(&mut |book, now| book.compare(note, *number, against, now));
                }
                (None, Some((note, _))) => run(&mut |book, now| book.stop_comparing(note, now)),
                (None, None) => {}
            }
        }
        for note in looked.difference(&histories) {
            run(&mut |book, now| book.look_away(note, now));
        }
        for note in old.difference(&notes) {
            run(&mut |book, now| book.close(note, now));
        }
        if ends_search {
            run(&mut |book, now| book.look_for("", now));
        }
        out.join(self.keep_up(accounts, account, now));
        Some(out)
    }

    /// Gives every account its notes, and lets go of those that are gone.
    fn settle(&mut self, accounts: &mut Accounts, now: Clock) -> Outcome {
        let mut out = Outcome::default();
        let all = accounts.signed_in();
        let there: Vec<(u64, Id)> = all.map(|one| (one.number, one.kept.user.clone())).collect();
        self.desks
            .retain(|number, _| there.iter().any(|(own, _)| own == number));
        for (number, me) in there {
            if self.desks.contains_key(&number) {
                continue;
            }
            let (runner, step) = Runner::new(accounts, number, me, now);
            let desk = self.desks.entry(number).or_insert(Desk::new(runner));
            out.join(desk.carried(number, step, now));
        }
        out
    }

    pub fn back(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        backs: Vec<Back>,
        now: Clock,
    ) -> Outcome {
        let Some(desk) = self.desks.get_mut(&account) else {
            return Outcome::default();
        };
        let step = desk.runner.back(accounts, backs, now);
        let mut out = desk.carried(account, step, now);
        out.join(self.keep_up(accounts, account, now));
        out
    }

    fn all(
        &mut self,
        accounts: &mut Accounts,
        now: Clock,
        call: impl Fn(&mut Notebook, Now) -> Out,
    ) -> Outcome {
        let mut out = Outcome::default();
        for account in self.accounts() {
            out.join(self.with(accounts, account, now, &call));
        }
        out
    }
}

impl Naming {
    fn new(number: u64, name: Name, book: &Notebook) -> Self {
        let shelves = book.shelves();
        let mut color = words::COLORS[0].1.to_owned();
        let began = match &name {
            Name::Rename(id) => {
                let folder = shelves.and_then(|all| all.folder(id));
                folder.cloned().map_or(Began::Nothing, Began::Folder)
            }
            Name::EditTag(id) => {
                let tags = shelves.map(|all| all.tags()).unwrap_or_default();
                let tag = tags.into_iter().find(|tag| tag.id == *id);
                tag.cloned().map_or(Began::Nothing, Began::Tag)
            }
            Name::Note(_) | Name::Folder(_) | Name::Tag => Began::Nothing,
        };
        let text = match &began {
            Began::Nothing => String::new(),
            Began::Folder(folder) => folder.name.clone(),
            Began::Tag(tag) => {
                color.clone_from(&tag.color);
                tag.name.clone()
            }
        };
        Self {
            number,
            name,
            began,
            text,
            color,
            held: Held::default(),
            problem: None,
            sent: None,
            done: None,
            writes: false,
        }
    }

    /// The server hasn't answered yet.
    pub fn waits(&self) -> bool {
        self.sent.is_some()
    }

    /// It is on its way as it stands here now.
    pub fn sends(&mut self, writes: bool) {
        (self.done, self.writes) = (None, writes);
        self.sent = Some((self.text.clone(), self.color.clone()));
    }

    fn is_as_sent(&self) -> bool {
        let sent = self.sent.as_ref();
        sent.is_some_and(|(text, color)| *text == self.text && *color == self.color)
    }

    /// The server has what was sent, and someone has written on since. What they change now is what
    /// they have just saved.
    fn goes_on(&mut self) {
        let Some((text, color)) = self.sent.take() else {
            return;
        };
        let name = text.trim().to_owned();
        match &mut self.began {
            Began::Nothing => {}
            Began::Folder(folder) => folder.name.clone_from(&name),
            Began::Tag(tag) => (tag.name, tag.color) = (name.clone(), color),
        }
        self.done = Some(name);
    }
}

impl Part for Desks {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Clock) -> Outcome {
        match told {
            Told::Ready { .. } | Told::SignedIn { .. } => self.settle(accounts, now),
            Told::Left { number, .. } => {
                self.desks.remove(number);
                Outcome::default()
            }
            Told::News { number, .. } | Told::Answer { number, .. } => {
                let Some(desk) = self.desks.get_mut(number) else {
                    return Outcome::default();
                };
                let step = desk.runner.told(accounts, told, now);
                let mut out = desk.carried(*number, step, now);
                out.join(self.keep_up(accounts, *number, now));
                out
            }
            _ => Outcome::default(),
        }
    }

    fn wake(&self) -> Option<u64> {
        self.desks.values().filter_map(|desk| desk.wake).min()
    }

    fn tick(&mut self, accounts: &mut Accounts, now: Clock) -> Outcome {
        let mut out = Outcome::default();
        let is_due = |desk: &Desk| desk.wake.is_some_and(|at| at <= now.ticks);
        let due = self.desks.iter().filter(|(_, desk)| is_due(desk));
        for account in due.map(|(account, _)| *account).collect::<Vec<_>>() {
            out.join(self.with(accounts, account, now, Notebook::tick));
        }
        out
    }

    fn is_busy(&self) -> bool {
        self.desks.values().any(|desk| {
            let mut unsaved = desk.book().unsaved();
            !desk.acts.is_empty()
                || unsaved.any(|(_, page)| !page.is_kept())
                || desk.book().has_undeleted()
        })
    }

    fn pause(&mut self, accounts: &mut Accounts, now: Clock) -> Outcome {
        for desk in self.desks.values_mut() {
            desk.is_resting = true;
        }
        self.all(accounts, now, Notebook::pause)
    }

    fn is_resting(&self) -> bool {
        self.desks.values().any(|desk| desk.is_resting)
    }

    fn go_on(&mut self, accounts: &mut Accounts, now: Clock) -> Outcome {
        for desk in self.desks.values_mut() {
            desk.is_resting = false;
        }
        self.all(accounts, now, Notebook::tick)
    }

    fn page(&self, accounts: &Accounts, at: (u64, &Paper), now: Clock) -> Option<Page> {
        self.page_of(accounts, at, now)
    }

    fn held(&mut self, (account, paper, field): At<'_>) -> Option<&mut Held> {
        let desk = self.desks.get_mut(&account)?;
        match (paper, field) {
            (Paper::Note(note), 0) => Some(&mut desk.writing.get_mut(note)?.title),
            (Paper::Note(note), 1) => Some(&mut desk.writing.get_mut(note)?.body),
            (Paper::NoteName(name), 0) => {
                let naming = desk.naming.as_mut().filter(|own| own.name == *name)?;
                Some(&mut naming.held)
            }
            _ => None,
        }
    }

    /// What someone typed is one text with what others wrote meanwhile. The rows for reading
    /// follow with the next pause.
    fn wrote(
        &mut self,
        accounts: &mut Accounts,
        at: At<'_>,
        typing: Typing,
        now: Clock,
    ) -> Outcome {
        let (account, paper, field) = at;
        let desk = self.desks.get(&account);
        let known = desk.and_then(|desk| match paper {
            Paper::Note(note) => {
                let page = desk.book().page(note)?;
                let text = if field == 0 {
                    page.title()
                } else {
                    page.body()
                };
                Some((text.to_owned(), page.is_writing()))
            }
            Paper::NoteName(_) => Some((desk.naming.as_ref()?.text.clone(), true)),
            // They belong to other sections.
            Paper::Board(_)
            | Paper::Setting(..)
            | Paper::People(_)
            | Paper::Services(_)
            | Paper::Drive(_) => None,
        });
        let (Some((known, writes)), Some(held)) = (known, self.held(at)) else {
            return Outcome::default();
        };
        let Typing {
            text,
            chosen,
            is_composing,
        } = typing;
        let mut both = held.wrote(text, chosen, is_composing, &known);
        if field == 0 {
            // The title of a note, or a name.
            both = one_line(both);
        }
        let mut out = Outcome::default();
        if let Paper::Note(note) = paper {
            // Also if the word ends as it was. Nobody else gets half of one.
            let is_half = is_composing && writes;
            out.join(self.call(accounts, account, now, |book, now| {
                book.composes(note, is_half, now)
            }));
        }
        if both == known || !writes {
            return out;
        }
        match paper {
            Paper::Note(note) => {
                out.join(self.call(accounts, account, now, |book, now| {
                    if field == 0 {
                        book.typed_title(note, both, now)
                    } else {
                        book.typed_body(note, both, now)
                    }
                }));
                out
            }
            Paper::NoteName(_) => {
                let desk = self.desks.get_mut(&account);
                if let Some(naming) = desk.and_then(|desk| desk.naming.as_mut()) {
                    naming.text = both;
                    naming.problem = None;
                }
                Outcome::default()
            }
            Paper::Board(_)
            | Paper::Setting(..)
            | Paper::People(_)
            | Paper::Services(_)
            | Paper::Drive(_) => Outcome::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use aulora_account::{Chance, fixtures::id};
    use aulora_api::identity::Device;
    use aulora_client_notes::Which;
    use serde_json::json;

    use super::*;

    const NOW: Clock = Clock {
        ticks: 0,
        unix: 1_800_000_000_000,
    };
    const NOTE: Name = Name::Note(Which::All);

    /// Nothing is open yet.
    fn desk() -> Desk {
        let device = Device {
            name: "Pixel 8".into(),
            platform: "android".into(),
        };
        let chance = Chance {
            unit: || 1.,
            bytes: || Some([7; 64]),
        };
        let (mut accounts, _) = Accounts::new(device, chance);
        let (runner, _) = Runner::new(&mut accounts, 1, id("mira"), NOW);
        Desk::new(runner)
    }

    fn naming(desk: &mut Desk) -> &mut Naming {
        desk.naming.as_mut().unwrap()
    }

    /// This name is on its way under the number of the act.
    fn sends(desk: &mut Desk, act: u64, text: &str) {
        let own = naming(desk);
        own.text = text.into();
        own.sends(true);
        let number = own.number;
        desk.acts.insert(act, After::Named(number));
    }

    fn answers(desk: &mut Desk, act: u64, result: Result<&str, &str>) -> Outcome {
        let note = result.ok().map(|note| Say::Created(id(note)));
        let result = result.map(|_| ()).map_err(str::to_owned);
        let says = note.into_iter().chain([Say::Acted { act, result }]);
        let step = Step {
            says: says.collect(),
            ..Step::default()
        };
        desk.carried(1, step, NOW)
    }

    fn opened(out: &Outcome) -> Vec<Pane> {
        let all = out.opens.iter().filter_map(|(_, pane)| match pane {
            crate::Pane::Notes(pane) => Some(pane.clone()),
            _ => None,
        });
        all.collect()
    }

    #[test]
    fn a_new_note_opens_from_the_screen_that_made_it() {
        let mut desk = desk();
        desk.asks_name(Some(&NOTE));
        sends(&mut desk, 1, "Autumn");
        assert!(naming(&mut desk).waits());
        let out = answers(&mut desk, 1, Ok("a"));
        assert_eq!(opened(&out), [Pane::Note(id("a")), Pane::Write(id("a"))]);
        assert_eq!(out.closes.len(), 1);
        assert!(desk.naming.is_none());
    }

    #[test]
    fn what_someone_writes_while_they_wait_stays() {
        let mut desk = desk();
        desk.asks_name(Some(&NOTE));
        sends(&mut desk, 1, "Autmn");
        naming(&mut desk).text = "Autumn".into();
        let out = answers(&mut desk, 1, Ok("a"));
        assert!(out.opens.is_empty() && out.closes.is_empty());
        let own = naming(&mut desk);
        assert_eq!(own.text, "Autumn");
        assert!(!own.waits());
        assert_eq!(own.done.as_deref(), Some("Autmn"));
        // It can be sent now, and says nothing about the first one any more.
        sends(&mut desk, 2, "Autumn");
        assert_eq!(naming(&mut desk).done, None);
        let out = answers(&mut desk, 2, Ok("b"));
        assert_eq!(opened(&out)[0], Pane::Note(id("b")));
    }

    #[test]
    fn an_answer_is_nothing_to_the_next_screen() {
        let mut desk = desk();
        for act in 1..=3 {
            desk.asks_name(None);
            desk.asks_name(Some(&NOTE));
            sends(&mut desk, act, "Autumn");
        }
        // The same name, and still another screen.
        let out = answers(&mut desk, 1, Ok("a"));
        assert!(out.opens.is_empty() && out.closes.is_empty());
        let out = answers(&mut desk, 2, Err("There are too many notes."));
        assert_eq!(out.tells, ["There are too many notes."]);
        assert!(naming(&mut desk).waits());
        assert_eq!(naming(&mut desk).problem, None);
        let out = answers(&mut desk, 3, Err("There are too many notes."));
        assert!(out.tells.is_empty());
        let own = naming(&mut desk);
        assert_eq!(own.problem.as_deref(), Some("There are too many notes."));
        assert!(!own.waits());
    }

    #[test]
    fn whoever_writes_on_after_a_new_name_changes_that_one() {
        let mut desk = desk();
        desk.asks_name(Some(&Name::Rename(id("trips"))));
        let folder = json!({"id": "trips", "parent": null, "name": "Trips", "position": 0});
        naming(&mut desk).began = Began::Folder(serde_json::from_value(folder).unwrap());
        sends(&mut desk, 1, " Journeys ");
        naming(&mut desk).text = "Long journeys".into();
        answers(&mut desk, 1, Err("Offline"));
        sends(&mut desk, 2, " Journeys ");
        naming(&mut desk).text = "Long journeys".into();
        let step = Step {
            says: vec![Say::Acted {
                act: 2,
                result: Ok(()),
            }],
            ..Step::default()
        };
        desk.carried(1, step, NOW);
        let Began::Folder(folder) = &naming(&mut desk).began else {
            panic!("it is still that folder");
        };
        assert_eq!(folder.name, "Journeys");
    }

    #[test]
    fn a_note_of_what_someone_wrote_in_another_one_still_opens() {
        let mut desk = desk();
        desk.moves = true;
        let step = Step {
            says: vec![Say::Created(id("b"))],
            ..Step::default()
        };
        let out = desk.carried(1, step, NOW);
        assert_eq!(opened(&out), [Pane::Note(id("b"))]);
        assert_eq!(out.closes.len(), 1);
        assert!(!desk.moves);
    }
}
