//! Whom and what a message can name. One rule for every client, so that the same names are
//! offered, sent and shown everywhere. What counts as a name in a text is in
//! `aulora_client_chat::mentions`, and the server decides whom it reaches.

use aulora_account::Lists;
use aulora_api::{Id, access::EVERYONE, chat::Mentions};
use aulora_client_chat::Names;

fn own((id, name): (&Id, &str)) -> (Id, String) {
    (id.clone(), name.to_owned())
}

/// What someone can name in a channel, under the names that it has now:
///
/// - people out of `readers`, as far as their names are here. Without `readers`, everyone
///   whose name is here: only for sending, where the server leaves out who can't see it
/// - roles that may be mentioned, except for the one that everybody has
/// - channels and categories that this person can see. A conversation has no name
/// - all of them at once, if `everyone` says that this person may
pub fn nameable(lists: &Lists, readers: Option<&[Id]>, everyone: bool) -> Names {
    let people = lists.people();
    let people = people.filter(|(id, _)| readers.is_none_or(|readers| readers.contains(id)));
    let roles = lists.roles().iter();
    let roles = roles.filter(|role| role.mentionable && role.id.as_str() != EVERYONE);
    let channels = lists.channels();
    let channels = channels.filter_map(|one| Some((&one.id, one.name.as_deref()?)));
    let categories = lists.categories().iter();
    Names {
        people: people.map(own).collect(),
        roles: roles.map(|one| own((&one.id, one.name.as_str()))).collect(),
        channels: channels.map(own).collect(),
        categories: categories
            .map(|one| own((&one.id, one.name.as_str())))
            .collect(),
        everyone,
        here: everyone,
    }
}

/// What a message that is here names, for showing it. A role that may no longer be mentioned
/// still stands out in an older message.
pub fn named(lists: &Lists, mentions: &Mentions) -> Names {
    let mut names = nameable(lists, Some(&mentions.users), false);
    let channels = &mut names.channels;
    channels.retain(|(id, _)| mentions.channels.contains(id));
    let categories = &mut names.categories;
    categories.retain(|(id, _)| mentions.categories.contains(id));
    let roles = lists.roles().iter();
    let roles = roles.filter(|role| mentions.roles.contains(&role.id));
    Names {
        roles: roles.map(|one| own((&one.id, one.name.as_str()))).collect(),
        everyone: mentions.everyone,
        here: mentions.here,
        ..names
    }
}

/// Everything that can stand after this mark, with what it is, in words for a list and for a
/// screen reader. Give the names to `aulora_client_chat::mentions::suggest`.
pub fn choices(names: &Names, mark: char) -> Vec<(&str, &'static str)> {
    fn of<'a>(
        list: &'a [(Id, String)],
        kind: &'static str,
    ) -> impl Iterator<Item = (&'a str, &'static str)> {
        list.iter().map(move |(_, name)| (name.as_str(), kind))
    }
    if mark == '#' {
        let channels = of(&names.channels, "channel");
        return channels.chain(of(&names.categories, "category")).collect();
    }
    let people = of(&names.people, "person");
    let mut all: Vec<_> = people.chain(of(&names.roles, "role")).collect();
    if names.everyone {
        all.push(("everyone", "all who can read this"));
    }
    if names.here {
        all.push(("here", "all who are online"));
    }
    all
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn lists() -> Lists {
        let role = |id: &str, name: &str, mentionable: bool| {
            json!({"id": id, "name": name, "color": null, "position": 1, "permissions": "0",
                "hoisted": false, "mentionable": mentionable})
        };
        let channel = |id: &str, name: Option<&str>| {
            json!({"id": id, "kind": "text", "category": null, "name": name, "topic": null,
                "position": 0, "private": false, "archived": false, "joined": true,
                "permissions": "0", "people": []})
        };
        let mut workspace = json!({
            "workspace": {"id": "w", "name": "Ridgeline", "description": "", "iconSeed": "s",
                "logo": null, "owners": [], "inviteOnly": true, "voiceEnabled": true,
                "videoEnabled": true, "screenShareEnabled": true, "maxCallParticipants": 10,
                "addons": []},
            "categories": [{"id": "k1", "name": "Trips", "position": 0}],
            "access": {"me": {"user": "mira", "owner": false, "nickname": null, "roles": [],
                "timeoutUntil": null, "permissions": "0", "sections": []},
                "channels": [channel("c1", Some("general"))], "more": false},
        });
        workspace["roles"] = json!([
            role(EVERYONE, "everyone", true),
            role("r1", "Guides", true),
            role("r2", "Owners", false),
        ]);
        let mut lists = Lists::new(Id::new("mira").unwrap());
        lists.snapshot("workspace", &workspace);
        let person = |id: &str, name: &str| {
            let person = json!({"user": id, "name": name, "avatar": null, "member": null,
                "presence": {"user": id, "status": "online", "text": null, "version": 1}});
            serde_json::from_value(person).unwrap()
        };
        lists.found(
            &[],
            vec![person("theo", "Theo Park"), person("nina", "Nina Finch")],
        );
        lists
    }

    #[test]
    fn only_who_can_read_it_and_what_may_be_mentioned_is_offered() {
        let lists = lists();
        let theo = [Id::new("theo").unwrap()];
        let names = nameable(&lists, Some(&theo), true);
        let people = [
            ("Theo Park", "person"),
            ("Guides", "role"),
            ("everyone", "all who can read this"),
            ("here", "all who are online"),
        ];
        assert_eq!(choices(&names, '@'), people);
        let places = [("general", "channel"), ("Trips", "category")];
        assert_eq!(choices(&names, '#'), places);
        // Before anyone knows who can read it, nobody is offered.
        assert!(nameable(&lists, Some(&[]), false).people.is_empty());
        assert_eq!(nameable(&lists, None, false).people.len(), 2);
    }

    #[test]
    fn a_message_shows_only_what_it_names() {
        let mentions = Mentions {
            users: vec![Id::new("nina").unwrap()],
            roles: vec![Id::new("r2").unwrap()],
            here: true,
            ..Mentions::default()
        };
        let names = named(&lists(), &mentions);
        let all = [
            ("Nina Finch", "person"),
            ("Owners", "role"),
            ("here", "all who are online"),
        ];
        assert_eq!(choices(&names, '@'), all);
        assert!(choices(&names, '#').is_empty());
    }
}
