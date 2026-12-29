//! The search of a workspace, for conversations, people and messages. For messages, the phone
//! has an index of its own, because the server has none, and fills it while someone searches.
//! The server is asked about every message before it is shown.

use aulora_account::{Account, Do, Now};
use aulora_api::Id;
use aulora_conversation::{Search, Talks};
use aulora_people::{Of, People};

use crate::{
    Client, Pane,
    chat::Room,
    people,
    rows::List,
    text::{self, Look, Mark},
    view::{Action, Kind, Scope, Shape, Spot, View},
};

/// Someone who types goes on within this time. Each search asks the server.
pub(crate) const PAUSE: u64 = 300;
/// How long the app is left alone before the index is filled without a search.
pub(crate) const SETTLE: u64 = 10_000;
/// Between two rounds of that, if there is something new.
const AGAIN: u64 = 60_000;
/// Of a message in the list of results, in characters.
const SHOWN: usize = 160;
/// What stands before the word that was found.
const BEFORE: usize = 40;
/// How many conversations and how many people stand above the messages.
const FIRST: usize = 4;

/// An account whose index is filled.
pub(crate) struct Ahead {
    /// When that was last begun, or when it became possible.
    since: u64,
    ran: Option<Round>,
}

/// What an index was last told to do.
struct Round {
    slow: bool,
    /// Each with the time of its last message.
    channels: Vec<(Id, Option<i64>)>,
}

#[derive(Default)]
pub(crate) struct Finding {
    pub words: String,
    /// Everything if there is none.
    scope: Option<Scope>,
    /// When to look for them.
    at: Option<u64>,
    /// How many channels were searched in full, and how many there were, at the last look.
    progress: (usize, usize),
}

impl Client {
    /// What was typed in the field above the list that is shown, such as [`Kind::Search`].
    pub fn searched(&self) -> &str {
        if let Some(account) = self.finds_repositories() {
            let desk = self.sections.services.of(account);
            return desk.map_or("", |desk| &desk.find);
        }
        if let Some(words) = self.searched_cards().or_else(|| self.searched_notes()) {
            return words;
        }
        if let Some((account, of)) = self.found_people() {
            let desk = self.sections.people.of(account);
            return desk.map_or("", |desk| desk.people.searched(of));
        }
        if let Some(account) = self.finds_files() {
            let desk = self.sections.drive.of(account);
            return desk.map_or("", |desk| &desk.words);
        }
        let here = self.panes.here();
        let finding = here.and_then(|here| self.finding.get(here));
        finding.map_or("", |finding| &finding.words)
    }

    /// The field above the list that is shown has this text now.
    pub fn search(&mut self, words: &str, now: Now) -> Vec<Do> {
        if let Some(account) = self.finds_repositories() {
            if let Some(desk) = self.sections.services.of_mut(account) {
                words.clone_into(&mut desk.find);
            }
            return vec![];
        }
        if self.searched_cards().is_some() {
            return self.search_cards(words, now);
        }
        if let Some((account, of)) = self.found_people() {
            let mut out = self.with_people(account, now, |people, accounts, now| {
                people.search(accounts, of, words, now)
            });
            self.settled(&mut out, now);
            return out;
        }
        if let Some(account) = self.finds_files() {
            if let Some(desk) = self.sections.drive.of_mut(account) {
                desk.look_for(words, now);
            }
            return self.tick(now);
        }
        let Some(here) = self.panes.here().copied() else {
            return vec![];
        };
        if self.searched_notes().is_some() {
            return self.search_notes(here, words, now);
        }
        let finding = self.finding.entry(here).or_default();
        if finding.words == words {
            return vec![];
        }
        words.clone_into(&mut finding.words);
        finding.scope = None;
        // Without words there is nothing to wait for.
        let after = if words.trim().is_empty() { 0 } else { PAUSE };
        finding.at = Some(now.ticks + after);
        if after == 0 { self.tick(now) } else { vec![] }
    }

    pub(crate) fn more_results(&mut self, account: u64, now: Now) -> Vec<Do> {
        self.rooms
            .act(account, now, |talks| talks.more_results(now))
    }

