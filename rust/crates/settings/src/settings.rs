//! All open pages of one account, with everything that is on its way for them.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Account, Accounts, Do, Now, Standing, Told};
use aulora_api::{
    Code, Config, Failure, Id, Query,
    bots::{Bot, Bots, LogLine, Source},
    connections::GetSetup,
    identity::{GetMe, Me, Methods},
    operations::{Backup, BackupState, UpdatePhase, Updates},
    transcripts::{GetTranscriptionSettings, TranscriptionSettings},
};
use aulora_api_client::{News, Reader, Secret, sign_in::PendingVisit};
use aulora_client_settings::features::Equipment;

use crate::{
    Area, Field, Filter, May, Page, Paged, Rescued, Rights, Seen, Why,
    acts::{Act, Came, Proof, Sent},
    asks::{ABOUT, Need, Slot, Taken, WAYS, key, one},
    form::{Draft, Drafts},
    making::{Enrolling, Reveal},
    page::{From, rights, source_of},
};

/// How long to wait before a question that the server couldn't answer is asked again.
const AGAIN: u64 = 5_000;
/// The same for work that goes on at the server and that no stream announces.
const WATCH: u64 = 5_000;
/// How long someone has to stop typing before the server is asked.
const SETTLE: u64 = 250;

const NEWER: &str = "The server gave an answer that this app can’t read. Update the app.";

/// What an app has to do after a call, all of it before the next one. Afterwards take
/// [`Accounts::told`] too, as after every use of the accounts, and pass it on. Draw the open
/// pages again after each step.
#[derive(Debug, Default)]
pub struct Step {
    /// For the network and the browser.
    pub dos: Vec<Do>,
    /// For the views, in this order.
    pub says: Vec<Say>,
    /// Call [`Settings::tick`] after so many milliseconds. It replaces the last one, also
    /// with nothing.
    pub wake: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Say {
    /// Read it out, and show it once. The page itself keeps what didn't work.
    Tell { page: Page, text: String },
    /// Something is saved or done. Say so where it was.
    Done { page: Page },
    /// Something new exists. Its page can be opened now.
    Made { page: Page },
    /// The server wants to know first that it's really this person. Open the dialog for
    /// [`Settings::proof`], and bring the focus into it.
    Prove,
    /// Something is there that is shown only once: [`Settings::revealed`] or
    /// [`Settings::enrolling`].
    Reveal(Page),
    /// This person can't see these pages any more, and everything of them is gone. The words
    /// are what they hadn't saved. Offer them for copying, once.
    Lost {
        pages: Vec<Page>,
        words: Vec<Rescued>,
    },
}

#[derive(Default)]
struct Open {
    views: usize,
    /// Questions that only its views need.
    extra: BTreeSet<String>,
    /// This person could see it.
    seen: bool,
}

/// A text, and how it differs from what the server has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub text: String,
    /// Nobody has saved it.
    pub changed: bool,
    /// Somebody else has changed it to this since this person began.
    pub meanwhile: Option<String>,
}

/// A revision of a bot, and the one that runs now. Neither ever changes, so what is deployed is
/// exactly what stands here.
#[derive(Clone, Copy, Debug)]
pub struct Comparison<'a> {
    pub next: &'a Source,
    /// Nothing if the server runs none.
    pub runs: Option<&'a Source>,
}

/// One for each account.
pub struct Settings {
    pub(crate) number: u64,
    pub(crate) online: bool,
    open: BTreeMap<Page, Open>,
    slots: BTreeMap<String, Slot>,
    readers: BTreeMap<&'static str, Reader>,
    /// Streams that the server has closed for this person. Nobody asks for them again before
    /// something about their rights is new.
    shut: BTreeSet<&'static str>,
    filters: BTreeMap<Page, Filter>,
    /// What someone types into a search, until they stop.
    typed: Option<(Page, String, u64)>,
    pub(crate) drafts: Drafts,
    /// The revision that saving files of a bot made last, by the page of that bot.
    pub(crate) files_at: BTreeMap<Page, i64>,
    pub(crate) going: Vec<Act>,
    pub(crate) proof: Proof,
    pub(crate) problems: BTreeMap<Page, String>,
    pub(crate) revealed: Vec<Reveal>,
    pub(crate) enrolling: Option<Enrolling>,
    /// What the code from a mail works together with.
    pub(crate) mailed: Option<Secret>,
    pub(crate) visit: Option<PendingVisit>,
    /// The secret that was made last, for what, and when. See [`Settings::secret_for`].
    pub(crate) secret: Option<(Secret, Secret, u64)>,
    /// The operation that the server refused last.
    pub(crate) refused: Option<Id>,
}

