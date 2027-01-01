//! The boards of every account that is signed in: what `aulora-boards` keeps, what someone
//! looks at, and what a tap does.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Account, Accounts, Do, Now as Clock, Told};
use aulora_api::{Id, board::SearchCards};
use aulora_boards::{
    Back, Boards, Carrier, Now, Out, Picked, Say, Setting, Spot, Step, meanwhile, too_many_files,
};
use aulora_client_board::{Change, ItemChange, Slot};

use super::{Act, Ask, Pane, Seen, Text, When, columns::Looking};
use crate::{
    Client, Errand,
    chat::Hint,
    drive,
    files::{Chore, Read},
    input::Held,
    paper::{At, Page, Paper, Typing},
    sections::{Outcome, Part},
    stores::Work,
    view::{Row, View},
};

/// Every account has one search over its boards, under this number.
pub(super) const VIEW: u64 = 1;
/// How long someone has to stop typing before the search begins.
const PAUSE: u64 = 300;
/// Files for cards are counted from here before the phone has a copy of them, so that an app
/// can treat them like those of messages.
const CARDS: u64 = 1 << 40;

/// A file that someone chose for a card, before the phone has a copy of it.
pub(crate) struct Coming {
    pub file: u64,
    pub card: Id,
    pub name: String,
    /// It may say where it was taken, and waits for an answer.
    pub asks: Option<Picked>,
    pub problem: Option<String>,
}

pub(crate) struct Desk {
    carrier: Carrier,
    /// Names the folder for the copies of files.
    owner: String,
    wake: Option<u64>,
    /// What is open for the panes. Each is held once, however many show it.
    boards: BTreeSet<Id>,
    cards: BTreeSet<Id>,
    pub looking: BTreeMap<Id, Looking>,
    /// Texts that only this phone knows, such as a filter.
    pub own: BTreeMap<Text, String>,
    /// What was set there when someone began each of them.
    began: BTreeMap<Text, String>,
    pub problems: BTreeMap<Text, String>,
    /// The field on the screen, and what it is for.
    pub held: Option<(Text, Held)>,
    pub is_private: bool,
    search: String,
    search_at: Option<u64>,
    pub coming: Vec<Coming>,
    last: u64,
    /// The store hasn't written everything down yet.
    is_resting: bool,
}

impl Desk {
    pub fn boards(&self) -> &Boards {
        self.carrier.boards()
    }

    /// Keeps a text that only this phone knows.
    fn keep(&mut self, text: &Text, words: String) {
        if !self.own.contains_key(text) {
            let now = self.set(text);
            self.began.insert(text.clone(), now);
        }
        self.own.insert(text.clone(), words);
    }

    /// Frees the copies that wait for an answer which nobody can give any more. The folder that they
    /// are in can go on with another sign-in to the same account.
    fn retire(self) -> impl Iterator<Item = Chore> {
        let Self { coming, owner, .. } = self;
        let asks = coming.into_iter().filter_map(|coming| coming.asks);
        asks.map(move |picked| Chore::Free {
            owner: owner.clone(),
            source: picked.source,
        })
    }

    fn forget(&mut self, text: &Text) {
        self.own.remove(text);
        self.began.remove(text);
    }

    /// What somebody else has set there since someone began to write. Only once: whoever saves
    /// after that has seen it.
    fn beaten(&mut self, text: &Text) -> Option<String> {
        let (own, began) = (self.own.get(text)?, self.began.get(text)?);
        let now = self.set(text);
        if now == *began || now == own.trim() {
            return None;
        }
        self.began.insert(text.clone(), now.clone());
        Some(now)
    }
}

#[derive(Default)]
pub(crate) struct Desks {
    desks: BTreeMap<u64, Desk>,
}

/// Passes on what a call wants.
fn carried(account: u64, desk: &mut Desk, step: Step, now: Clock) -> Outcome {
    desk.wake = step.wake.map(|after| now.ticks + after);
    let mut out = Outcome {
        dos: step.dos,
        ..Outcome::default()
    };
    out.errands = step
        .jobs
        .into_iter()
        .map(|job| {
            let work = Work::Boards(Box::new(job));
            Errand::Run { account, work }
        })
        .collect();
    for read in step.reads {
        out.chores.push(Chore::Read {
            account,
            owner: desk.owner.clone(),
            read: Read::from(read),
        });
    }
    let posts = step.posts.into_iter();
    out.posts = posts.map(|post| (account, post)).collect();
    for source in step.frees {
        let owner = desk.owner.clone();
        out.chores.push(Chore::Free { owner, source });
    }
    for say in step.says {
        match say {
            // The app draws again after each call.
            Say::List | Say::Board(_) | Say::Card(_) | Say::Search(_) => {}
            Say::Tell(why) => out.tells.push(why),
            Say::Speak(words) => out.hints.push(Hint::Say(words)),
            Say::MadeBoard(board) => {
                desk.forget(&Text::NewBoard);
                desk.is_private = false;
                out.closes
                    .push((account, |pane| *pane == crate::Pane::Board(Pane::New)));
                let pane = crate::Pane::Board(Pane::Board(board));
                out.opens.push((account, pane));
            }
            Say::Rescue(words) => {
                for one in words {
                    let text = format!("{}\n{}", one.what, one.text);
                    out.rescued.push((account, text));
                }
            }
        }
    }
    out
}