    /// When the next search begins, or the index can be filled.
    pub(crate) fn finding_wake(&self) -> Option<u64> {
        let finding = self.finding.values().filter_map(|one| one.at);
        finding.chain(self.ahead_wake).min()
    }

    pub(crate) fn find_due(&mut self, now: Now) -> Vec<Do> {
        let (mut out, mut due) = (vec![], vec![]);
        for (number, finding) in &mut self.finding {
            if finding.at.take_if(|at| *at <= now.ticks).is_none() {
                continue;
            }
            let account = self.accounts.account(*number);
            let channels = account.map(Account::readable).unwrap_or_default();
            let channels = channels.into_iter().map(|(id, _)| id).collect();
            let words = finding.words.as_str();
            out.extend(self.rooms.act(*number, now, |talks| {
                finding.progress = talks.searched();
                talks.look_for(words, channels, now)
            }));
            due.push((*number, finding.words.clone()));
        }
        for (number, words) in due {
            out.extend(self.find_people(number, &words, now));
        }
        out
    }

    fn find_people(&mut self, account: u64, words: &str, now: Now) -> Vec<Do> {
        self.with_people(account, now, |people, accounts, now| {
            people.find(accounts, words, now)
        })
    }

    /// The results are others, or more channels are searched in full.
    pub(crate) fn found(&mut self, account: u64, now: Now) -> Vec<Do> {
        let (Some(talks), Some(finding)) =
            (self.rooms.talks(account), self.finding.get_mut(&account))
        else {
            return vec![];
        };
        let search = talks.search();
        // Whoever has gone to the next page isn't taken back to the first.
        let is_first = !search.is_busy && !search.is_further;
        if finding.progress != talks.searched() && is_first && !finding.words.trim().is_empty() {
            finding.progress = talks.searched();
            finding.at.get_or_insert(now.ticks + PAUSE);
        }
        let authors = search.messages.iter().map(|one| one.author.clone());
        let authors = authors.collect();
        self.accounts.ask_names(account, authors)
    }

    /// What the phone says of itself: whether its connection is `metered`, and whether it is
    /// `saving` its battery. Until an app has said so, both count as true. Tell it whenever
    /// either may have changed.
    pub fn limits(&mut self, metered: bool, saving: bool, now: Now) -> Vec<Do> {
        self.is_spare = !metered && !saving;
        let mut out = vec![];
        self.settled(&mut out, now);
        out
    }

    /// Fills the index of the search, a channel at a time and the newest first. While the
    /// search is open that is quick, whatever it costs. Otherwise it is slow, only for the
    /// workspace that is shown, and only if data and battery are to spare. Nothing runs while
    /// the app isn't in front. Also forgets the results of a search that is closed.
    pub(crate) fn look_ahead(&mut self, now: Now) -> Vec<Do> {
        let mut out = vec![];
        self.ahead_wake = None;
        let numbers: Vec<u64> = self.accounts.all().iter().map(|one| one.number).collect();
        for account in numbers {
            let is_open = self.panes.open(&account).contains(&Pane::Search);
            if !is_open && self.finding.remove(&account).is_some() {
                let forget = |talks: &mut Talks| talks.look_for("", vec![], now);
                out.extend(self.rooms.act(account, now, forget));
                out.extend(self.find_people(account, "", now));
            }
            let has_session = self.accounts.signed_in().any(|own| own.number == account);
            let is_spare = self.is_spare && has_session && self.panes.here() == Some(&account);
            let own = self.accounts.account(account);
            let own = own.filter(|own| own.is_online() && self.is_shown);
            let own = own.filter(|_| is_open || is_spare);
            let channels = own.map(Account::readable).unwrap_or_default();
            if channels.is_empty() {
                // Also one that hasn't begun.
                if let Some(Ahead { ran: Some(_), .. }) = self.ahead.remove(&account) {
                    let accounts = &mut self.accounts;
                    let rest = |talks: &mut Talks| talks.rest(accounts, now);
                    out.extend(self.rooms.act(account, now, rest));
                }
                continue;
            }
            let slow = !is_open;
            let ahead = self.ahead.entry(account).or_insert_with(|| Ahead {
                since: now.ticks,
                ran: None,
            });
            let due = match &ahead.ran {
                // What someone looks at comes first after a start.
                None if slow => ahead.since + SETTLE,
                Some(last) if last.slow == slow => {
                    if last.channels == channels {
                        continue;
                    }
                    ahead.since + AGAIN
                }
                _ => now.ticks,
            };
            if due > now.ticks {
                let next = self.ahead_wake.map_or(due, |other| other.min(due));
                self.ahead_wake = Some(next);
                continue;
            }
            ahead.since = now.ticks;
            let given = channels.clone();
            ahead.ran = Some(Round {
                slow,
                channels: given,
            });
            let accounts = &mut self.accounts;
            let run = |talks: &mut Talks| talks.read_ahead(accounts, channels, slow, now);
            out.extend(self.rooms.act(account, now, run));
        }
        out
    }