/// The server's time, or this device's until that is known.
pub(crate) fn time(account: &Account, now: Now) -> i64 {
    account.server_time(now.ticks).unwrap_or(now.unix)
}

impl Settings {
    /// For the account with this number.
    pub fn new(number: u64) -> Self {
        Self {
            number,
            online: false,
            open: BTreeMap::new(),
            slots: BTreeMap::new(),
            readers: BTreeMap::new(),
            shut: BTreeSet::new(),
            filters: BTreeMap::new(),
            typed: None,
            drafts: Drafts::default(),
            files_at: BTreeMap::new(),
            going: vec![],
            proof: Proof::default(),
            problems: BTreeMap::new(),
            revealed: vec![],
            enrolling: None,
            mailed: None,
            visit: None,
            secret: None,
            refused: None,
        }
    }

    // Reading. The account is the one with this number in [`Accounts`].

    /// The answer to a question of an open page.
    pub fn answer<Q: Query>(&self, question: &Q) -> Seen<'_, Q::Output>
    where
        Q::Output: 'static,
    {
        self.seen(&key(question))
    }

    /// The rows of a list on an open page. For those of [`Page::People`] and [`Page::Audit`]
    /// the question depends on [`Settings::filter`].
    pub fn list<Q: Paged>(&self, question: &Q) -> Seen<'_, Vec<Q::Item>> {
        self.seen(&key(question))
    }

    /// How one can sign in here, for [`Page::Security`].
    pub fn methods(&self) -> Seen<'_, Methods> {
        self.seen(WAYS)
    }

    /// Whether the server is ready for what someone switches on, for [`Page::Workspace`].
    pub fn equipment(&self) -> Equipment<'_> {
        let config = self.seen::<Config>(ABOUT).value;
        let calls = config.map(|config| config.capabilities.iter().any(|one| one == "calls"));
        let transcripts = self.answer(&GetTranscriptionSettings {}).value;
        Equipment {
            calls,
            transcriber: transcripts.map(|found| found.service.installed),
            setups: self.answer(&GetSetup {}).value.map(Vec::as_slice),
        }
    }

    /// This revision of a bot beside the one that runs now, for [`Page::Revision`]. Nothing
    /// until all of it is here, so nobody approves something that they only see a part of. The one
    /// that runs stands alone, for whoever takes it over and has to read all of it.
    pub fn comparison(&self, bot: &Id, revision: i64) -> Option<Comparison<'_>> {
        let source = |revision| self.answer(&source_of(bot, revision)).value;
        let runs = match deployed(&self.slots, bot)? {
            Some(runs) if runs != revision => Some(source(runs)?),
            _ => None,
        };
        let next = source(revision)?;
        Some(Comparison { next, runs })
    }

    fn seen<T: 'static>(&self, key: &str) -> Seen<'_, T> {
        let slot = self.slots.get(key);
        slot.map_or(
            Seen {
                value: None,
                at: None,
                old: !self.online,
                problem: None,
                more: false,
            },
            |slot| slot.seen(self.online),
        )
    }

    pub fn is_online(&self) -> bool {
        self.online
    }

    /// Whether this person may see the page.
    pub fn sees(&self, account: &Account, page: &Page, now: Now) -> May {
        page.seen_by(account, time(account, now))?;
        let shut = page
            .stream()
            .is_some_and(|stream| self.shut.contains(stream));
        if shut { Err(Why::Gone) } else { Ok(()) }
    }

    /// What this person may do in the workspace.
    pub fn rights<'a>(&self, account: &'a Account, now: Now) -> Result<Rights<'a>, Why> {
        rights(account, time(account, now))
    }

    /// Why the last change on this page didn't work. It stays until the next one.
    pub fn problem(&self, page: &Page) -> Option<&str> {
        self.problems.get(page).map(String::as_str)
    }

    pub fn filter(&self, page: &Page) -> Filter {
        self.filters.get(page).cloned().unwrap_or_default()
    }

    // Pages.

    /// A view shows this page. Others share it.
    pub fn open(&mut self, accounts: &mut Accounts, page: &Page, now: Now) -> Step {
        let open = self.open.entry(page.clone()).or_default();
        open.views += 1;
        self.finish(accounts, Step::default(), now)
    }

    /// A view of this page is gone. What someone typed there stays until they save it or call
    /// [`Settings::undo`].
    pub fn close(&mut self, accounts: &mut Accounts, page: &Page, now: Now) -> Step {
        if let Some(open) = self.open.get_mut(page) {
            open.views = open.views.saturating_sub(1);
            if open.views == 0 {
                self.open.remove(page);
                self.filters.remove(page);
                self.problems.remove(page);
                self.drafts.renew(page, |_| true);
                // Whoever comes back later has to ask for a new one.
                self.revealed.retain(|one| one.page != *page);
                if *page == Page::Security {
                    self.enrolling = None;
                }
            }
        }
        self.finish(accounts, Step::default(), now)
    }

    /// Asks for everything on this page again.
    pub fn refresh(&mut self, accounts: &mut Accounts, page: &Page, now: Now) -> Step {
        self.renew(accounts, |other| other == page);
        for slot in self.slots.values_mut().filter(|slot| slot.dirty) {
            slot.again = None;
        }
        self.finish(accounts, Step::default(), now)
    }

    /// Asks something that only a view of this page needs, such as an older revision of a
    /// bot. [`Settings::answer`] has it, until the page is closed.
    pub fn ask<Q: Query>(
        &mut self,
        accounts: &mut Accounts,
        page: &Page,
        question: Q,
        now: Now,
    ) -> Step
    where
        Q::Output: 'static,
    {
        let Need { key, source } = one(question);
        if let Some(open) = self.open.get_mut(page) {
            open.extra.insert(key.clone());
            self.slots.entry(key).or_insert_with(|| source.into());
        }
        self.finish(accounts, Step::default(), now)
    }

    /// Adds the next page to a list that has one.
    pub fn more<Q: Paged>(&mut self, accounts: &mut Accounts, question: &Q, now: Now) -> Step {
        let mut step = Step::default();
        let number = self.number;
        if let Some(slot) = self.slots.get_mut(&key(question))
            && slot.ticket.is_none()
            && !slot.dirty
            && slot.source.go_on()
            && let Some((ticket, dos)) = slot.source.send(accounts, number)
        {
            slot.ticket = Some(ticket);
            step.dos.extend(dos);
        }
        self.finish(accounts, step, now)
    }

    /// Someone types a part of a name into the search of this page.
    pub fn search(&mut self, accounts: &mut Accounts, page: &Page, name: &str, now: Now) -> Step {
        self.typed = Some((page.clone(), name.to_owned(), now.ticks + SETTLE));
        self.finish(accounts, Step::default(), now)
    }

    /// Someone chose something else to look for.
    pub fn choose(
        &mut self,
        accounts: &mut Accounts,
        page: &Page,
        filter: Filter,
        now: Now,
    ) -> Step {
        self.typed = None;
        self.filters.insert(page.clone(), filter);
        self.finish(accounts, Step::default(), now)
    }

    // Words that aren't saved.

    /// What is in this field, for every view.
    pub fn field(&self, account: &Account, page: &Page, field: &Field) -> Written {
        let now = self.current(account, page, field);
        let Some(draft) = self.drafts.get(page, field) else {
            return Written {
                text: now.unwrap_or_default(),
                changed: false,
                meanwhile: None,
            };
        };
        let ahead = draft.is_ahead(now.as_ref());
        let changed = !draft.saved && (ahead || now.as_ref() != Some(&draft.text));
        // Rights are put together when they are saved, one by one, and nobody has to read both
        // sides of a choice again.
        let merges = !field.is_words();
        // An empty field that came after they had begun has nothing to lose.
        let is_nothing = |now: &String| draft.base.is_none() && now.trim().is_empty();
        let theirs = now.filter(|now| draft.base.as_ref() != Some(now) && !is_nothing(now));
        Written {
            text: draft.text.clone(),
            changed,
            meanwhile: theirs.filter(|_| changed && !merges && !ahead),
        }
    }

    /// Somebody else changed this field meanwhile, and this person would rather have their
    /// own words. [`Settings::undo`] takes the other ones.
    pub fn insist(&mut self, account: &Account, page: &Page, field: &Field) {
        let now = self.current(account, page, field);
        self.drafts.rebase(page, field, now);
        self.problems.remove(page);
    }

    /// Someone typed or chose something. Nothing is sent before [`Settings::save`].
    pub fn write(&mut self, account: &Account, page: &Page, field: Field, text: String) {
        let now = self.current(account, page, &field);
        let going = self.is_saving(page, &field);
        self.problems.remove(page);
        self.drafts.write(page, field, now, text, going);
    }

    /// Back to what the server has.
    pub fn undo(&mut self, page: &Page, field: &Field) {
        if self.is_saving(page, field) {
            self.drafts.go_back(page, field);
        } else {
            self.drafts.forget(page, field);
        }
        // It was about the text that is gone.
        self.problems.remove(page);
    }

    pub fn undo_all(&mut self, page: &Page) {
        let fields = self.drafts.of(page).map(|(field, _)| field.clone());
        for field in fields.collect::<Vec<_>>() {
            self.undo(page, &field);
        }
        self.problems.remove(page);
    }

    /// Whether anything on this page isn't saved.
    pub fn is_changed(&self, page: &Page) -> bool {
        !self.drafts.is_empty(page)
    }

    /// The fields of this page that aren't saved.
    pub fn changed(&self, page: &Page) -> Vec<Field> {
        let own = self.drafts.of(page).filter(|(_, draft)| !draft.saved);
        own.map(|(field, _)| field.clone()).collect()
    }

    /// The pages with something that isn't saved.
    pub fn changed_pages(&self) -> Vec<Page> {
        let mut pages = self.drafts.pages();
        pages.retain(|page| self.is_changed(page));
        pages
    }

    /// What isn't saved, for the app to keep until [`Settings::restore`]. Nothing if all is.
    /// It has nothing secret in it.
    pub fn keep(&self, page: &Page) -> Option<String> {
        self.drafts.keep(page)
    }

    /// The app has started again with this from [`Settings::keep`].
    pub fn restore(&mut self, page: &Page, kept: &str) {
        self.drafts.restore(page, kept);
    }

    /// The account leaves this device. Its unsaved words, for copying.
    pub fn leave(mut self) -> Vec<Rescued> {
        self.drafts.rescue(|_| true)
    }

    // What happens.

    /// What [`Accounts::told`] said. What isn't about this account changes nothing.
    pub fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Step {
        let mut step = Step::default();
        match told {
            Told::News { number, news } if *number == self.number => {
                self.hear(accounts, news, now, &mut step);
            }
            Told::Answer {
                number,
                ticket,
                answer,
            } if *number == self.number => {
                self.answered(accounts, *ticket, answer, now, &mut step);
            }
            Told::Returned { address } => self.returned(accounts, address, now, &mut step),
            _ => return self.rest(now, step),
        }
        self.finish(accounts, step, now)
    }

    /// The time of [`Step::wake`] is over.
    pub fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.finish(accounts, Step::default(), now)
    }

    fn hear(&mut self, accounts: &mut Accounts, news: &News, now: Now, step: &mut Step) {
        match news {
            // Whatever happened meanwhile, nobody has said it.
            News::Welcome { .. } => {
                self.shut.clear();
                self.renew(accounts, |_| true);
            }
            News::Snapshot { stream, .. } => {
                if let Some(own) = self.readers.keys().find(|own| **own == stream.as_str()) {
                    let own = *own;
                    self.renew(accounts, |page| page.stream() == Some(own));
                } else if stream == "workspace" {
                    self.shut.clear();
                    self.renew(accounts, |page| page.area() == Area::Workspace);
                }
            }
            News::Event { stream, kind, .. } => {
                let from = match stream.as_str() {
                    "workspace" => From::Workspace,
                    "people" => From::People,
                    own if own.starts_with("user:") => From::Own,
                    other => From::Other(other),
                };
                self.renew(accounts, |page| page.concerns(from, kind));
                if matches!(from, From::Workspace) {
                    if kind == "access" {
                        self.shut.clear();
                    }
                    let pages: Vec<Page> = self.open.keys().cloned().collect();
                    for page in pages
                        .iter()
                        .filter(|page| page.named_by().contains(&&**kind))
                    {
                        self.settle(accounts, page, true);
                    }
                }
            }
            News::Closed { stream, .. } => {
                let gone = |page: &Page| page.stream() == Some(stream.as_str());
                let pages: Vec<Page> = self.open.keys().filter(|p| gone(p)).cloned().collect();
                if let Some((own, reader)) = self.readers.remove_entry(stream.as_str()) {
                    self.shut.insert(own);
                    step.dos.extend(accounts.unfollow(self.number, reader, now));
                }
                self.lose(pages, step);
            }
            News::Done { op, output } => {
                let came = Ok(Came::Value(output.clone()));
                self.settled(accounts, &Sent::Op(op.clone()), came, now, step);
            }
            News::Failed { op, error } => {
                let sent = Sent::Op(op.clone());
                self.settled(accounts, &sent, Err(error.clone()), now, step);
            }
            _ => {}
        }
    }

    fn needs(&self, accounts: &Accounts, page: &Page) -> Vec<Need> {
        let account = accounts.account(self.number);
        account.map_or(vec![], |account| {
            needs_of(page, account, &self.filter(page), &self.slots)
        })
    }

    /// Everything on these pages has to be asked again.
    pub(crate) fn renew(&mut self, accounts: &Accounts, which: impl Fn(&Page) -> bool) {
        let pages: Vec<Page> = self.open.keys().filter(|p| which(p)).cloned().collect();
        for page in pages {
            let extra = self.open.get(&page).map(|open| open.extra.clone());
            let keys = self.needs(accounts, &page).into_iter().map(|need| need.key);
            for key in keys.chain(extra.unwrap_or_default()) {
                if let Some(slot) = self.slots.get_mut(&key) {
                    slot.dirty = true;
                    // Only a server that couldn't answer is left alone for a while.
                    slot.again = slot.again.filter(|_| slot.problem.is_some());
                }
            }
        }
    }

    /// Something about the account itself can be different.
    pub(crate) fn renew_me(&mut self) {
        if let Some(slot) = self.slots.get_mut(&key(&GetMe {})) {
            slot.dirty = true;
            slot.again = None;
        }
    }

    fn answered(
        &mut self,
        accounts: &mut Accounts,
        ticket: u64,
        answer: &Result<String, Failure>,
        now: Now,
        step: &mut Step,
    ) {
        let own = |(_, slot): &(&String, &mut Slot)| slot.ticket == Some(ticket);
        let Some((key, slot)) = self.slots.iter_mut().find(own) else {
            let came = answer.clone().map(Came::Text);
            if !self.confirmed(accounts, ticket, &came, now, step) {
                self.settled(accounts, &Sent::Ticket(ticket), came, now, step);
            }
            return;
        };
        let key = key.clone();
        slot.ticket = None;
        let text = match answer {
            Ok(text) => text,
            Err(failure) => {
                slot.problem = Some(failure.message.clone());
                match failure.code {
                    Code::Unavailable | Code::RateLimited => {
                        slot.dirty = true;
                        let pause = failure.retry_after_ms.unwrap_or(0).max(AGAIN);
                        slot.again = Some(now.ticks + pause);
                    }
                    Code::Denied | Code::NotFound => slot.source.clear(),
                    _ => {}
                }
                return;
            }
        };
        match slot.source.take(text) {
            Taken::Done => {}
            Taken::More => {
                // One that is out of date begins again by itself.
                if !slot.dirty
                    && let Some((ticket, dos)) = slot.source.send(accounts, self.number)
                {
                    slot.ticket = Some(ticket);
                    step.dos.extend(dos);
                }
                return;
            }
            Taken::Unreadable => {
                slot.problem = Some(NEWER.to_owned());
                return;
            }
        }
        slot.problem = None;
        if let Some(account) = accounts.account(self.number) {
            slot.at = Some(time(account, now));
        }
        // An answer from before the last change says nothing about it.
        let newest = !slot.dirty;
        let watched = self.open.contains_key(&Page::Transcripts) && is_about_transcripts(slot);
        if newest && (watched || goes_on(slot)) {
            slot.dirty = true;
            slot.again = Some(now.ticks + WATCH);
        }
        let people = slot.source.people();
        step.dos.extend(accounts.ask_names(self.number, people));
        if newest {
            let pages: Vec<Page> = self.open.keys().cloned().collect();
            for page in pages {
                if self
                    .needs(accounts, &page)
                    .iter()
                    .any(|need| need.key == key)
                {
                    self.settle(accounts, &page, false);
                }
            }
        }
    }

    /// The server has said how things are on this page: what comes with the workspace's own
    /// stream, or everything else. What it has now isn't unsaved.
    fn settle(&mut self, accounts: &Accounts, page: &Page, by_stream: bool) {
        self.drafts
            .renew(page, |field| page.is_named(field) == by_stream);
        self.tidy(accounts, page);
    }

    /// What is as the server has it isn't unsaved, unless that is about to be something else.
    pub(crate) fn tidy(&mut self, accounts: &Accounts, page: &Page) {
        let Some(account) = accounts.account(self.number) else {
            return;
        };
        for field in self.changed(page) {
            if self.is_saving(page, &field) {
                continue;
            }
            let now = self.current(account, page, &field);
            let is_there =
                |draft: &Draft| Some(&draft.text) == now.as_ref() && !draft.is_ahead(now.as_ref());
            if self.drafts.get(page, &field).is_some_and(is_there) {
                self.drafts.forget(page, &field);
            }
        }
    }

    /// This person can't see these pages any more.
    fn lose(&mut self, pages: Vec<Page>, step: &mut Step) {
        if pages.is_empty() {
            return;
        }
        let gone = |page: &Page| pages.contains(page);
        for page in &pages {
            let extra = self.open.get_mut(page).map(|open| {
                open.seen = false;
                std::mem::take(&mut open.extra)
            });
            for key in extra.unwrap_or_default() {
                self.slots.remove(&key);
            }
            self.filters.remove(page);
            self.problems.remove(page);
        }
        self.going.retain(|act| !gone(&act.page));
        self.proof.waiting.retain(|act| !gone(&act.page));
        self.revealed.retain(|one| !gone(&one.page));
        let words = self.drafts.rescue(gone);
        step.says.push(Say::Lost { pages, words });
    }

    /// Follows from everything else: what to ask, what to follow, and what has to go.
    pub(crate) fn finish(&mut self, accounts: &mut Accounts, mut step: Step, now: Now) -> Step {
        if let Some((page, name, _)) = self.typed.take_if(|(.., at)| *at <= now.ticks) {
            self.filters.entry(page).or_default().name = name;
        }
        self.send_again(accounts, now, &mut step);
        let Some(account) = accounts.account(self.number) else {
            return self.rest(now, step);
        };
        self.online = account.is_online();
        let time = time(account, now);
        let mut lost = vec![];
        let mut needs = vec![];
        let mut keep = BTreeSet::new();
        let mut streams = BTreeSet::new();
        for (page, open) in &mut self.open {
            let stream = page.stream();
            match page.seen_by(account, time) {
                Ok(()) if stream.is_none_or(|stream| !self.shut.contains(stream)) => {
                    open.seen = true;
                    let filter = self.filters.get(page).cloned().unwrap_or_default();
                    needs.extend(needs_of(page, account, &filter, &self.slots));
                    keep.extend(open.extra.iter().cloned());
                    streams.extend(stream);
                }
                _ if open.seen => lost.push(page.clone()),
                _ => {}
            }
        }
        if account.lists.standing() == Standing::Outside {
            // Also what someone typed on a page that isn't open.
            let mut typed = self.drafts.pages();
            typed.retain(|page| page.area() != Area::Account && !lost.contains(page));
            lost.extend(typed);
        }
        if !self.proof.waiting.is_empty() {
            needs.push(one(GetMe {}));
        }
        self.lose(lost, &mut step);
        for Need { key, source } in needs {
            keep.insert(key.clone());
            self.slots.entry(key).or_insert_with(|| source.into());
        }
        self.slots.retain(|key, _| keep.contains(key));
        self.follow(accounts, &streams, now, &mut step);
        for slot in self.slots.values_mut() {
            let due = slot.again.is_none_or(|at| at <= now.ticks);
            if !(self.online && slot.dirty && due && slot.ticket.is_none()) {
                continue;
            }
            slot.source.restart();
            if let Some((ticket, dos)) = slot.source.send(accounts, self.number) {
                slot.ticket = Some(ticket);
                slot.dirty = false;
                slot.again = None;
                step.dos.extend(dos);
            }
        }
        self.rest(now, step)
    }

    fn follow(
        &mut self,
        accounts: &mut Accounts,
        streams: &BTreeSet<&'static str>,
        now: Now,
        step: &mut Step,
    ) {
        for stream in streams {
            if !self.readers.contains_key(stream)
                && let Some((reader, dos)) = accounts.follow(self.number, stream, None, now)
            {
                self.readers.insert(*stream, reader);
                step.dos.extend(dos);
            }
        }
        let over = |stream: &&&'static str| !streams.contains(**stream);
        let over: Vec<&'static str> = self.readers.keys().filter(over).copied().collect();
        for stream in over {
            if let Some(reader) = self.readers.remove(stream) {
                step.dos.extend(accounts.unfollow(self.number, reader, now));
            }
        }
    }

    /// Says when to come back.
    fn rest(&self, now: Now, mut step: Step) -> Step {
        let again = self.slots.values().filter(|slot| slot.dirty);
        let again = again.filter_map(|slot| slot.again).filter(|_| self.online);
        let again = again.chain(self.next_again());
        let next = again.chain(self.typed.as_ref().map(|(.., at)| *at)).min();
        step.wake = next.map(|at| at.saturating_sub(now.ticks).max(1));
        step
    }

    /// Who this account is, once it is known.
    pub(crate) fn me(&self) -> Option<&Me> {
        self.answer(&GetMe {}).value
    }

    /// The people whose names a page shows are asked for by itself. A view asks for others,
    /// such as the members of an override that someone is about to add.
    pub fn names(&mut self, accounts: &mut Accounts, people: Vec<Id>, now: Now) -> Step {
        let step = Step {
            dos: accounts.ask_names(self.number, people),
            ..Step::default()
        };
        self.finish(accounts, step, now)
    }
}