impl Desks {
    pub fn get(&self, account: u64) -> Option<&Desk> {
        self.desks.get(&account)
    }

    pub fn get_mut(&mut self, account: u64) -> Option<&mut Desk> {
        self.desks.get_mut(&account)
    }

    fn seen<'a>(
        &'a self,
        accounts: &'a Accounts,
        account: u64,
        now: Clock,
    ) -> Option<(Seen<'a>, &'a Account, &'a Desk)> {
        let own = accounts.account(account)?;
        let desk = self.desks.get(&account)?;
        let server = own.server_time(now.ticks).unwrap_or(now.unix);
        let seen = Seen {
            account,
            me: &own.kept.user,
            boards: desk.boards(),
            coming: &desk.coming,
            lists: &own.lists,
            now: Now {
                ticks: now.ticks,
                server,
            },
        };
        Some((seen, own, desk))
    }

    /// Keeps what someone wrote.
    fn put(
        &mut self,
        accounts: &mut Accounts,
        (account, text): (u64, &Text),
        words: String,
        now: Clock,
    ) -> Outcome {
        match text {
            Text::Card(card, spot) => self.with(accounts, account, now, |boards, now| {
                boards.write(card, spot, words, now)
            }),
            Text::Board(board, spot) => self.with(accounts, account, now, |boards, now| {
                boards.write_board(board, spot, words, now)
            }),
            _ => {
                if let Some(desk) = self.desks.get_mut(&account) {
                    desk.problems.remove(text);
                    desk.keep(text, words);
                }
                Outcome::default()
            }
        }
    }

    /// Lets the boards of an account decide something.
    fn with(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        now: Clock,
        call: impl FnOnce(&mut Boards, Now) -> Out,
    ) -> Outcome {
        let Some(desk) = self.desks.get_mut(&account) else {
            return Outcome::default();
        };
        let step = desk.carrier.with(accounts, now, call);
        carried(account, desk, step, now)
    }

    fn all(
        &mut self,
        accounts: &mut Accounts,
        now: Clock,
        call: impl Fn(&mut Boards, Now) -> Out,
    ) -> Outcome {
        let mut out = Outcome::default();
        for account in self.desks.keys().copied().collect::<Vec<_>>() {
            out.join(self.with(accounts, account, now, &call));
        }
        out
    }

    /// Gives every account its boards, and lets go of those that are gone.
    fn settle(&mut self, accounts: &mut Accounts, now: Clock) -> Outcome {
        let mut out = Outcome::default();
        let there: Vec<(u64, String)> = accounts
            .signed_in()
            .filter_map(|account| {
                let kept = &account.kept;
                let owner = aulora_storage::Account::new(kept.origin.as_str(), kept.user.as_str());
                Some((account.number, owner.ok()?.storage_name()))
            })
            .collect();
        let is_gone = |number: &u64| there.iter().all(|(own, _)| own != number);
        for (_, desk) in self.desks.extract_if(.., |number, _| is_gone(number)) {
            out.chores.extend(desk.retire());
        }
        for (number, owner) in there {
            if self.desks.contains_key(&number) {
                continue;
            }
            let Some((carrier, step)) = Carrier::new(accounts, number, now) else {
                continue;
            };
            let mut desk = Desk {
                carrier,
                owner,
                wake: None,
                boards: BTreeSet::new(),
                cards: BTreeSet::new(),
                looking: BTreeMap::new(),
                own: BTreeMap::new(),
                began: BTreeMap::new(),
                problems: BTreeMap::new(),
                held: None,
                is_private: false,
                search: String::new(),
                search_at: None,
                coming: vec![],
                last: CARDS,
                is_resting: false,
            };
            out.join(carried(number, &mut desk, step, now));
            self.desks.insert(number, desk);
        }
        out
    }

    pub fn back(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        back: Back,
        now: Clock,
    ) -> Outcome {
        let Some(desk) = self.desks.get_mut(&account) else {
            return Outcome::default();
        };
        let step = desk.carrier.back(accounts, back, now);
        carried(account, desk, step, now)
    }

    /// Whether something on the boards of this account would go with it. Nothing while nobody
    /// knows.
    pub fn has_unsaved(&self, account: u64) -> Option<bool> {
        let desk = self.desks.get(&account)?;
        let mut own = desk.own.iter();
        // A filter is for looking, and an empty text is nothing yet.
        let writes =
            own.any(|(text, words)| !matches!(text, Text::Filter(_)) && !words.trim().is_empty());
        let is_coming = desk.coming.iter().any(|coming| coming.problem.is_none());
        if writes || is_coming {
            return Some(true);
        }
        desk.boards().has_unsaved()
    }

    /// The store has done everything that it was given before [`Part::pause`].
    pub fn rested(&mut self, account: u64) {
        if let Some(desk) = self.desks.get_mut(&account) {
            desk.is_resting = false;
        }
    }
}