    /// Shows only one kind of what was found, and all of it, or every kind again.
    pub(crate) fn search_in(&mut self, account: u64, scope: Option<Scope>) {
        if let Some(finding) = self.finding.get_mut(&account) {
            finding.scope = scope;
        }
    }

    /// Whoever opens what they found may want to look for it again.
    pub(crate) fn remember_search(&mut self, action: &Action, now: Now) {
        let leads = matches!(
            action,
            Action::OpenChannel(..)
                | Action::OpenMessage(..)
                | Action::People(_, people::Act::Open(people::Pane::Person(_)))
        );
        if !leads || self.panes.top() != Some(&Pane::Search) {
            return;
        }
        let here = self.panes.here();
        if let Some((account, finding)) = here.and_then(|here| self.finding.get_key_value(here)) {
            let searches = &mut self.sections.searches;
            searches.remember(*account, &finding.words, now);
        }
    }

    pub(crate) fn search_view(&mut self, account: u64) -> Option<View> {
        let own = self.accounts.account(account)?;
        let (talks, finding) = (self.rooms.talks(account), self.finding.get(&account));
        let people = self.sections.people.of(account).map(|desk| &desk.people);
        let mut list = List::new(own, &mut self.numbers, "search".into());
        let finding = finding.filter(|finding| !finding.words.trim().is_empty());
        let status = if let Some(finding) = finding {
            let others = found(own, people, finding, self.now, &mut list);
            let talks = talks.filter(|_| finding.scope.is_none());
            talks.and_then(|talks| {
                messages(own, people, talks.search(), &finding.words, &mut list);
                status(talks.search(), finding, talks.searched(), others)
            })
        } else {
            recent(account, self.sections.searches.of(account), &mut list);
            Some("Type a word to find messages, conversations and people.".into())
        };
        Some(View {
            shape: Shape {
                title: "Search".into(),
                fields: vec![Kind::Search],
                goes_back: true,
                is_list: true,
                spot: Some(Spot::Search(account)),
                ..Shape::default()
            },
            status,
            busy: false,
            rows: list.rows,
        })
    }

    /// Opens a message with those around it, or the thread that it is in.
    pub(crate) fn open_message(&mut self, room: Room, message: Id, now: Now) -> Vec<Do> {
        self.panes.push(room.account, Pane::Room(room.clone()));
        let mut out = self.sync(now);
        out.extend(self.with(&room, now, |talk, now| talk.go_to(message, now)));
        out
    }
}

/// What someone searched for last.
fn recent(account: u64, searches: &[String], list: &mut List<'_>) {
    if searches.is_empty() {
        return;
    }
    list.heading("Recent");
    for words in searches {
        let again = Action::SearchFor(account, words.clone());
        list.tap(&format!("recent {words}"), words, "", again, "Search");
    }
    let forget = Action::ForgetSearches(account);
    list.tap("forget", "Clear recent searches", "", forget, "Clear");
}

