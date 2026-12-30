//! Names of the bots and webhooks that write messages. The directory of people knows
//! no webhook, and no bot that was deleted.
use crate::ById;
use aulora_api::{Id, bots::Author, people::MAX_LOOKUP};
use std::collections::BTreeSet;

/// Who writes and isn't a person. Show it beside the name: anyone who may make a
/// webhook can give it the name of a member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// `bots.names` has their names.
    Bot,
    /// `webhooks.names` has them.
    Webhook,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bot => "Bot",
            Self::Webhook => "Webhook",
        }
    }

    fn deleted(self) -> &'static str {
        match self {
            Self::Bot => "Deleted bot",
            Self::Webhook => "Deleted webhook",
        }
    }
}

/// `None` for a person.
pub fn kind(user: &Id) -> Option<Kind> {
    // As in 1.x, whose messages keep their authors.
    if user.as_str().starts_with("bot_") {
        Some(Kind::Bot)
    } else if user.as_str().starts_with("webhook_") {
        Some(Kind::Webhook)
    } else {
        None
    }
}

/// Belongs to one account on one server. Make a new one for another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Authors {
    names: ById<String>,
    /// Nobody has asked about these yet.
    wanted: BTreeSet<Id>,
    /// The question about these is on its way.
    asked: BTreeSet<Id>,
    /// The server doesn't know them either.
    unknown: BTreeSet<Id>,
}

impl Authors {
    /// Call it for every author whom the directory of people doesn't know. Webhooks are
    /// never in it. True if there is something new to ask.
    pub fn want(&mut self, user: &Id) -> bool {
        kind(user).is_some()
            && !self.names.contains_key(user)
            && !self.asked.contains(user)
            && !self.unknown.contains(user)
            && self.wanted.insert(user.clone())
    }

    /// Whom to ask about now, in one query for each kind. Give every answer to
    /// [`answered`](Self::answered), and ask this again then: there can be more of them.
    pub fn due(&mut self) -> Vec<(Kind, Vec<Id>)> {
        let mut due = vec![];
        for of in [Kind::Bot, Kind::Webhook] {
            let own = |user: &&Id| kind(user) == Some(of);
            if self.asked.iter().any(|user| own(&user)) {
                continue;
            }
            let some = self.wanted.iter().filter(own).take(MAX_LOOKUP);
            let some: Vec<Id> = some.cloned().collect();
            if some.is_empty() {
                continue;
            }
            for user in &some {
                self.wanted.remove(user);
            }
            self.asked.extend(some.iter().cloned());
            due.push((of, some));
        }
        due
    }

    /// `None` if there was no answer. Wait a while before the next question then.
    pub fn answered(&mut self, of: Kind, found: Option<Vec<Author>>) {
        let (own, others) = std::mem::take(&mut self.asked)
            .into_iter()
            .partition::<BTreeSet<Id>, _>(|user| kind(user) == Some(of));
        self.asked = others;
        let Some(found) = found else {
            self.wanted.extend(own);
            return;
        };
        for author in found {
            self.unknown.remove(&author.user);
            self.wanted.remove(&author.user);
            self.names.insert(author.user, author.name);
        }
        let missing = own
            .into_iter()
            .filter(|user| !self.names.contains_key(user));
        self.unknown.extend(missing);
    }

    /// After a break, because no stream says when one of them is renamed. The old names
    /// stay until the answer is here.
    pub fn refresh(&mut self) {
        let unknown = std::mem::take(&mut self.unknown);
        let known = self.names.keys().cloned();
        let all: Vec<Id> = known.chain(unknown).collect();
        let asked = &self.asked;
        self.wanted
            .extend(all.into_iter().filter(|user| !asked.contains(user)));
    }

