//! GitHub links in messages: which ones count, and what may be shown about them.
//!
//! A title in a private repository is private. So a reader sees one only if the author of the
//! message shared it, or if the reader's own account at GitHub can see it. The server answers
//! both. No client asks GitHub, and none guesses more from an address than the address says.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Id,
    board::{GithubTarget, github_link},
    github::{Card, MAX_CARDS, MAX_LINKS, MAX_MESSAGES, Preview, Resolved, Shared},
};

use crate::github::{kind, state};

const PREFIX: &str = "https://github.com/";

/// The addresses of repositories, issues and pull requests in a text, each one once and in
/// their short form. The server finds the same ones. A page of a pull request counts as the
/// pull request.
pub fn links(text: &str) -> Vec<String> {
    let mut found: Vec<String> = vec![];
    for (at, _) in text.match_indices(PREFIX) {
        let rest = &text[at..];
        let ends = |c: char| c.is_whitespace() || "<>()[]{}\"'`|\\?#".contains(c);
        let url = &rest[..rest.find(ends).unwrap_or(rest.len())];
        let url = url.trim_end_matches(['.', ',', ';', ':', '!', '*']);
        let parts: Vec<&str> = url[PREFIX.len()..].split('/').collect();
        let short = match parts[..] {
            [owner, name, what @ ("issues" | "pull"), number, ..] => {
                format!("{PREFIX}{owner}/{name}/{what}/{number}")
            }
            _ => url.trim_end_matches('/').to_owned(),
        };
        let new = github_link(&short).is_some() && !found.iter().any(|own| same(own, &short));
        if new {
            found.push(short);
        }
        if found.len() == MAX_CARDS {
            break;
        }
    }
    found
}

/// Whether two addresses lead to the same thing. GitHub ignores case.
fn same(one: &str, other: &str) -> bool {
    match (github_link(one), github_link(other)) {
        (Some(one), Some(other)) => {
            one.target == other.target && one.repository.eq_ignore_ascii_case(other.repository)
        }
        _ => false,
    }
}

/// The short name of an address, such as `ridgeline/maps#7`. It says no more than the address.
pub fn name(url: &str) -> Option<String> {
    let link = github_link(url)?;
    Some(match link.target {
        GithubTarget::Repository => link.repository.to_owned(),
        GithubTarget::Issue(number) | GithubTarget::Pull(number) => {
            format!("{}#{number}", link.repository)
        }
    })
}

/// What something is and how it stands, such as "Pull request, merged".
pub fn about(shared: &Shared) -> String {
    match (shared.kind, shared.state) {
        (None, _) => "Repository".into(),
        (Some(what), None) => kind(what).into(),
        (Some(what), Some(now)) => {
            format!("{}, {}", kind(what), state(now, false).to_lowercase())
        }
    }
}

/// A question for the server. Answer it with [`Cards::cards`] or [`Cards::resolved`], or with
/// [`Cards::failed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// With [`GetCards`](aulora_api::github::GetCards).
    Cards(Vec<Id>),
    /// With [`Resolve`](aulora_api::github::Resolve).
    Resolve(Vec<String>),
}

/// What is shown under a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown<'a> {
    pub shared: &'a Shared,
    /// Everyone who reads the message sees it. Otherwise only this reader does.
    pub by_author: bool,
}

/// A link in someone's own message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    pub url: String,
    /// Everyone sees what it is.
    pub shared: bool,
}

/// What this client knows about the links in the messages that it shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cards {
    /// The links of each message that is or was on screen.
    seen: BTreeMap<Id, Vec<String>>,
    /// What authors shared. A message without an entry hasn't been asked about.
    shared: BTreeMap<Id, Vec<Shared>>,
    /// What the reader's own account sees, by the address in lower case.
    own: BTreeMap<String, Option<Shared>>,
    messages: BTreeSet<Id>,
    links: BTreeSet<String>,
    /// These failed, and wait for [`Cards::again`].
    later: Vec<Ask>,
}

impl Cards {
    /// A message is drawn, or its text is another one now.
    pub fn see(&mut self, message: &Id, text: &str) {
        let links = links(text);
        if links.is_empty() {
            self.forget(message);
            return;
        }
        if self.seen.get(message) == Some(&links) {
            return;
        }
        self.seen.insert(message.clone(), links);
        if self.shared.contains_key(message) {
            self.want_own(message);
        } else {
            self.messages.insert(message.clone());
        }
    }

    /// A message was deleted, or has no such link any more.
    pub fn forget(&mut self, message: &Id) {
        self.seen.remove(message);
        self.shared.remove(message);
        self.messages.remove(message);
    }

    /// The stream of the channel says `github` with this message: its author shared something,
    /// or took it back.
    pub fn changed(&mut self, message: &Id) {
        if self.seen.contains_key(message) {
            self.messages.insert(message.clone());
        }
    }