/// The revision of this bot that the server runs. Nothing if that isn't known, or if the bot
/// isn't there any more.
fn deployed(slots: &BTreeMap<String, Slot>, bot: &Id) -> Option<Option<i64>> {
    let bots = slots.get(&key(&Bots {}))?.seen::<Vec<Bot>>(true).value?;
    let bot = bots.iter().find(|one| one.id == *bot)?;
    Some(bot.deployed)
}

/// Also what follows from an answer.
fn needs_of(
    page: &Page,
    account: &Account,
    filter: &Filter,
    slots: &BTreeMap<String, Slot>,
) -> Vec<Need> {
    let mut needs = page.needs(account, filter);
    if let Page::Revision(bot, revision) = page
        && let Some(Some(runs)) = deployed(slots, bot)
        && runs != *revision
    {
        needs.push(one(source_of(bot, runs)));
    }
    needs
}

/// Somebody watches a download there, or another person changes the same settings, and no stream
/// tells everybody who may do that.
fn is_about_transcripts(slot: &Slot) -> bool {
    slot.seen::<TranscriptionSettings>(true).value.is_some()
}

/// Whether the server is still at it, and no stream says when that is over.
fn goes_on(slot: &Slot) -> bool {
    if let Some(updates) = slot.seen::<Updates>(true).value {
        let phase = updates.phase;
        return !matches!(phase, UpdatePhase::Idle | UpdatePhase::Ready);
    }
    if let Some(backups) = slot.seen::<Vec<Backup>>(true).value {
        let runs = |state| matches!(state, BackupState::Requested | BackupState::Running);
        return backups.iter().any(|backup| runs(backup.state));
    }
    // What a bot writes, for as long as someone looks at it.
    slot.seen::<Vec<LogLine>>(true).value.is_some()
}