impl Part for Desks {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Clock) -> Outcome {
        match told {
            Told::Ready { .. } | Told::SignedIn { .. } => self.settle(accounts, now),
            Told::Left { number, .. } => {
                let mut out = Outcome::default();
                // Copies that nobody has sent yet. Signing out deletes the whole folder.
                let gone = self.desks.remove(number);
                out.chores.extend(gone.into_iter().flat_map(Desk::retire));
                out
            }
            Told::News { number, .. }
            | Told::Answer { number, .. }
            | Told::Fetched { number, .. } => {
                let Some(desk) = self.desks.get_mut(number) else {
                    return Outcome::default();
                };
                let step = desk.carrier.told(accounts, told, now);
                carried(*number, desk, step, now)
            }
            _ => Outcome::default(),
        }
    }

    fn wake(&self) -> Option<u64> {
        let desks = self.desks.values();
        desks
            .flat_map(|desk| [desk.wake, desk.search_at])
            .flatten()
            .min()
    }

    fn tick(&mut self, accounts: &mut Accounts, now: Clock) -> Outcome {
        let mut out = Outcome::default();
        for account in self.desks.keys().copied().collect::<Vec<_>>() {
            let Some(desk) = self.desks.get_mut(&account) else {
                continue;
            };
            if desk.search_at.take_if(|at| *at <= now.ticks).is_some() {
                let wanted = SearchCards {
                    text: desk.search.trim().to_owned(),
                    board: None,
                    assignees: vec![],
                    unassigned: false,
                    labels: vec![],
                    priorities: vec![],
                    archived: false,
                    before: None,
                };
                let call = |boards: &mut Boards, now| {
                    if wanted.text.is_empty() {
                        boards.stop_search(VIEW);
                        return boards.tick(now);
                    }
                    boards.find_cards(VIEW, wanted, now)
                };
                out.join(self.with(accounts, account, now, call));
            } else if desk.wake.is_some_and(|at| at <= now.ticks) {
                out.join(self.with(accounts, account, now, Boards::tick));
            }
        }
        out
    }

    fn is_busy(&self) -> bool {
        let mut desks = self.desks.values();
        desks.any(|desk| desk.boards().is_busy() || !desk.coming.is_empty())
    }

    fn pause(&mut self, accounts: &mut Accounts, now: Clock) -> Outcome {
        let mut out = self.all(accounts, now, Boards::pause);
        for (account, desk) in &mut self.desks {
            desk.is_resting = true;
            // It comes back after everything before it.
            let (account, work) = (*account, Work::BoardsRest);
            out.errands.push(Errand::Run { account, work });
        }
        out
    }

    fn is_resting(&self) -> bool {
        self.desks.values().any(|desk| desk.is_resting)
    }

    fn go_on(&mut self, accounts: &mut Accounts, now: Clock) -> Outcome {
        for desk in self.desks.values_mut() {
            desk.is_resting = false;
        }
        self.all(accounts, now, Boards::tick)
    }

    fn page(
        &self,
        accounts: &Accounts,
        (account, paper): (u64, &Paper),
        now: Clock,
    ) -> Option<Page> {
        let text = written(paper)?;
        let (seen, _, desk) = self.seen(accounts, account, now)?;
        Some(seen.page(desk, text))
    }

    fn held(&mut self, (account, paper, field): At<'_>) -> Option<&mut Held> {
        let text = written(paper).filter(|_| field == 0)?;
        let (own, held) = self.desks.get_mut(&account)?.held.as_mut()?;
        (own == text).then_some(held)
    }

    fn wrote(
        &mut self,
        accounts: &mut Accounts,
        (account, paper, _): At<'_>,
        typing: Typing,
        now: Clock,
    ) -> Outcome {
        let kept = written(paper).and_then(|text| {
            let words = self.desks.get_mut(&account)?.wrote(text, typing)?;
            Some((text, words))
        });
        match kept {
            Some((text, words)) => self.put(accounts, (account, text), words, now),
            None => Outcome::default(),
        }
    }

    fn take_offer(
        &mut self,
        accounts: &mut Accounts,
        (account, paper, _): At<'_>,
        name: &str,
        now: Clock,
    ) -> Outcome {
        let kept = written(paper).and_then(|text| {
            let words = self.desks.get_mut(&account)?.take_offer(text, name)?;
            Some((text, words))
        });
        match kept {
            Some((text, words)) => self.put(accounts, (account, text), words, now),
            None => Outcome::default(),
        }
    }
}