    /// Asks about everything once more, after events may have been missed.
    pub fn again(&mut self) {
        self.messages.extend(self.seen.keys().cloned());
        for ask in std::mem::take(&mut self.later) {
            if let Ask::Resolve(links) = ask {
                self.links.extend(links);
            }
        }
    }

    /// The reader connected an account at GitHub, another one or none. What the last one saw
    /// is nobody else's business.
    pub fn stranger(&mut self) {
        self.own.clear();
        self.links.clear();
        for message in self.shared.keys().cloned().collect::<Vec<_>>() {
            self.want_own(&message);
        }
    }

    /// The next question, or nothing. `connected` says whether the reader has an account at
    /// GitHub in use, because without one there is nothing to look up. Ask one at a time.
    pub fn ask(&mut self, connected: bool) -> Option<Ask> {
        if !self.messages.is_empty() {
            let mut some = vec![];
            while some.len() < MAX_MESSAGES
                && let Some(message) = self.messages.pop_first()
            {
                some.push(message);
            }
            return Some(Ask::Cards(some));
        }
        if !connected || self.links.is_empty() {
            return None;
        }
        let mut some = vec![];
        while some.len() < MAX_LINKS
            && let Some(link) = self.links.pop_first()
        {
            some.push(link);
        }
        Some(Ask::Resolve(some))
    }

    /// The answer to [`Ask::Cards`].
    pub fn cards(&mut self, asked: &[Id], found: Vec<Card>) {
        for message in asked {
            if self.seen.contains_key(message) {
                self.shared.insert(message.clone(), vec![]);
            }
        }
        for card in found {
            if let Some(shared) = self.shared.get_mut(&card.message) {
                shared.push(card.shared);
            }
        }
        for message in asked {
            self.want_own(message);
        }
    }

    /// The answer to [`Ask::Resolve`].
    pub fn resolved(&mut self, found: Vec<Resolved>) {
        for one in found {
            self.own.insert(one.url.to_lowercase(), one.now);
        }
    }

    /// There was no answer. Nothing is asked again before [`Cards::again`].
    pub fn failed(&mut self, ask: Ask) {
        self.later.push(ask);
    }

    fn want_own(&mut self, message: &Id) {
        let links = self.seen.get(message).into_iter().flatten();
        for link in links {
            let shared = self.shared.get(message).into_iter().flatten();
            let known = self.own.contains_key(&link.to_lowercase());
            if !known && !shared.into_iter().any(|one| same(&one.url, link)) {
                self.links.insert(link.clone());
            }
        }
    }

    /// What to show under a message, in the order of its links.
    pub fn of(&self, message: &Id) -> Vec<Shown<'_>> {
        let links = self.seen.get(message).into_iter().flatten();
        let find = |link: &String| {
            let mut shared = self.shared.get(message).into_iter().flatten();
            let by_author = shared.find(|one| same(&one.url, link));
            let own = || self.own.get(&link.to_lowercase())?.as_ref();
            match by_author {
                Some(shared) => Some(Shown {
                    shared,
                    by_author: true,
                }),
                None => own().map(|shared| Shown {
                    shared,
                    by_author: false,
                }),
            }
        };
        links.filter_map(find).collect()
    }

    /// The links of someone's own message, for sharing them and taking that back.
    pub fn own(&self, message: &Id) -> Vec<Own> {
        let shared: Vec<&Shared> = self.shared.get(message).into_iter().flatten().collect();
        let links = self.seen.get(message).into_iter().flatten();
        links
            .map(|url| Own {
                shared: shared.iter().any(|one| same(&one.url, url)),
                url: url.clone(),
            })
            .collect()
    }
}

