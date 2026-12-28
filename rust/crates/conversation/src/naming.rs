//! Whom and what a message can name, from what the app knows of the workspace.
//! `aulora_client_chat::mentions` has the rules for the text itself.

use aulora_account::Lists;
use aulora_api::{
    Id,
    access::{EVERYONE, Role},
    chat::Mentions,
};
use aulora_client_chat::Names;

fn people<'a>(lists: &Lists, people: impl Iterator<Item = &'a Id>) -> Vec<(Id, String)> {
    let named = people.filter_map(|id| Some((id.clone(), lists.name_of(id)?.to_owned())));
    named.collect()
}

fn roles(lists: &Lists, keep: impl Fn(&Role) -> bool) -> Vec<(Id, String)> {
    let roles = lists.roles().iter().filter(|role| keep(role));
    roles
        .map(|role| (role.id.clone(), role.name.clone()))
        .collect()
}

/// Whom and what someone can name where these people read, for [`Conversation::send`] and for
/// `aulora_client_chat::mentions::offers`. `everyone` is what
/// `Rights::mention_everyone` says. Ask for the readers' names first, with
/// `Accounts::ask_names`.
///
/// While the readers aren't known, offer nobody. To send, pass `None`: that is everyone whose
/// name is here, and the server leaves out who can't read the message.
///
/// [`Conversation::send`]: crate::Conversation::send
pub fn nameable(lists: &Lists, readers: Option<&[Id]>, everyone: bool) -> Names {
    let channels = lists.channels();
    let categories = lists.categories().iter();
    Names {
        people: match readers {
            Some(readers) => people(lists, readers.iter()),
            None => people(lists, lists.people().map(|(id, _)| id)),
        },
        roles: roles(lists, |role| {
            role.mentionable && role.id.as_str() != EVERYONE
        }),
        // Conversations have no name of their own.
        channels: channels
            .filter_map(|channel| Some((channel.id.clone(), channel.name.clone()?)))
            .collect(),
        categories: categories
            .map(|category| (category.id.clone(), category.name.clone()))
            .collect(),
        everyone,
        here: everyone,
    }
}

/// What the names in a message stand for, under the names that they have now. It is quick
/// enough for every message that is drawn.
pub fn named(lists: &Lists, mentions: &Mentions) -> Names {
    let channels = mentions.channels.iter();
    let categories = lists.categories().iter();
    let categories = categories.filter(|category| mentions.categories.contains(&category.id));
    Names {
        people: people(lists, mentions.users.iter()),
        // Also one that nobody may mention any more.
        roles: roles(lists, |role| mentions.roles.contains(&role.id)),
        channels: channels
            .filter_map(|id| Some((id.clone(), lists.channel(id)?.name.clone()?)))
            .collect(),
        categories: categories
            .map(|category| (category.id.clone(), category.name.clone()))
            .collect(),
        everyone: mentions.everyone,
        here: mentions.here,
    }
}

#[cfg(test)]
mod tests {
    use aulora_account::fixtures;
    use aulora_client_chat::mentions::{Token, offers};
    use serde_json::json;

    use super::*;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    fn lists() -> Lists {
        let role = |id: &str, name: &str, mentionable: bool| {
            json!({"id": id, "name": name, "color": null, "position": 1, "permissions": "0",
                "hoisted": false, "mentionable": mentionable})
        };
        let mut workspace = fixtures::workspace(
            &[json!({"id": "k1", "name": "Trips", "position": 0})],
            &[fixtures::channel("general", "text", 0)],
        );
        workspace["roles"] = json!([
            role(EVERYONE, "everyone", true),
            role("r1", "Guides", true),
            role("r2", "Owners", false),
        ]);
        let mut lists = Lists::new(id("mira"));
        lists.snapshot("workspace", &workspace);
        let person = |user: &str, name: &str| {
            serde_json::from_value(fixtures::person(user, name, None)).unwrap()
        };
        lists.found(
            &[],
            vec![person("theo", "Theo Park"), person("nina", "Nina Finch")],
        );
        lists
    }

    /// Everything that can stand after this mark.
    fn all(names: &Names, mark: char) -> Vec<String> {
        let token = Token {
            mark,
            start: 0,
            query: String::new(),
        };
        let all = offers(names, &token).into_iter();
        all.map(|one| format!("{}, {}", one.name, one.kind))
            .collect()
    }

    #[test]
    fn only_who_can_read_it_and_what_may_be_mentioned_is_offered() {
        let lists = lists();
        let names = nameable(&lists, Some(&[id("theo")]), true);
        let people = [
            "everyone, all who can read this",
            "Guides, role",
            "here, all who are online",
            "Theo Park, person",
        ];
        assert_eq!(all(&names, '@'), people);
        assert_eq!(all(&names, '#'), ["general, channel", "Trips, category"]);
        // Before anyone knows who can read it, nobody is offered.
        assert!(nameable(&lists, Some(&[]), false).people.is_empty());
        assert_eq!(nameable(&lists, None, false).people.len(), 2);
    }

    #[test]
    fn a_message_shows_only_what_it_names() {
        let mentions = Mentions {
            users: vec![id("nina")],
            roles: vec![id("r2")],
            here: true,
            ..Mentions::default()
        };
        let names = named(&lists(), &mentions);
        let named = [
            "here, all who are online",
            "Nina Finch, person",
            "Owners, role",
        ];
        assert_eq!(all(&names, '@'), named);
        assert!(all(&names, '#').is_empty());
    }
}
