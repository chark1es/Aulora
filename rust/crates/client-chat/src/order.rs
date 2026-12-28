//! The channels in their categories, and what a move makes of them. A client
//! shows a move at once, over what it knows, until the server's own order is
//! there.
use aulora_api::{
    Id,
    access::{Category, Channel},
};

/// A category with its channels in their order. The first group has none.
pub type Group = (Option<Category>, Vec<Channel>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Move {
    /// Into a category or out of all of them, in front of another channel or to
    /// the end.
    Channel {
        channel: Id,
        category: Option<Id>,
        before: Option<Id>,
    },
    /// All categories in their new order.
    Categories(Vec<Id>),
}

/// Does nothing if the channel or its new category is gone.
pub fn apply(groups: &mut [Group], change: &Move) {
    match change {
        Move::Channel {
            channel,
            category,
            before,
        } => {
            let Some(to) = groups
                .iter()
                .position(|(own, _)| id(own) == category.as_ref())
            else {
                return;
            };
            let found = groups.iter_mut().find_map(|(_, held)| {
                let at = held.iter().position(|one| one.id == *channel)?;
                Some(held.remove(at))
            });
            let Some(mut found) = found else { return };
            found.category.clone_from(category);
            let held = &mut groups[to].1;
            let at = before
                .as_ref()
                .and_then(|before| held.iter().position(|one| one.id == *before));
            held.insert(at.unwrap_or(held.len()), found);
        }
        // Those without a category stay first, and an unknown one goes last.
        Move::Categories(order) => groups.sort_by_key(|(own, _)| {
            id(own).map(|own| {
                let at = order.iter().position(|id| id == own);
                at.unwrap_or(order.len())
            })
        }),
    }
}

fn id(category: &Option<Category>) -> Option<&Id> {
    category.as_ref().map(|category| &category.id)
}

/// One place up or down for a channel. At the end of its category it goes on in
/// the next one. `listed` says which channels the reader sees, because a step
/// past another one would look like none. `None` at either end of the list.
pub fn step_channel(
    groups: &[Group],
    channel: &Id,
    down: bool,
    listed: impl Fn(&Channel) -> bool,
) -> Option<Move> {
    let shown = |group: &Group| -> Vec<Id> {
        let held = group.1.iter();
        held.filter(|one| one.id == *channel || listed(one))
            .map(|one| one.id.clone())
            .collect()
    };
    let to = |group: &Group, before: Option<Id>| Move::Channel {
        channel: channel.clone(),
        category: id(&group.0).cloned(),
        before,
    };
    let group = groups
        .iter()
        .position(|(_, held)| held.iter().any(|one| one.id == *channel))?;
    let own = shown(&groups[group]);
    let at = own.iter().position(|one| one == channel)?;
    if down {
        if at + 1 < own.len() {
            return Some(to(&groups[group], own.get(at + 2).cloned()));
        }
        let next = groups.get(group + 1)?;
        Some(to(next, shown(next).into_iter().next()))
    } else if at > 0 {
        Some(to(&groups[group], Some(own[at - 1].clone())))
    } else {
        Some(to(&groups[group.checked_sub(1)?], None))
    }
}

/// Puts a category in front of another one, or at the end.
pub fn place_category(groups: &[Group], category: &Id, before: Option<&Id>) -> Move {
    let mut order: Vec<Id> = groups
        .iter()
        .filter_map(|(own, _)| id(own))
        .cloned()
        .collect();
    order.retain(|own| own != category);
    let at = before.and_then(|before| order.iter().position(|own| own == before));
    order.insert(at.unwrap_or(order.len()), category.clone());
    Move::Categories(order)
}

/// One place up or down for a category. `None` at either end.
pub fn step_category(groups: &[Group], category: &Id, down: bool) -> Option<Move> {
    let order: Vec<&Id> = groups.iter().filter_map(|(own, _)| id(own)).collect();
    let at = order.iter().position(|own| *own == category)?;
    if down {
        order.get(at + 1)?;
        Some(place_category(groups, category, order.get(at + 2).copied()))
    } else {
        let before = order[at.checked_sub(1)?];
        Some(place_category(groups, category, Some(before)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::access::{ChannelKind, Permissions};

    fn named(name: &str) -> Id {
        Id::new(name).unwrap()
    }

    fn channel(name: &str, category: Option<&str>) -> Channel {
        Channel {
            id: named(name),
            kind: ChannelKind::Text,
            category: category.map(named),
            name: Some(name.into()),
            topic: None,
            position: 0,
            private: false,
            archived: name.starts_with("old"),
            joined: false,
            permissions: Permissions::NONE,
            people: vec![],
        }
    }

    /// `loose: a b | trails: c oldd | huts: e`
    fn groups() -> Vec<Group> {
        let group = |category: Option<&str>, names: &[&str]| {
            let own = category.map(|name| Category {
                id: named(name),
                name: name.into(),
                position: 0,
            });
            (
                own,
                names.iter().map(|name| channel(name, category)).collect(),
            )
        };
        vec![
            group(None, &["a", "b"]),
            group(Some("trails"), &["c", "oldd"]),
            group(Some("huts"), &["e"]),
        ]
    }

    fn written(groups: &[Group]) -> String {
        let all = groups.iter().map(|(category, held)| {
            let own = category.as_ref().map_or("loose", |own| own.name.as_str());
            let held: Vec<&str> = held.iter().map(|one| one.id.as_str()).collect();
            // What it says of itself is where it stands.
            let right = groups
                .iter()
                .flat_map(|(own, held)| held.iter().map(move |one| (own, one)));
            for (own, one) in right {
                assert_eq!(one.category.as_ref(), id(own), "{}", one.id);
            }
            format!("{own}: {}", held.join(" "))
        });
        all.collect::<Vec<_>>().join(" | ")
    }

    fn after(change: Option<Move>) -> String {
        let mut groups = groups();
        if let Some(change) = change {
            apply(&mut groups, &change);
        }
        written(&groups)
    }

    #[test]
    fn a_channel_goes_before_another_one_or_to_the_end() {
        let to = |channel: &str, category: Option<&str>, before: Option<&str>| {
            after(Some(Move::Channel {
                channel: named(channel),
                category: category.map(named),
                before: before.map(named),
            }))
        };
        assert_eq!(
            to("b", None, Some("a")),
            "loose: b a | trails: c oldd | huts: e"
        );
        assert_eq!(to("a", None, None), "loose: b a | trails: c oldd | huts: e");
        assert_eq!(
            to("e", Some("trails"), Some("c")),
            "loose: a b | trails: e c oldd | huts: "
        );
        assert_eq!(
            to("a", Some("huts"), None),
            "loose: b | trails: c oldd | huts: e a"
        );
        // Somebody else was quicker.
        assert_eq!(to("a", Some("gone"), None), written(&groups()));
        assert_eq!(to("gone", Some("huts"), None), written(&groups()));
        assert_eq!(
            to("a", Some("huts"), Some("gone")),
            "loose: b | trails: c oldd | huts: e a"
        );
    }

    #[test]
    fn the_same_move_again_changes_nothing() {
        let mut groups = groups();
        let change = Move::Channel {
            channel: named("e"),
            category: None,
            before: Some(named("b")),
        };
        apply(&mut groups, &change);
        let once = written(&groups);
        apply(&mut groups, &change);
        assert_eq!(written(&groups), once);
    }

    #[test]
    fn steps_go_through_all_categories() {
        let step = |channel: &str, down| {
            after(step_channel(&groups(), &named(channel), down, |one| {
                !one.archived
            }))
        };
        let still = written(&groups());
        assert_eq!(step("a", true), "loose: b a | trails: c oldd | huts: e");
        assert_eq!(step("b", true), "loose: a | trails: b c oldd | huts: e");
        assert_eq!(step("c", false), "loose: a b c | trails: oldd | huts: e");
        // The archived one isn't in sight, so it doesn't count as a place.
        assert_eq!(step("c", true), "loose: a b | trails: oldd | huts: c e");
        assert_eq!(step("e", false), "loose: a b | trails: c oldd e | huts: ");
        assert_eq!(step("a", false), still);
        assert_eq!(step("e", true), still);
    }

    #[test]
    fn categories_change_places_and_keep_their_channels() {
        let step = |category: &str, down| after(step_category(&groups(), &named(category), down));
        let turned = "loose: a b | huts: e | trails: c oldd";
        assert_eq!(step("trails", true), turned);
        assert_eq!(step("huts", false), turned);
        assert_eq!(step("trails", false), written(&groups()));
        assert_eq!(step("huts", true), written(&groups()));
        let to_the_end = place_category(&groups(), &named("trails"), None);
        assert_eq!(after(Some(to_the_end)), turned);
        // One that was made meanwhile goes last.
        assert_eq!(after(Some(Move::Categories(vec![named("huts")]))), turned);
    }
}
