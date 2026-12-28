//! Who is in a channel, in the groups that the server makes of the whole workspace:
//! people who are there under their highest role that is shown separately, then the
//! others who are there, then those who aren't. For a channel that not everybody
//! sees, a client does the same with `access.readers`.
use aulora_api::{Id, access::Role, people::Section};
use std::cmp::Reverse;

/// Someone as the groups need them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Present {
    pub user: Id,
    /// As it is shown.
    pub name: String,
    /// Anything but offline.
    pub there: bool,
    pub roles: Vec<Id>,
}

/// The groups that have someone in them, in the order to show them, each by name.
pub fn groups(mut people: Vec<Present>, roles: &[Role]) -> Vec<(Section, Vec<Id>)> {
    people.sort_by_cached_key(|one| (one.name.to_lowercase(), one.user.clone()));
    let mut separate: Vec<&Role> = roles.iter().filter(|role| role.hoisted).collect();
    separate.sort_by_key(|role| (Reverse(role.position), role.id.clone()));
    let section = |one: &Present| {
        if !one.there {
            return Section::Offline;
        }
        let highest = separate.iter().find(|role| one.roles.contains(&role.id));
        highest.map_or(Section::Online, |role| Section::Role(role.id.clone()))
    };
    let order = separate.iter().map(|role| Section::Role(role.id.clone()));
    let mut found: Vec<(Section, Vec<Id>)> = order
        .chain([Section::Online, Section::Offline])
        .map(|section| (section, vec![]))
        .collect();
    for one in people {
        let own = section(&one);
        if let Some((_, group)) = found.iter_mut().find(|(section, _)| *section == own) {
            group.push(one.user);
        }
    }
    found.retain(|(_, group)| !group.is_empty());
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::access::Permissions;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }
    fn role(name: &str, position: i32, hoisted: bool) -> Role {
        Role {
            id: id(name),
            name: name.into(),
            color: None,
            position,
            permissions: Permissions::of(&[]),
            hoisted,
            mentionable: false,
        }
    }
    fn one(user: &str, name: &str, there: bool, roles: &[&str]) -> Present {
        Present {
            user: id(user),
            name: name.into(),
            there,
            roles: roles.iter().map(|role| id(role)).collect(),
        }
    }

    #[test]
    fn everyone_is_in_one_group_under_their_highest_separate_role() {
        // Not in their order, as an event can bring them.
        let roles = [
            role("crew", 2, true),
            role("everyone", 0, false),
            role("lead", 5, true),
            role("quiet", 9, false),
        ];
        let people = vec![
            one("u1", "theo", true, &["crew"]),
            one("u2", "Mira", true, &["crew", "lead", "quiet"]),
            one("u3", "Nina", true, &["quiet"]),
            one("u4", "Eli", false, &["lead"]),
            one("u5", "Ada", true, &["crew"]),
        ];
        let found = groups(people, &roles);
        assert_eq!(
            found,
            [
                (Section::Role(id("lead")), vec![id("u2")]),
                (Section::Role(id("crew")), vec![id("u5"), id("u1")]),
                (Section::Online, vec![id("u3")]),
                (Section::Offline, vec![id("u4")]),
            ]
        );
        assert!(groups(vec![], &roles).is_empty());
    }
}
