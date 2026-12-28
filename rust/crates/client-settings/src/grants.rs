//! Rights that two people can change at the same time.

use aulora_api::{
    Id,
    access::{Override, Permission, Permissions, Target},
};

/// The people who are kept out of a channel by name, whatever their roles allow.
pub fn kept_out(overrides: &[Override]) -> Vec<Id> {
    let out = overrides
        .iter()
        .filter(|one| one.deny.contains(Permission::ViewChannel));
    let people = out.filter_map(|one| match &one.target {
        Target::Member(user) => Some(user.clone()),
        Target::Role(_) => None,
    });
    people.collect()
}

/// What an override allows and refuses. Everything else is as elsewhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Grants {
    pub allow: Permissions,
    pub deny: Permissions,
}

impl Grants {
    /// For a role or a bot, which refuse nothing.
    pub fn only(allow: Permissions) -> Self {
        Self {
            allow,
            deny: Permissions::NONE,
        }
    }

    pub fn of(overrides: &[Override], target: &Target) -> Self {
        let own = overrides.iter().find(|one| one.target == *target);
        own.map_or_else(Self::default, |one| Self {
            allow: one.allow,
            deny: one.deny,
        })
    }

    pub fn text(self) -> String {
        if self == Self::default() {
            return String::new();
        }
        format!("{} {}", self.allow.bits(), self.deny.bits())
    }

    /// An empty text changes nothing.
    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() {
            return Some(Self::default());
        }
        let (allow, deny) = text.split_once(' ')?;
        Some(Self {
            allow: parse_rights(allow)?,
            deny: parse_rights(deny)?,
        })
    }

    /// What is there `now`, with everything that this person changed from `before` to `self`.
    pub fn onto(self, before: Self, now: Self) -> Self {
        let differ = |a: Permissions, b: Permissions| a.without(b).with(b.without(a));
        let changed = differ(before.allow, self.allow).with(differ(before.deny, self.deny));
        let one = |own: Permissions, now: Permissions| now.without(changed).with(own.both(changed));
        Self {
            allow: one(self.allow, now.allow),
            deny: one(self.deny, now.deny),
        }
    }
}

pub fn parse_rights(text: &str) -> Option<Permissions> {
    text.parse().ok().map(Permissions::from_bits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::access::Permission as P;

    #[test]
    fn two_people_can_change_different_rights() {
        let of = |list: &[P]| Grants::only(Permissions::of(list));
        let before = of(&[P::Speak, P::Stream]);
        let mine = of(&[P::Speak, P::Connect]);
        let now = of(&[P::Speak, P::Stream, P::UseVideo]);
        assert_eq!(
            mine.onto(before, now),
            of(&[P::Speak, P::Connect, P::UseVideo])
        );
        // One right can't be allowed and refused at once.
        let refused = Grants {
            allow: Permissions::NONE,
            deny: Permissions::of(&[P::Speak]),
        };
        let merged = refused.onto(of(&[P::Speak]), of(&[P::Speak]));
        assert_eq!(merged, refused);
        assert_eq!(Grants::parse(&merged.text()), Some(merged));
        assert_eq!(Grants::parse("1"), None);
    }
}