/// The text of boards that a screen is for. Every other one belongs to another section.
fn written(paper: &Paper) -> Option<&Text> {
    match paper {
        Paper::Board(text) => Some(text),
        Paper::Note(_)
        | Paper::NoteName(_)
        | Paper::Setting(..)
        | Paper::People(_)
        | Paper::Services(_)
        | Paper::Drive(_) => None,
    }
}

/// The part of the text of a field that says something.
fn number(text: &str) -> Option<Option<u32>> {
    match text.trim() {
        "" => Some(None),
        digits => digits.parse().ok().map(Some),
    }
}

impl Client {
    pub(super) fn seen_boards(&self, account: u64) -> Option<(Seen<'_>, &Account, &Desk)> {
        self.sections.board.seen(&self.accounts, account, self.now)
    }

    /// Everything that someone can do with a card on a board, for a menu that opens on it. The
    /// same is on a screen of its own, behind [`Walled::more`](super::Walled::more).
    pub fn card_menu(&mut self, account: u64, card: &Id) -> Vec<Row> {
        let pane = Pane::Choices(card.clone());
        let view = self.board_view(account, &pane, None);
        view.map(|view| view.rows).unwrap_or_default()
    }

    /// One screen of boards.
    pub(crate) fn board_view(
        &mut self,
        account: u64,
        pane: &Pane,
        notice: Option<String>,
    ) -> Option<View> {
        let mut numbers = std::mem::take(&mut self.numbers);
        let view = self.seen_boards(account).and_then(|(seen, own, desk)| {
            let view = match pane {
                Pane::Board(board) => Some(seen.wall_view(desk, board)),
                Pane::Filter(board) => seen.filter_view(&mut numbers, own, desk, board),
                Pane::Write(text) => Some(seen.write_view(text)),
                Pane::New => Some(seen.new_view(&mut numbers, own, desk)),
                _ => seen.view(&mut numbers, own, pane),
            };
            // A board that is gone says so on every screen of it.
            view.or_else(|| Some(seen.nothing(pane)))
        });
        self.numbers = numbers;
        let mut view = view?;
        view.status = match (notice, view.status) {
            // What the menu is about stays there, whatever is told while it is open.
            (Some(notice), Some(words)) if matches!(pane, Pane::Item(..) | Pane::Comment(..)) => {
                Some(format!("{notice}\n{words}"))
            }
            (notice, words) => notice.or(words),
        };
        Some(view)
    }

    pub(crate) fn with_boards(
        &mut self,
        account: u64,
        now: Clock,
        call: impl FnOnce(&mut Boards, Now) -> Out,
    ) -> Vec<Do> {
        let outcome = self
            .sections
            .board
            .with(&mut self.accounts, account, now, call);
        self.take(outcome)
    }

    /// Opens the boards and cards of whatever is open now, and closes the others.
    pub(crate) fn follow_boards(&mut self, now: Clock) -> Vec<Do> {
        let mut out = vec![];
        for account in self
            .sections
            .board
            .desks
            .keys()
            .copied()
            .collect::<Vec<_>>()
        {
            let panes = self.panes.open(&account).iter();
            let panes = panes.filter_map(|pane| match pane {
                crate::Pane::Board(pane) => Some(pane),
                _ => None,
            });
            let panes: Vec<Pane> = panes.cloned().collect();
            let boards: BTreeSet<Id> = panes.iter().filter_map(Pane::board).cloned().collect();
            let cards: BTreeSet<Id> = panes.iter().filter_map(Pane::card).cloned().collect();
            let Some(desk) = self.sections.board.get_mut(account) else {
                continue;
            };
            let forgets = !panes.contains(&Pane::Search) && !desk.search.is_empty();
            if forgets {
                desk.search.clear();
                desk.search_at = None;
            }
            if let Some((text, _)) = &desk.held {
                let pane = Pane::Write(text.clone());
                let is_new = *text == Text::NewBoard && panes.contains(&Pane::New);
                if !is_new && !panes.contains(&pane) {
                    desk.held = None;
                }
            }
            if desk.boards == boards && desk.cards == cards && !forgets {
                continue;
            }
            // The new ones first, so that what both need stays.
            let new_boards: Vec<Id> = boards.difference(&desk.boards).cloned().collect();
            let new_cards: Vec<Id> = cards.difference(&desk.cards).cloned().collect();
            let old_boards: Vec<Id> = desk.boards.difference(&boards).cloned().collect();
            let old_cards: Vec<Id> = desk.cards.difference(&cards).cloned().collect();
            desk.looking.retain(|board, _| boards.contains(board));
            (desk.boards, desk.cards) = (boards, cards);
            if forgets {
                out.extend(self.with_boards(account, now, |boards, now| {
                    boards.stop_search(VIEW);
                    boards.tick(now)
                }));
            }
            for board in new_boards {
                out.extend(self.with_boards(account, now, |boards, now| boards.open(&board, now)));
            }
            for card in new_cards {
                // It is found by itself on the boards that are open.
                let open = |boards: &mut Boards, now| boards.open_card(&card, None, now);
                out.extend(self.with_boards(account, now, open));
            }
            for card in old_cards {
                let close = |boards: &mut Boards, now| boards.close_card(&card, now);
                out.extend(self.with_boards(account, now, close));
            }
            for board in old_boards {
                out.extend(self.with_boards(account, now, |boards, now| boards.close(&board, now)));
            }
        }
        out
    }

