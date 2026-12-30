//! Everything about the people of one account's workspace, and what is on its way for them.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Account, Accounts, Do, Now, Standing, Told, read};
use aulora_api::{
    Code, Command, Failure, Id,
    access::MemberChange,
    people::{MAX_LOOKUP, PeopleById, Person, Presence},
};
use aulora_api_client::News;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Listed, Of, Offer, Picture,
    known::{Known, picture},
    list::List,
    notes::Note,
    places::Doing,
};

pub(crate) const OFFLINE: &str = "You’re offline, so nothing was changed. Try again once you’re \
    connected.";
const NOT_SENT: &str = "This device couldn’t send that. Nothing was changed.";
const UNSURE: &str = "The server didn’t answer, so this may have worked or not. Look at how it is \
    now before you try again.";
pub(crate) const NEWER: &str =
    "The server gave an answer that this app can’t read. Update the app.";

/// How long to wait before a question that the server couldn't answer is asked again.
const AGAIN: u64 = 5_000;

/// How long to wait for others before people beside messages are asked for.
const GATHER: u64 = 100;

/// Whether to ask again after this, and when.
pub(crate) fn pause(failure: &Failure) -> Option<u64> {
    let passes = matches!(failure.code, Code::Unavailable | Code::RateLimited);
    passes.then(|| failure.retry_after_ms.unwrap_or(0).max(AGAIN))
}

/// What an app has to do after a call, all of it before the next one. Draw what is open again
/// after each step.
#[derive(Debug, Default)]
pub struct Step {
    /// For the network.
    pub dos: Vec<Do>,
    /// For the views, in this order.
    pub says: Vec<Say>,
    /// Call [`People::tick`] after so many milliseconds. It replaces the last one, also with
    /// nothing.
    pub wake: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Say {
    /// Read it out, and show it once.
    Tell(String),
    /// The conversation that someone wanted to start is there. Open it.
    Open(Id),
    /// The note about this person is saved.
    Saved(Id),
    /// This person isn't in the workspace any more. These are notes that they hadn't saved.
    /// Offer them for copying, once.
    Lost(Vec<String>),
}

/// One for each account.
pub struct People {
    pub(crate) number: u64,
    online: bool,
    known: Known,
    lists: BTreeMap<Of, List>,
    /// Those that other views show, such as beside messages.
    shown: BTreeSet<Id>,
    /// The people who are asked for now.
    looks: Vec<(u64, Vec<Id>)>,
    look_again: Option<u64>,
    pub(crate) notes: BTreeMap<Id, Note>,
    going: Vec<(Id, Doing)>,
    /// Conversations that the server has started and that aren't in the lists yet.
    opening: Vec<Id>,
    /// The channels whose newest message is asked for, to mark all of them as read.
    pub(crate) reading: Vec<(u64, Id)>,
}

/// The server's time, or this device's until that is known.
fn time(account: &Account, now: Now) -> i64 {
    account.server_time(now.ticks).unwrap_or(now.unix)
}

impl People {
    /// For the account with this number.
    pub fn new(number: u64) -> Self {
        Self {
            number,
            online: false,
            known: Known::default(),
            lists: BTreeMap::new(),
            shown: BTreeSet::new(),
            looks: vec![],
            look_again: None,
            notes: BTreeMap::new(),
            going: vec![],
            opening: vec![],
            reading: vec![],
        }
    }

    // People.

    /// Everything that is known about someone. Nothing if nobody has asked, or if they are gone.
    pub fn person(&self, user: &Id) -> Option<&Person> {
        self.known.get(user)
    }

    /// Whether someone is there. Nothing without a connection, because then nobody knows.
    pub fn presence(&self, user: &Id) -> Option<&Presence> {
        let person = self.known.get(user).filter(|_| self.online)?;
        Some(&person.presence)
    }

    /// What stands for someone, also before anything is known about them.
    pub fn picture(&self, user: &Id) -> Picture {
        let person = self.known.get(user);
        person.map_or_else(|| Picture::drawn(user), picture)
    }

    /// Views outside of the lists show these people now, instead of those of the last call.
    pub fn show(
        &mut self,
        accounts: &mut Accounts,
        people: impl IntoIterator<Item = Id>,
        now: Now,
    ) -> Step {
        self.shown = people.into_iter().collect();
        self.finish(accounts, Step::default(), now)
    }

