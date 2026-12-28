//! What stands below a message with a link to GitHub, and what its author can do about it. Who
//! sees what is decided in `aulora_client_connections::card`: a title is only there if the author
//! showed it to everyone, or if this person's own account at GitHub sees it.

use aulora_account::Do;
use aulora_api::{
    Id,
    board::{GithubTarget, github_link},
    connections::Service,
    github::{Filter, Kind, Shared},
};
use aulora_client_connections::card::{about, name};
use aulora_connections::{Shown, Subject};

use super::{Act, Pane, action};
use crate::{Client, asking::Ask, chat::Hint, view::Action};

/// What a link in a message leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    /// What it is, how it stands, and whether only this person sees it.
    pub about: String,
    pub tap: Action,
}

impl Card {
    pub fn spoken(&self) -> String {
        format!("From GitHub: {}, {}", self.title, self.about)
    }
}

/// What the author of a message can do about a link in it, by its address: whether others see
/// what it is already, and the words for the menu.
pub(crate) struct Choice {
    pub url: String,
    pub is_shown: bool,
    pub words: String,
}

/// Such as "ridgeline/maps#7 · Pull request, open".
fn facts(shared: &Shared, by_author: bool) -> String {
    let place = name(&shared.url).unwrap_or_default();
    let who = if by_author {
        ""
    } else {
        " · Only you see this, with your account"
    };
    format!("{place} · {}{who}", about(shared))
}

/// Before others see what a link leads to. The words are those of the shared crate.
pub(super) fn offering(account: u64, question: String) -> Ask {
    Ask {
        title: "Show others the title?".into(),
        text: question,
        word: "Show it".into(),
        is_danger: false,
        then: action(account, Act::ShowLink),
    }
}

impl Client {
    /// What stands below this message.
    pub(crate) fn cards(&self, account: u64, message: &Id) -> Vec<Card> {
        let Some(desk) = self.sections.services.of(account) else {
            return vec![];
        };
        let shown = desk.services.linked().of(message).into_iter();
        let cards = shown.map(|one| Card {
            title: one.shared.title.clone(),
            about: facts(one.shared, one.by_author),
            tap: action(account, Act::Follow(one.shared.url.clone())),
        });
        cards.collect()
    }

    /// Another number whenever something else stands there. Its lower half is empty.
    pub(crate) fn cards_look(&self, account: u64, message: &Id) -> u64 {
        let cards = self.cards(account, message);
        if cards.is_empty() {
            return 0;
        }
        let bytes = cards.iter().flat_map(|card| {
            let title = card.title.bytes().chain([0]);
            title.chain(card.about.bytes()).chain([0])
        });
        // FNV-1a.
        let look = bytes.fold(0xcbf2_9ce4_8422_2325_u64, |look, byte| {
            (look ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        look << 32
    }

    /// What this person can do about the links in their own message.
    pub(crate) fn link_choices(&self, account: u64, message: &Id) -> Vec<Choice> {
        let desk = self.sections.services.of(account);
        let own = desk.map(|desk| desk.services.linked().own(message));
        let choices = own.unwrap_or_default().into_iter().map(|own| {
            let place = name(&own.url).unwrap_or_default();
            let words = if own.shared {
                format!("Hide the title of {place} from others")
            } else {
                format!("Show others the title of {place}")
            };
            Choice {
                url: own.url,
                is_shown: own.shared,
                words,
            }
        });
        choices.collect()
    }

    /// Messages were drawn, or have other words now.
    pub(crate) fn see_links(&mut self, account: u64, messages: Vec<(Id, String)>) -> Vec<Do> {
        let now = self.now;
        self.with_services(|desks, accounts| {
            desks.call(accounts, account, now, |services, accounts, now| {
                services.see_messages(accounts, &messages, now)
            })
        })
    }

    /// Asks first what others will see, or hides it at once.
    pub(crate) fn turn_link(
        &mut self,
        account: u64,
        message: &Id,
        url: &str,
        shows: bool,
    ) -> Vec<Do> {
        let (now, message) = (self.now, message.clone());
        self.with_services(|desks, accounts| {
            desks.call(accounts, account, now, |services, accounts, now| {
                if shows {
                    services.offer_link(accounts, message, url, now)
                } else {
                    services.hide_link(accounts, message, url.to_owned(), now)
                }
            })
        })
    }

    /// Opens what a link leads to in the app, if this person's account at GitHub is connected.
    /// Everybody else has the browser.
    pub(super) fn follow_link(&mut self, account: u64, url: &str) {
        let desk = self.sections.services.of(account);
        let is_connected = desk.is_some_and(|desk| {
            let links = desk.services.links();
            links.active(Service::Github).is_some()
        });
        let Some(link) = github_link(url).filter(|_| is_connected) else {
            self.hints.push(Hint::Open(url.to_owned()));
            return;
        };
        let repository = link.repository.to_owned();
        let subject = |kind, number| {
            Pane::Thread(Subject {
                repository: link.repository.to_owned(),
                kind,
                number,
            })
        };
        let pane = match link.target {
            GithubTarget::Issue(number) => subject(Kind::Issue, number),
            GithubTarget::Pull(number) => subject(Kind::Pull, number),
            GithubTarget::Repository => Pane::Repository(Shown {
                repository,
                kind: Kind::Pull,
                filter: Filter::Open,
            }),
        };
        self.panes.push(account, crate::Pane::Services(pane));
    }
}