    fn board_top(&self, account: u64) -> Option<&Pane> {
        match self.panes.open(&account).last()? {
            crate::Pane::Board(pane) => Some(pane),
            _ => None,
        }
    }

    /// A tap on something of a board.
    pub(crate) fn board_act(&mut self, account: u64, act: &Act, now: Clock) -> Vec<Do> {
        self.notice = None;
        // Whatever was open to choose from is done with.
        while self.board_top(account).is_some_and(Pane::is_menu) {
            self.panes.back_in(&account);
        }
        match act {
            Act::Open(pane) => {
                self.panes.push(account, crate::Pane::Board(pane.clone()));
                return vec![];
            }
            Act::AddFile(card, source) => {
                self.hints
                    .push(Hint::Choose(account, card.clone(), *source));
                return self.choosing(account, now);
            }
            Act::File(file) => {
                let pane = crate::Pane::File(account, file.clone());
                self.panes.push(account, pane);
                return vec![];
            }
            Act::Copy(text) => {
                self.hints.push(Hint::Copy(text.clone()));
                return vec![];
            }
            Act::Browse(url) => {
                self.open_address(url);
                return vec![];
            }
            Act::Channel(channel) => {
                let action = crate::Action::OpenChannel(account, channel.clone());
                return self.decide(&action, &crate::Typed::default(), now);
            }
            Act::Message(channel, message) => {
                let action = crate::Action::OpenMessage(account, channel.clone(), message.clone());
                return self.decide(&action, &crate::Typed::default(), now);
            }
            Act::Anyway(file) => return self.send_to_card_anyway(account, *file, now),
            Act::Again(file) | Act::Stop(file) if *file > CARDS => {
                self.drop_coming(account, *file);
                return vec![];
            }
            Act::Save(text) => return self.save_text(account, text, now),
            Act::Discard(text) => return self.discard_text(account, text, now),
            Act::Replace(text) => {
                self.leave_text(account, text);
            }
            Act::Show(board, column) => {
                self.look_at(account, board, |looking| {
                    looking.column = Some(column.clone());
                });
                return vec![];
            }
            Act::Filter(board, sift) => {
                self.look_at(account, board, |looking| sift.turn(&mut looking.filter));
                return vec![];
            }
            Act::Unfilter(board) => {
                self.look_at(account, board, |looking| {
                    looking.filter = Default::default();
                });
                return vec![];
            }
            Act::NewPrivate(private) => {
                if let Some(desk) = self.sections.board.get_mut(account) {
                    desk.is_private = *private;
                }
                return vec![];
            }
            Act::Sure(Ask::DeleteCard(card, _)) => {
                // Its own screen has nothing to show any more.
                if self.board_top(account) == Some(&Pane::Card(card.clone())) {
                    self.panes.back_in(&account);
                }
            }
            Act::Sure(Ask::DeleteBoard(..)) => {
                self.panes.cut_in(&account, |pane| {
                    matches!(pane, crate::Pane::Board(Pane::Board(_) | Pane::Menu(_)))
                });
            }
            _ => {}
        }
        let act = act.clone();
        self.with_boards(account, now, |boards, now| changed(boards, act, now))
    }

    pub(super) fn look_at(&mut self, account: u64, board: &Id, change: impl FnOnce(&mut Looking)) {
        if let Some(desk) = self.sections.board.get_mut(account) {
            change(desk.looking.entry(board.clone()).or_default());
        }
    }

    // The search.

    /// What was typed in the search over the cards of the workspace that is shown.
    pub(crate) fn searched_cards(&self) -> Option<&str> {
        let here = *self.panes.here()?;
        if self.board_top(here) != Some(&Pane::Search) {
            return None;
        }
        Some(&self.sections.board.get(here)?.search)
    }