/// The conversations and the people whose names have the words in them. True if there are some.
fn found(
    account: &Account,
    people: Option<&People>,
    finding: &Finding,
    now: Now,
    list: &mut List<'_>,
) -> bool {
    let number = account.number;
    let scope = finding.scope;
    let shows = |one| scope.is_none_or(|own| own == one);
    let most = if scope.is_some() { usize::MAX } else { FIRST };
    if scope.is_some() {
        let all = Action::SearchIn(number, None);
        list.tap("all kinds", "Back to all results", "", all, "Show");
    }
    let words = finding.words.trim().to_lowercase();
    let groups = account.lists.groups().into_iter();
    let entries = groups.flat_map(|group| group.channels);
    let entries = entries.filter(|entry| entry.title.to_lowercase().contains(&words));
    let entries: Vec<_> = entries.collect();
    if shows(Scope::Conversations) && !entries.is_empty() {
        list.heading("Conversations");
        let count = entries.len();
        for entry in entries.iter().take(most) {
            let open = Action::OpenChannel(number, entry.id.clone());
            let key = format!("channel {}", entry.id);
            let row = list.tap(&key, &entry.title, &entry.detail, open, "Open");
            if let Some(people) = people {
                people::dress(account, people, &entry.id, now, row);
            }
        }
        if count > most {
            let all = Action::SearchIn(number, Some(Scope::Conversations));
            let title = format!("Show all {count} conversations");
            list.tap("all conversations", title, "", all, "Show");
        }
    }
    // Until the pause after typing is over, that list is the one for other words.
    let people = people.filter(|people| people.searched(Of::Found) == finding.words);
    let Some(people) = people.filter(|_| shows(Scope::People)) else {
        return !entries.is_empty();
    };
    let listed = people.listed(Of::Found);
    let met = listed.groups.iter().flat_map(|group| &group.people);
    let met: Vec<_> = met
        .filter(|person| person.user != account.kept.user)
        .collect();
    if !met.is_empty() {
        list.heading("People");
        let time = people::time(account, now);
        for person in met.iter().take(most) {
            people::person_row(account, people, person, time, list);
        }
        if scope.is_some() {
            people::more(number, people, Of::Found, list);
        } else if met.len() > most || listed.more {
            let all = Action::SearchIn(number, Some(Scope::People));
            list.tap("all people", "Show more people", "", all, "Show");
        }
    }
    !entries.is_empty() || !met.is_empty()
}

fn messages(
    account: &Account,
    people: Option<&People>,
    search: &Search,
    words: &str,
    list: &mut List<'_>,
) {
    if !search.messages.is_empty() {
        list.heading("Messages");
    }
    let lists = &account.lists;
    for message in &search.messages {
        let channel = lists.channel(&message.channel);
        let channel = channel.map_or_else(|| "…".into(), |channel| lists.title(channel));
        let author = lists.called(&message.author);
        let mut title = format!("{author} · {channel}");
        if message.thread.is_some() {
            title.push_str(" · Thread");
        }
        let body = message.body.as_deref().unwrap_or_default();
        let (text, _) = text::draw(lists, &account.kept.user, body, &message.mentions);
        let text = excerpt(&text, words);
        let found = marks(&text, words);
        let (channel, id) = (message.channel.clone(), message.id.clone());
        let open = Action::OpenMessage(account.number, channel, id);
        let row = list.tap(&format!("found {}", message.id), title, text, open, "Open");
        row.at = Some(message.at);
        row.marks = found;
        row.face = people.map(|people| {
            let face = people::face(account, people, &message.author, author);
            face.of_author()
        });
    }
    // Also if none is left, because all that were shown are deleted by now.
    if search.has_more() && !(search.is_busy && search.messages.is_empty()) {
        let more = Action::MoreResults(account.number);
        let title = match search.problem {
            Some(_) => "Try again",
            None => "Show more",
        };
        list.tap("more results", title, "", more, "Show");
    }
}