    /// What to call it, or `None` until that is known.
    pub fn name(&self, user: &Id) -> Option<&str> {
        let name = self.names.get(user).map(String::as_str);
        name.or_else(|| {
            let unknown = self.unknown.contains(user);
            kind(user).filter(|_| unknown).map(Kind::deleted)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }
    fn author(user: &str, name: &str) -> Author {
        Author {
            user: id(user),
            name: name.into(),
        }
    }

    #[test]
    fn only_bots_and_webhooks_are_asked_about() {
        let mut authors = Authors::default();
        assert!(!authors.want(&id("mira")));
        assert!(!authors.want(&id("k57botany")));
        assert!(authors.due().is_empty());
        assert!(authors.want(&id("webhook_a")));
        assert!(!authors.want(&id("webhook_a")), "once is enough");
        assert!(authors.want(&id("bot_a")));
        let both = [
            (Kind::Bot, vec![id("bot_a")]),
            (Kind::Webhook, vec![id("webhook_a")]),
        ];
        assert_eq!(authors.due(), both);
        assert!(authors.due().is_empty(), "both are on their way");
    }

    #[test]
    fn an_answer_names_them_and_says_who_is_gone() {
        let mut authors = Authors::default();
        for user in ["webhook_a", "webhook_gone"] {
            authors.want(&id(user));
        }
        authors.due();
        // It was made after the question had left.
        assert!(authors.want(&id("webhook_new")));
        assert!(authors.due().is_empty());
        assert_eq!(authors.name(&id("webhook_a")), None);
        let first = vec![author("webhook_a", "Trail reports")];
        authors.answered(Kind::Webhook, Some(first));
        assert_eq!(authors.name(&id("webhook_a")), Some("Trail reports"));
        assert_eq!(authors.name(&id("webhook_gone")), Some("Deleted webhook"));
        assert_eq!(authors.name(&id("webhook_new")), None);
        assert!(
            !authors.want(&id("webhook_gone")),
            "it isn't asked for ever"
        );
        assert_eq!(authors.due(), [(Kind::Webhook, vec![id("webhook_new")])]);
    }

    #[test]
    fn without_an_answer_it_is_asked_again() {
        let mut authors = Authors::default();
        authors.want(&id("bot_a"));
        authors.want(&id("webhook_a"));
        authors.due();
        authors.answered(Kind::Bot, None);
        assert_eq!(authors.name(&id("bot_a")), None);
        let bot = [(Kind::Bot, vec![id("bot_a")])];
        assert_eq!(authors.due(), bot, "the other one is still away");
    }

    #[test]
    fn a_new_name_comes_after_a_break() {
        let mut authors = Authors::default();
        authors.want(&id("webhook_a"));
        authors.due();
        authors.answered(Kind::Webhook, Some(vec![author("webhook_a", "Old")]));
        assert!(authors.due().is_empty());
        authors.refresh();
        assert_eq!(authors.name(&id("webhook_a")), Some("Old"));
        assert_eq!(authors.due(), [(Kind::Webhook, vec![id("webhook_a")])]);
        authors.answered(Kind::Webhook, Some(vec![author("webhook_a", "New")]));
        assert_eq!(authors.name(&id("webhook_a")), Some("New"));
    }

    /// More than one question can ask about. Nobody is gone before somebody has asked about them.
    #[test]
    fn many_are_asked_about_in_groups() {
        let mut authors = Authors::default();
        let all: Vec<Id> = (0..=MAX_LOOKUP)
            .map(|n| id(&format!("webhook_{n:04}")))
            .collect();
        for user in &all {
            authors.want(user);
        }
        let first = (Kind::Webhook, all[..MAX_LOOKUP].to_vec());
        assert_eq!(authors.due(), [first]);
        let last = all.last().unwrap();
        authors.answered(Kind::Webhook, Some(vec![author("webhook_0000", "First")]));
        assert_eq!(authors.name(&all[1]), Some("Deleted webhook"));
        assert_eq!(authors.name(last), None);
        assert_eq!(authors.due(), [(Kind::Webhook, vec![last.clone()])]);
        authors.answered(Kind::Webhook, Some(vec![author(last.as_str(), "Old one")]));
        assert_eq!(authors.name(last), Some("Old one"));
        assert!(authors.due().is_empty());
    }
}