    pub(crate) fn search_cards(&mut self, words: &str, now: Clock) -> Vec<Do> {
        let Some(here) = self.panes.here().copied() else {
            return vec![];
        };
        let Some(desk) = self.sections.board.get_mut(here) else {
            return vec![];
        };
        if desk.search == words {
            return vec![];
        }
        words.clone_into(&mut desk.search);
        // Without words there is nothing to wait for.
        let after = if words.trim().is_empty() { 0 } else { PAUSE };
        desk.search_at = Some(now.ticks + after);
        if after == 0 { self.tick(now) } else { vec![] }
    }

    // Texts.

    fn save_text(&mut self, account: u64, text: &Text, now: Clock) -> Vec<Do> {
        let own = self.sections.board.get(account);
        let own = own.map(|desk| desk.text(text)).unwrap_or_default();
        let theirs = self.sections.board.get_mut(account);
        let theirs = theirs.and_then(|desk| desk.beaten(text));
        let mut problem = theirs.map(|now| meanwhile(&now));
        let mut out = vec![];
        // Several cards are often made one after the other.
        let mut stays = false;
        match text {
            _ if problem.is_some() => {}
            Text::Card(card, Spot::Comment) => {
                let lists = self.accounts.account(account).map(|own| &own.lists);
                let names = lists.map(|lists| aulora_conversation::nameable(lists, None, false));
                let desk = self.sections.board.get(account);
                let sheet = desk.and_then(|desk| desk.boards().card(card));
                let body = sheet.map(|sheet| sheet.text(&Spot::Comment).to_owned());
                let users = names.zip(body);
                let users = users.map(|(names, body)| names.resolve(&body).users);
                let users = users.unwrap_or_default();
                out =
                    self.with_boards(account, now, |boards, now| boards.comment(card, users, now));
            }
            Text::Card(card, spot) => {
                out = self.with_boards(account, now, |boards, now| boards.save(card, spot, now));
            }
            Text::Board(board, spot) => {
                stays = matches!(spot, aulora_boards::BoardSpot::NewCard(_));
                out = self.with_boards(account, now, |boards, now| {
                    boards.save_board(board, spot, now)
                });
            }
            Text::Link(card) => {
                if aulora_api::board::github_link(own.trim()).is_none() {
                    problem = Some(
                        "Use the address of a repository, an issue or a pull request on github.com."
                            .to_owned(),
                    );
                } else {
                    out = self.with_boards(account, now, |boards, now| {
                        boards.link(card, own.trim(), now)
                    });
                }
            }
            Text::Estimate(card) => match number(&own) {
                Some(minutes) => {
                    let change = Change::Estimate(minutes.map(f64::from));
                    out = self
                        .with_boards(account, now, |boards, now| boards.change(card, change, now));
                }
                None => problem = Some("Write the minutes as a number.".into()),
            },
            Text::Limit(board, column) => match number(&own) {
                Some(limit) if limit != Some(0) => {
                    let setting = Setting::Limit {
                        id: column.clone(),
                        limit,
                    };
                    out = self
                        .with_boards(account, now, |boards, now| boards.set(board, setting, now));
                }
                _ => problem = Some("Write a number from 1, or nothing for no limit.".into()),
            },
            Text::Filter(board) => {
                self.look_at(account, board, |looking| looking.filter.text = own);
            }
            Text::NewBoard => {
                let desk = self.sections.board.get(account);
                let private = desk.is_some_and(|desk| desk.is_private);
                // The board opens in place of this once it is there.
                stays = true;
                if own.trim().is_empty() {
                    problem = Some("Give the board a name first.".into());
                } else {
                    out = self.with_boards(account, now, |boards, now| {
                        boards.create_board(&own, private, vec![], now)
                    });
                }
            }
        }
        let is_refused = self.is_refused(account, text);
        stays |= problem.is_some() || is_refused;
        let Some(desk) = self.sections.board.get_mut(account) else {
            return out;
        };
        match problem {
            Some(problem) => {
                self.hints.push(Hint::Say(problem.clone()));
                desk.problems.insert(text.clone(), problem);
            }
            None => {
                desk.problems.remove(text);
                if !is_refused {
                    self.hints.push(Hint::Tick);
                }
                if !stays {
                    desk.forget(text);
                }
            }
        }
        if !stays {
            self.leave_text(account, text);
        }
        out
    }

    fn leave_text(&mut self, account: u64, text: &Text) {
        if self.board_top(account) == Some(&Pane::Write(text.clone())) {
            self.panes.back_in(&account);
        }
    }