    /// The server has said this about someone elsewhere, such as in their profile.
    pub fn meet(&mut self, person: Person) {
        self.known.meet(person);
    }

    // Lists of them.

    /// A view shows this list. Others share it.
    pub fn open(&mut self, accounts: &mut Accounts, of: Of, now: Now) -> Step {
        self.lists.entry(of).or_default().open();
        self.finish(accounts, Step::default(), now)
    }

    /// A view of it is gone. The search goes with the last one.
    pub fn close(&mut self, of: Of) {
        self.lists.retain(|own, list| *own != of || list.close());
    }

    /// Someone types a part of a name above this list.
    pub fn search(&mut self, accounts: &mut Accounts, of: Of, name: &str, now: Now) -> Step {
        if let Some(list) = self.lists.get_mut(&of) {
            list.search(name, now);
        }
        self.finish(accounts, Step::default(), now)
    }

    /// Looks for people whose name has this in it, at once, for [`Of::Found`]. That list is
    /// neither opened nor closed: without a name it is gone.
    pub fn find(&mut self, accounts: &mut Accounts, name: &str, now: Now) -> Step {
        if name.trim().is_empty() {
            self.lists.remove(&Of::Found);
        } else if self.searched(Of::Found) != name {
            self.lists.insert(Of::Found, List::named(name));
        }
        self.finish(accounts, Step::default(), now)
    }

    /// What is in that field.
    pub fn searched(&self, of: Of) -> &str {
        self.lists.get(&of).map_or("", List::name)
    }

    /// Someone is near the end of what is here.
    pub fn more(&mut self, accounts: &mut Accounts, of: Of, now: Now) -> Step {
        if let Some(list) = self.lists.get_mut(&of) {
            list.more();
        }
        self.finish(accounts, Step::default(), now)
    }

    pub fn listed(&self, of: Of) -> Listed<'_> {
        let list = self.lists.get(&of);
        list.map_or(
            Listed {
                groups: vec![],
                loading: true,
                old: !self.online,
                problem: None,
                more: false,
            },
            |list| list.listed(self.online, |user| self.known.get(user)),
        )
    }

    // What happens.

    /// What [`Accounts::told`] said. What isn't about this account changes nothing.
    pub fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Step {
        let mut step = Step::default();
        match told {
            Told::News { number, news } if *number == self.number => {
                self.hear(news, now, &mut step);
            }
            Told::Answer {
                number,
                ticket,
                answer,
            } if *number == self.number => {
                let is_newest = self.newest(accounts, *ticket, answer, now, &mut step);
                if !is_newest {
                    self.answered(*ticket, answer, now);
                }
            }
            _ => {}
        }
        self.finish(accounts, step, now)
    }