/// How the search for messages stands. `others` says whether something else was found.
fn status(
    search: &Search,
    finding: &Finding,
    (done, all): (usize, usize),
    others: bool,
) -> Option<String> {
    if let Some(problem) = &search.problem {
        return Some(problem.clone());
    }
    let mut parts = vec![];
    if search.messages.is_empty() {
        let waits = search.is_busy || finding.at.is_some() || !search.is_done;
        if waits {
            parts.push("Searching…".to_owned());
        } else if !others && !search.has_more() {
            parts.push("Nothing found.".to_owned());
        }
    } else if search.cut_short {
        parts.push("Add a word to find more.".to_owned());
    }
    if done < all {
        parts.push(format!(
            "{done} of {all} channels are searched in full so far. Older messages of the \
             others can be missing."
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Letter by letter, so that the places stay the same.
fn low(letter: char) -> char {
    letter.to_lowercase().next().unwrap_or(letter)
}

/// Where one of these words is in the text. A single letter would be nearly everywhere, unless
/// it is a word of its own, as in Chinese.
fn marks(text: &str, words: &str) -> Vec<Mark> {
    let words = words.split_whitespace();
    let words = words.map(|word| word.chars().map(low).collect::<Vec<char>>());
    let words = words.filter(|word| word.len() > 1 || !word[0].is_ascii());
    let words: Vec<Vec<char>> = words.collect();
    let letters: Vec<char> = text.chars().collect();
    let lower: Vec<char> = letters.iter().copied().map(low).collect();
    let (mut at, mut units) = (0, 0);
    let mut out = vec![];
    while at < letters.len() {
        let here = words.iter().filter(|word| lower[at..].starts_with(word));
        let found = here.map(Vec::len).max();
        let to = at + found.unwrap_or(1);
        let from = units;
        units += letters[at..to]
            .iter()
            .map(|letter| letter.len_utf16())
            .sum::<usize>();
        if found.is_some() {
            let look = Look::Bold;
            out.push(Mark {
                from,
                to: units,
                look,
            });
        }
        at = to;
    }
    out
}

/// The part of a message around the first word that was searched, on one line.
pub(crate) fn excerpt(text: &str, words: &str) -> String {
    let text: Vec<char> = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    let lower: Vec<char> = text.iter().copied().map(low).collect();
    let first: Vec<char> = words
        .split_whitespace()
        .next()
        .unwrap_or("")
        .chars()
        .collect();
    let first: Vec<char> = first.into_iter().map(low).collect();
    let found = lower
        .windows(first.len().max(1))
        .position(|part| part == first);
    let from = match found {
        Some(at) if at > SHOWN / 2 => at - BEFORE,
        _ => 0,
    };
    let to = (from + SHOWN).min(text.len());
    let mut out = String::new();
    if from > 0 {
        out.push('…');
    }
    out.extend(&text[from..to]);
    if to < text.len() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_shows_the_word_that_was_found() {
        assert_eq!(excerpt("One\n two", "two"), "One two");
        let long = format!("{}Lighthouse {}", "word ".repeat(60), "word ".repeat(60));
        let part = excerpt(&long, "LIGHT open");
        assert!(part.starts_with('…') && part.ends_with('…') && part.contains("Lighthouse"));
        assert_eq!(part.chars().count(), SHOWN + 2);
        // Its place can't be found, as when only a form of the word is there.
        assert!(excerpt(&long, "other").starts_with("word"));
        assert_eq!(excerpt("", "x"), "");
    }

    #[test]
    fn found_words_are_marked_as_a_phone_counts() {
        let at = |text: &str, words: &str| -> Vec<(usize, usize)> {
            let marks = marks(text, words).into_iter();
            marks.map(|mark| (mark.from, mark.to)).collect()
        };
        assert_eq!(
            at("The hut, two huts", "HUT the"),
            [(0, 3), (4, 7), (13, 16)]
        );
        // An emoji has two units, and the longest word wins.
        assert_eq!(at("🚀 huts", "hut huts"), [(3, 7)]);
        assert!(at("a cat", "a").is_empty() && at("", "x y").is_empty());
        assert_eq!(at("山の家", "家"), [(2, 3)]);
    }
}