    /// Whether the text needs someone before it can be saved.
    fn is_refused(&self, account: u64, text: &Text) -> bool {
        let desk = self.sections.board.get(account);
        let state = desk
            .and_then(|desk| desk.form(text))
            .map(|form| &form.state);
        use aulora_boards::FormState::{Contested, Earlier, Refused};
        matches!(state, Some(Contested | Earlier | Refused(_)))
    }

    fn discard_text(&mut self, account: u64, text: &Text, now: Clock) -> Vec<Do> {
        let out = match text {
            Text::Card(card, spot) => {
                self.with_boards(account, now, |boards, now| boards.discard(card, spot, now))
            }
            Text::Board(board, spot) => self.with_boards(account, now, |boards, now| {
                boards.discard_board(board, spot, now)
            }),
            _ => vec![],
        };
        if let Some(desk) = self.sections.board.get_mut(account) {
            desk.forget(text);
            desk.problems.remove(text);
            // An earlier text of theirs is here now, and they see it before they save it.
            if desk.form(text).is_some() {
                return out;
            }
        }
        self.leave_text(account, text);
        out
    }

    // Files on their way to a card. An app does the same for them as for those of messages.

    /// Someone chose a file for this card. It shows at once. Then the app makes a copy, and
    /// calls [`Client::picked`], [`Client::ask_about`] or [`Client::lost`] with this number,
    /// as for a file of a message. Nothing if the card takes no more, which is said. Then don't ask
    /// for the others that they chose together with it.
    pub fn attach_to_card(&mut self, account: u64, card: &Id, name: String) -> Option<u64> {
        if self.is_leaving(account) {
            return None;
        }
        let desk = self.sections.board.get_mut(account)?;
        let coming = desk.coming.iter().filter(|own| own.card == *card).count();
        if desk.boards().file_places(card) <= coming {
            self.tell(&too_many_files());
            return None;
        }
        desk.last += 1;
        desk.coming.push(Coming {
            file: desk.last,
            card: card.clone(),
            name,
            asks: None,
            problem: None,
        });
        Some(desk.last)
    }

    /// Whether this number is of a file for a card.
    pub(crate) fn is_for_card(file: u64) -> bool {
        // Those for Drive are larger still.
        file > CARDS && !drive::is_file(file)
    }

    pub(crate) fn picked_for_card(
        &mut self,
        account: u64,
        file: u64,
        picked: Picked,
        now: Clock,
    ) -> Vec<Do> {
        let desk = self.sections.board.get_mut(account);
        let card = desk.and_then(|desk| {
            let at = desk.coming.iter().position(|own| own.file == file)?;
            Some(desk.coming.remove(at).card)
        });
        let Some(card) = card else {
            // Someone took it out meanwhile, or their session has ended.
            self.free_copy(account, file, picked.source);
            return vec![];
        };
        self.with_boards(account, now, |boards, now| {
            // Whatever needed an answer has one by now.
            boards.attach(&card, picked, false, now).1
        })
    }

    /// False if someone took it out meanwhile. Then its copy goes, and there is nothing to ask.
    pub(crate) fn ask_about_for_card(&mut self, account: u64, file: u64, picked: Picked) -> bool {
        let desk = self.sections.board.get_mut(account);
        let own = desk.and_then(|desk| desk.coming.iter_mut().find(|own| own.file == file));
        if let Some(own) = own {
            own.asks = Some(picked);
            return true;
        }
        self.free_copy(account, file, picked.source);
        false
    }

    /// Someone sends it, although it may say where it was taken.
    pub(crate) fn send_to_card_anyway(&mut self, account: u64, file: u64, now: Clock) -> Vec<Do> {
        if !Self::is_for_card(file) {
            return self.with_boards(account, now, |boards, now| boards.send_anyway(file, now));
        }
        let desk = self.sections.board.get_mut(account);
        let own = desk.and_then(|desk| desk.coming.iter_mut().find(|own| own.file == file));
        match own.and_then(|own| own.asks.take()) {
            Some(picked) => self.picked_for_card(account, file, picked, now),
            None => vec![],
        }
    }

    pub(crate) fn lost_for_card(&mut self, account: u64, file: u64, why: String) {
        let desk = self.sections.board.get_mut(account);
        let own = desk.and_then(|desk| desk.coming.iter_mut().find(|own| own.file == file));
        if let Some(own) = own {
            own.problem = Some(why);
        }
    }

    pub(crate) fn drop_coming(&mut self, account: u64, file: u64) {
        let Some(desk) = self.sections.board.get_mut(account) else {
            return;
        };
        let Some(at) = desk.coming.iter().position(|own| own.file == file) else {
            return;
        };
        if let Some(picked) = desk.coming.remove(at).asks {
            let (owner, source) = (desk.owner.clone(), picked.source);
            self.rooms.chores.push(Chore::Free { owner, source });
        }
    }