    /// The time of [`Step::wake`] is over.
    pub fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.finish(accounts, Step::default(), now)
    }

    /// The account leaves this device. Its unsaved notes, for copying.
    pub fn leave(mut self) -> Vec<String> {
        self.rescue()
    }

    fn rescue(&mut self) -> Vec<String> {
        self.notes.values_mut().filter_map(Note::rescue).collect()
    }

    fn hear(&mut self, news: &News, now: Now, step: &mut Step) {
        match news {
            // Whatever happened meanwhile, nobody has said it.
            News::Welcome { .. } => self.notes.values_mut().for_each(Note::doubt),
            News::Snapshot { stream, .. } if stream == "people" => {
                let (lists, shown) = (&self.lists, &self.shown);
                let listed = |user: &Id| lists.values().any(|list| list.has(user));
                self.known
                    .doubt(|user| shown.contains(user) || listed(user));
                self.lists.values_mut().for_each(List::doubt);
                self.look_again = None;
            }
            News::Event {
                stream,
                kind,
                data: Some(data),
                ..
            } => self.event(stream, kind, data, now),
            News::Done { op, output } => self.done(op, output, step),
            News::Failed { op, error } => self.failed(op, error, step),
            _ => {}
        }
    }

    fn stir(&mut self, now: Now) {
        for list in self.lists.values_mut() {
            list.stir(now);
        }
    }

    fn event(&mut self, stream: &str, kind: &str, data: &Value, now: Now) {
        match (stream, kind) {
            ("people", "presence") => {
                let mut moved = false;
                for presence in Vec::<Presence>::deserialize(data).unwrap_or_default() {
                    moved |= self.known.present(presence);
                }
                // Only the sections depend on that.
                if let Some(list) = self.lists.get_mut(&Of::Members).filter(|_| moved) {
                    list.stir(now);
                }
            }
            ("people", "profile") => {
                if let Ok(person) = Person::deserialize(data) {
                    self.known.meet(person);
                    self.stir(now);
                }
            }
            ("workspace", "member") => {
                if let Ok(change) = MemberChange::deserialize(data) {
                    if change.member.is_none() {
                        for list in self.lists.values_mut() {
                            list.remove(&change.user);
                        }
                    }
                    self.known.changed(change);
                    self.stir(now);
                }
            }
            ("workspace", "roles") => self.stir(now),
            (own, "note") if own.starts_with("user:") => {
                let about = data["id"].as_str().and_then(Id::new);
                if let Some(note) = about.and_then(|about| self.notes.get_mut(&about)) {
                    note.doubt();
                }
            }
            _ => {}
        }
    }

    fn answered(&mut self, ticket: u64, answer: &Result<String, Failure>, now: Now) {
        if let Some(at) = self.looks.iter().position(|(own, _)| *own == ticket) {
            let (_, wanted) = self.looks.remove(at);
            self.found(wanted, answer, now);
            return;
        }
        for list in self.lists.values_mut() {
            if let Some(found) = list.answered(ticket, answer, now) {
                for person in found {
                    self.known.meet(person);
                }
                return;
            }
        }
        for (about, note) in &mut self.notes {
            let saving = is_saving(&self.going, about);
            if note.answered(ticket, answer, saving, now) {
                return;
            }
        }
    }

    fn found(&mut self, wanted: Vec<Id>, answer: &Result<String, Failure>, now: Now) {
        let people = match answer {
            Ok(text) => read::<PeopleById>(text).unwrap_or_default(),
            Err(failure) => {
                if let Some(after) = pause(failure) {
                    self.look_again = Some(now.ticks + after);
                    return;
                }
                vec![]
            }
        };
        for user in wanted {
            if !people.iter().any(|person| person.user == user) {
                self.known.miss(user);
            }
        }
        for person in people {
            self.known.meet(person);
        }
    }

    // Changes.

    pub(crate) fn is_connected(&self, accounts: &Accounts) -> bool {
        let account = accounts.account(self.number);
        account.is_some_and(Account::is_online)
    }

    pub(crate) fn under_way(&self) -> impl Iterator<Item = &Doing> {
        self.going.iter().map(|(_, doing)| doing)
    }

    pub(crate) fn is_under_way(&self, doing: &Doing) -> bool {
        self.under_way().any(|other| other == doing)
    }

    pub(crate) fn saves_note(&self, about: &Id) -> bool {
        is_saving(&self.going, about)
    }

    pub(crate) fn is_opening(&self) -> bool {
        !self.opening.is_empty()
    }

    /// Whether something would be lost if the app ended now.
    pub fn is_busy(&self) -> bool {
        !self.going.is_empty()
    }

    pub(crate) fn send<C: Command>(
        &mut self,
        accounts: &mut Accounts,
        command: &C,
        doing: Doing,
        now: Now,
        step: &mut Step,
    ) {
        match accounts.change(self.number, command, now) {
            Some((op, dos)) => {
                step.dos.extend(dos);
                self.going.push((op, doing));
            }
            None => step.says.push(Say::Tell(NOT_SENT.to_owned())),
        }
    }

    fn settled(&mut self, op: &Id) -> Option<Doing> {
        let at = self.going.iter().position(|(own, _)| own == op)?;
        Some(self.going.remove(at).1)
    }

    fn done(&mut self, op: &Id, output: &Value, step: &mut Step) {
        match self.settled(op) {
            Some(Doing::Start(_)) => match Id::deserialize(output) {
                Ok(channel) => self.opening.push(channel),
                Err(_) => step.says.push(Say::Tell(NEWER.to_owned())),
            },
            Some(Doing::Note(about, text)) => {
                if let Some(note) = self.notes.get_mut(&about) {
                    note.saved(text, output.as_i64());
                }
                step.says.push(Say::Saved(about));
            }
            // The streams bring what became of it.
            Some(Doing::Do(..) | Doing::Block(..)) | None => {}
        }
    }

    fn failed(&mut self, op: &Id, error: &Failure, step: &mut Step) {
        let Some(doing) = self.settled(op) else {
            return;
        };
        let is_unsure = matches!(error.code, Code::Unavailable | Code::Expired);
        let text = if is_unsure { UNSURE } else { &error.message };
        if let Doing::Note(about, _) = doing {
            self.blame_note(&about, text.to_owned(), step);
            if let Some(note) = self.notes.get_mut(&about) {
                note.doubt();
            }
        } else {
            step.says.push(Say::Tell(text.to_owned()));
        }
    }

    /// Follows from everything else: what to ask, and what has to go.
    pub(crate) fn finish(&mut self, accounts: &mut Accounts, mut step: Step, now: Now) -> Step {
        let Some(account) = accounts.account(self.number) else {
            return step;
        };
        self.online = account.is_online();
        match account.lists.standing() {
            Standing::Member => {}
            Standing::Unknown => return step,
            Standing::Outside => {
                self.lose(&mut step);
                return step;
            }
        }
        let is_here = |channel: &Id| account.lists.channel(channel).is_some();
        let (here, waiting) = std::mem::take(&mut self.opening)
            .into_iter()
            .partition(is_here);
        self.opening = waiting;
        let here: Vec<Id> = here;
        let hidden = here
            .iter()
            .filter(|channel| account.lists.is_hidden(channel));
        let hidden: Vec<Id> = hidden.cloned().collect();
        for channel in hidden {
            // Whoever starts it again wants to find it.
            self.command(accounts, &channel, Offer::Show, now, &mut step);
        }
        step.says.extend(here.into_iter().map(Say::Open));
        if self.online {
            for (of, list) in &mut self.lists {
                step.dos.extend(list.ask(*of, accounts, self.number, now));
            }
            for (about, note) in &mut self.notes {
                step.dos.extend(note.ask(about, accounts, self.number, now));
            }
            self.look(accounts, now, &mut step);
        }
        step.wake = self.wake(accounts, now);
        step
    }

    fn look(&mut self, accounts: &mut Accounts, now: Now, step: &mut Step) {
        let is_asked = |user: &Id| self.looks.iter().any(|(_, asked)| asked.contains(user));
        let wanted = self.shown.iter();
        let wanted = wanted.filter(|user| self.known.lacks(user) && !is_asked(user));
        let wanted: Vec<Id> = wanted.cloned().collect();
        if wanted.is_empty() {
            self.look_again = None;
            return;
        }
        // Whoever scrolls shows others all the time, and they are one question.
        if *self.look_again.get_or_insert(now.ticks + GATHER) > now.ticks {
            return;
        }
        self.look_again = None;
        for some in wanted.chunks(MAX_LOOKUP) {
            let users = some.to_vec();
            let asked = accounts.ask(self.number, &PeopleById { users });
            if let Some((ticket, dos)) = asked {
                self.looks.push((ticket, some.to_vec()));
                step.dos.extend(dos);
            }
        }
    }

    /// This person isn't in the workspace any more, so nothing about anybody stays.
    fn lose(&mut self, step: &mut Step) {
        self.known = Known::default();
        self.lists.values_mut().for_each(List::clear);
        self.shown.clear();
        self.looks.clear();
        self.look_again = None;
        self.going.clear();
        self.opening.clear();
        self.reading.clear();
        let words = self.rescue();
        self.notes.values_mut().for_each(Note::clear);
        self.notes.retain(|_, note| note.is_of_use());
        if !words.is_empty() {
            step.says.push(Say::Lost(words));
        }
    }

    fn wake(&self, accounts: &Accounts, now: Now) -> Option<u64> {
        let after = |at: u64| at.saturating_sub(now.ticks).max(1);
        let lists = self.lists.values().filter_map(List::wake);
        let notes = self.notes.values().filter_map(Note::wake);
        let asks = lists.chain(notes).chain(self.look_again);
        let asks = asks.filter(|_| self.online).map(after);
        // What someone says about themselves ends by itself.
        let time = accounts
            .account(self.number)
            .map(|account| time(account, now));
        let ends = time.and_then(|time| Some(self.known.next_end(time)?.saturating_sub(time)));
        let ends = ends.and_then(|ends| u64::try_from(ends).ok());
        asks.chain(ends).min()
    }
}

/// Whether a text of this note is on its way.
fn is_saving(going: &[(Id, Doing)], about: &Id) -> bool {
    going
        .iter()
        .any(|(_, doing)| matches!(doing, Doing::Note(own, _) if own == about))
}
