//! The search for messages of a workspace. The phone has an index of its own, because the
//! server has none, and fills it while someone searches. The server is asked about every
//! result before it is shown.

use aulora_account::{Account, Do, Now};
use aulora_api::Id;
use aulora_conversation::{Search, Talks};

use crate::{
    Client, Numbers, Pane,
    chat::Room,
    text,
    view::{Action, Kind, Row, Shape, Spot, View},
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
    /// When to look for them.
    at: Option<u64>,
    /// How many channels were searched in full, and how many there were, at the last look.
    progress: (usize, usize),
}

impl Client {
    /// What was typed in the field of [`Kind::Search`], in the workspace that is shown.
    pub fn searched(&self) -> &str {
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

    /// The field of [`Kind::Search`] has this text now.
    pub fn search(&mut self, words: &str, now: Now) -> Vec<Do> {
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
        let finding = self.finding.entry(here).or_default();
        if finding.words == words {
            return vec![];
        }
        words.clone_into(&mut finding.words);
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
        let mut out = vec![];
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
        }
        out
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
            }
            let is_spare = self.is_spare && self.panes.here() == Some(&account);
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

    /// Opens a message with those around it, or the thread that it is in.
    pub(crate) fn open_message(&mut self, room: Room, message: Id, now: Now) -> Vec<Do> {
        self.panes.push(room.account, Pane::Room(room.clone()));
        let mut out = self.sync(now);
        out.extend(self.with(&room, now, |talk, now| talk.go_to(message, now)));
        out
    }
}

pub(crate) fn view(
    account: &Account,
    numbers: &mut Numbers,
    talks: Option<&Talks>,
    finding: Option<&Finding>,
) -> View {
    let mut view = View {
        shape: Shape {
            title: "Search".into(),
            text: None,
            fields: vec![Kind::Search],
            buttons: vec![],
            goes_back: true,
            is_list: true,
            spot: Some(Spot::Search(account.number)),
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: vec![],
    };
    let (Some(talks), Some(finding)) = (talks, finding) else {
        view.status = Some("Type a word to search your messages.".into());
        return view;
    };
    let search = talks.search();
    view.status = status(search, finding, talks.searched());
    for message in &search.messages {
        let lists = &account.lists;
        let channel = lists.channel(&message.channel);
        let channel = channel.map_or_else(|| "…".into(), |channel| lists.title(channel));
        let body = message.body.as_deref().unwrap_or_default();
        let (text, _) = text::draw(lists, &account.kept.user, body, &message.mentions);
        view.rows.push(Row {
            id: numbers.of(account, format!("found {}", message.id)),
            title: format!("{} · {channel}", lists.called(&message.author)),
            detail: excerpt(&text, &finding.words),
            at: Some(message.at),
            is_heading: false,
            badge: None,
            tap: Some((
                Action::OpenMessage(account.number, message.channel.clone(), message.id.clone()),
                "Open",
            )),
            ..Row::default()
        });
    }
    if search.has_more() {
        view.rows.push(Row {
            id: numbers.of(account, "more results".into()),
            title: "Show more".into(),
            detail: String::new(),
            at: None,
            is_heading: false,
            badge: None,
            tap: Some((Action::MoreResults(account.number), "Show")),
            ..Row::default()
        });
    }
    view
}

fn status(search: &Search, finding: &Finding, (done, all): (usize, usize)) -> Option<String> {
    if let Some(problem) = &search.problem {
        return Some(problem.clone());
    }
    let mut parts = vec![];
    if finding.words.trim().is_empty() {
        parts.push("Type a word to search your messages.".to_owned());
    } else if search.messages.is_empty() {
        let waits = search.is_busy || finding.at.is_some() || !search.is_done;
        parts.push(
            if waits {
                "Searching…"
            } else {
                "Nothing found."
            }
            .to_owned(),
        );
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

/// The part of a message around the first word that was searched, on one line.
fn excerpt(text: &str, words: &str) -> String {
    let text: Vec<char> = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    // One for each, so that the places stay the same.
    let low = |c: &char| c.to_lowercase().next().unwrap_or(*c);
    let lower: Vec<char> = text.iter().map(low).collect();
    let first: Vec<char> = words
        .split_whitespace()
        .next()
        .unwrap_or("")
        .chars()
        .collect();
    let first: Vec<char> = first.iter().map(low).collect();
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
}