    pub(crate) fn read_for_card(
        &mut self,
        account: u64,
        read: aulora_boards::Read,
        bytes: Option<aulora_account::Bytes>,
        now: Clock,
    ) -> Vec<Do> {
        self.with_boards(account, now, |boards, now| boards.read(read, bytes, now))
    }
}

/// Someone changed something with a tap.
fn changed(boards: &mut Boards, act: Act, now: Now) -> Out {
    let item = |boards: &mut Boards, card: Id, item| boards.change(&card, Change::Item(item), now);
    match act {
        Act::Step(card, step) => boards.step(&card, step, now),
        Act::MoveTo(card, column) => {
            let to = Slot {
                column,
                before: None,
            };
            boards.go(&card, to, now)
        }
        Act::Priority(card, one) => boards.change(&card, Change::Priority(one), now),
        Act::Person(card, user, on) => boards.change(&card, Change::Person(user, on), now),
        Act::Label(card, label, on) => boards.change(&card, Change::Label(label, on), now),
        Act::Day(card, when, day) => {
            let at = day.as_deref().and_then(|day| when.at(day));
            let change = match when {
                When::Start => Change::Start(at),
                When::Due => Change::Due(at),
            };
            boards.change(&card, change, now)
        }
        Act::Estimate(card, minutes) => {
            boards.change(&card, Change::Estimate(minutes.map(f64::from)), now)
        }
        Act::Tick(card, id, done) => item(boards, card, ItemChange::Tick { id, done }),
        Act::MoveItem(card, id, before) => item(boards, card, ItemChange::Move { id, before }),
        Act::RemoveItem(card, id, text) => item(boards, card, ItemChange::Remove { id, text }),
        Act::Timer(card, true) => boards.start_timer(&card, now),
        Act::Timer(card, false) => boards.stop_timer(&card, now),
        Act::Archive(card, archived) => boards.archive_card(&card, archived, now),
        Act::Older(card) => boards.load_older(&card, now),
        Act::LookAgain(card) => boards.look_again(&card, now),
        Act::Again(file) => boards.retry(file, now),
        Act::Stop(file) => boards.stop(file, now),
        Act::Retry(number) => boards.send_again(number, now),
        Act::PutStray(board, key, column) => boards.put_stray(&board, &key, &column, now),
        Act::Replace(Text::Card(card, spot)) => boards.replace(&card, &spot, now),
        Act::Replace(Text::Board(board, spot)) => boards.replace_board(&board, &spot, now),
        Act::MoreHits => boards.find_more(VIEW, now),
        Act::ArchiveBoard(board, archived) => boards.archive_board(&board, archived, now),
        Act::MoveColumn(board, id, before) => {
            boards.set(&board, Setting::MoveColumn { id, before }, now)
        }
        Act::RemoveColumn(board, id, name) => {
            boards.set(&board, Setting::RemoveColumn { id, name }, now)
        }
        Act::ColorLabel(board, id, color) => {
            boards.set(&board, Setting::ColorLabel { id, color }, now)
        }
        Act::RemoveLabel(board, id, name) => {
            boards.set(&board, Setting::RemoveLabel { id, name }, now)
        }
        Act::Private(board, private) => {
            let people = BTreeMap::new();
            boards.set(&board, Setting::Share { private, people }, now)
        }
        Act::Member(board, user, on) => {
            let private = boards.board(&board).and_then(|open| open.board());
            let private = private.is_none_or(|board| board.private);
            let people = [(user, on)].into();
            boards.set(&board, Setting::Share { private, people }, now)
        }
        Act::Sure(Ask::DeleteCard(card, seen)) => boards.delete_card(&card, seen, now),
        Act::Sure(Ask::DeleteBoard(board, seen)) => boards.delete_board(&board, seen, now),
        Act::Sure(Ask::DeleteComment(card, comment, seen)) => {
            boards.delete_comment(&card, &comment, seen, now)
        }
        Act::Sure(Ask::Detach(card, file)) => boards.detach(&card, &file, now),
        Act::Sure(Ask::Unlink(card, url)) => {
            boards.change(&card, Change::GithubLink(url, false), now)
        }
        Act::Sure(Ask::Drop(board, key, seen)) => boards.drop_stray(&board, &key, seen, now),
        // The client itself does these.
        Act::Open(_)
        | Act::AddFile(..)
        | Act::File(_)
        | Act::Copy(_)
        | Act::Browse(_)
        | Act::Channel(_)
        | Act::Message(..)
        | Act::Save(_)
        | Act::Replace(_)
        | Act::Discard(_)
        | Act::Show(..)
        | Act::Filter(..)
        | Act::Unfilter(_)
        | Act::Anyway(_)
        | Act::NewPrivate(_) => boards.tick(now),
    }
}