/// Before something from GitHub is shown to others: what they will see. `who` are the others,
/// such as "Everyone who can read this message".
pub fn question(preview: &Preview, who: &str) -> String {
    let shared = &preview.shared;
    let mut words = format!("{who} will see “{}” ({}).", shared.title, about(shared));
    if preview.private {
        words.push_str(" This comes from a private repository.");
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::tests::id;
    use aulora_api::github::{ItemState, Kind};

    const PULL: &str = "https://github.com/ridgeline/maps/pull/7";
    const ISSUE: &str = "https://github.com/ridgeline/maps/issues/12";

    fn shared(url: &str, title: &str) -> Shared {
        Shared {
            url: url.into(),
            title: title.into(),
            kind: Some(Kind::Pull),
            state: Some(ItemState::Merged),
        }
    }

    fn titles<'a>(cards: &'a Cards, message: &str) -> Vec<(&'a str, bool)> {
        let shown = cards.of(&id(message));
        let title = |one: Shown<'a>| (one.shared.title.as_str(), one.by_author);
        shown.into_iter().map(title).collect()
    }

    #[test]
    fn it_finds_the_links_that_the_server_finds() {
        let text = "See https://github.com/octo/app/pull/7/files#diff, \
            (https://github.com/octo/app/issues/12) and **https://github.com/octo/app/**.\n\
            Again https://github.com/Octo/App/pull/7. Not https://github.com/octo/app/tree/main \
            or https://github.com/ or http://github.com/octo/app";
        let expected = [
            "https://github.com/octo/app/pull/7",
            "https://github.com/octo/app/issues/12",
            "https://github.com/octo/app",
        ];
        assert_eq!(links(text), expected);
        assert!(links("nothing here").is_empty());
        let many: String = (1..20)
            .map(|number| format!("https://github.com/octo/app/pull/{number} "))
            .collect();
        assert_eq!(links(&many).len(), MAX_CARDS);
        assert_eq!(name(PULL).as_deref(), Some("ridgeline/maps#7"));
        assert_eq!(name("https://github.com/ridgeline"), None);
    }

    #[test]
    fn a_reader_without_an_account_sees_only_what_was_shared() {
        let mut cards = Cards::default();
        cards.see(&id("m1"), &format!("{PULL} and {ISSUE}"));
        cards.see(&id("m2"), "Lunch?");
        let asked = [id("m1")];
        assert_eq!(cards.ask(false), Some(Ask::Cards(asked.to_vec())));
        assert_eq!(cards.ask(false), None);
        let card = Card {
            message: id("m1"),
            shared: shared(PULL, "Faster maps"),
        };
        cards.cards(&asked, vec![card]);
        assert_eq!(titles(&cards, "m1"), [("Faster maps", true)]);
        // The other link stays a link. Nobody is asked what is behind it.
        assert_eq!(cards.ask(false), None);
        let own = cards.own(&id("m1"));
        let own: Vec<_> = own.iter().map(|one| (&*one.url, one.shared)).collect();
        assert_eq!(own, [(PULL, true), (ISSUE, false)]);
    }

    #[test]
    fn a_reader_with_an_account_sees_what_it_sees_and_nothing_stays_of_it() {
        let mut cards = Cards::default();
        cards.see(&id("m1"), &format!("{PULL} {ISSUE}"));
        let _ = cards.ask(true);
        cards.cards(&[id("m1")], vec![]);
        let both = vec![ISSUE.to_owned(), PULL.to_owned()];
        assert_eq!(cards.ask(true), Some(Ask::Resolve(both.clone())));
        let found = |url: &str, now| Resolved {
            url: url.into(),
            now,
        };
        // They may not see the issue, and learn no more than that.
        let pull = shared(PULL, "Faster maps");
        cards.resolved(vec![found(PULL, Some(pull)), found(ISSUE, None)]);
        assert_eq!(titles(&cards, "m1"), [("Faster maps", false)]);
        assert_eq!(cards.ask(true), None);
        // Another account sees other things.
        cards.stranger();
        assert!(cards.of(&id("m1")).is_empty());
        assert_eq!(cards.ask(false), None);
        assert_eq!(cards.ask(true), Some(Ask::Resolve(both)));
    }

    #[test]
    fn a_card_follows_its_message() {
        let mut cards = Cards::default();
        let asked = [id("m1")];
        let card = |title: &str| Card {
            message: id("m1"),
            shared: shared(PULL, title),
        };
        cards.see(&id("m1"), PULL);
        let _ = cards.ask(false);
        cards.cards(&asked, vec![card("Maps")]);
        // Drawn again, it is known.
        cards.see(&id("m1"), PULL);
        assert_eq!(cards.ask(false), None);
        cards.changed(&id("m1"));
        cards.changed(&id("elsewhere"));
        assert_eq!(cards.ask(false), Some(Ask::Cards(asked.to_vec())));
        cards.cards(&asked, vec![]);
        assert!(cards.of(&id("m1")).is_empty());
        // The link was taken out of the text while its card was on the way.
        cards.changed(&id("m1"));
        let _ = cards.ask(false);
        cards.see(&id("m1"), "never mind");
        cards.cards(&asked, vec![card("Maps")]);
        assert!(cards.of(&id("m1")).is_empty());
    }

    #[test]
    fn a_failure_waits_for_the_next_connection() {
        let mut cards = Cards::default();
        cards.see(&id("m1"), PULL);
        let ask = cards.ask(true).unwrap();
        cards.failed(ask.clone());
        assert_eq!(cards.ask(true), None);
        cards.again();
        assert_eq!(cards.ask(true), Some(ask));
    }

    #[test]
    fn it_says_what_others_will_see() {
        let mut preview = Preview {
            id: id("p1"),
            private: false,
            shared: shared(PULL, "Faster maps"),
        };
        assert_eq!(
            question(&preview, "Everyone here"),
            "Everyone here will see “Faster maps” (Pull request, merged)."
        );
        preview.private = true;
        assert!(question(&preview, "Everyone here").contains("private repository"));
    }
}
