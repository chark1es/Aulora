//! The rules themselves, without a database. They are those of
//! `packages/core/src/permissions.ts`.
use aulora_api::{
    Id,
    access::{Decision, EVERYONE, Override, Permission, Permissions, Scope, Source, Target},
};
use std::collections::HashSet;

/// What someone in a timeout may still do.
const READS: Permissions = Permissions::of(&[
    Permission::ViewChannel,
    Permission::ReadHistory,
    Permission::ViewKanban,
    Permission::ViewNotes,
    Permission::ViewTranscripts,
    Permission::ViewScheduledCalls,
    Permission::ViewAuditLog,
]);
/// What an archived channel no longer takes.
const POSTS: Permissions = Permissions::of(&[
    Permission::SendMessages,
    Permission::SendInThreads,
    Permission::CreateThreads,
    Permission::AttachFiles,
    Permission::AddReactions,
    Permission::MentionEveryone,
    Permission::Connect,
    Permission::Speak,
    Permission::Stream,
    Permission::UseVideo,
]);

pub(super) fn reads(permission: Permission) -> bool {
    READS.contains(permission)
}
pub(super) fn posts(permission: Permission) -> bool {
    POSTS.contains(permission)
}

#[derive(Clone, Debug)]
pub(super) struct Held {
    pub id: Id,
    pub position: i32,
    pub permissions: Permissions,
}

#[derive(Clone, Debug)]
pub(super) struct Bot {
    pub grants: Permissions,
    /// `None` is every channel that the grants reach.
    pub channels: Option<HashSet<Id>>,
}

/// Everything about an account that decides its rights.
#[derive(Clone, Debug)]
pub(super) struct Person {
    pub user: Id,
    pub member: bool,
    pub owner: bool,
    /// A ban that applies now.
    pub banned: bool,
    pub timeout_until: Option<i64>,
    pub bot: Option<Bot>,
    /// Highest first, with the everyone role. Empty for a bot.
    pub roles: Vec<Held>,
}

impl Person {
    /// A ban removes the member. Should both exist, the ban wins.
    pub fn active(&self) -> bool {
        self.member && !self.banned
    }

    pub fn timed_out(&self, now: i64) -> bool {
        self.timeout_until.is_some_and(|until| until > now)
    }

    /// Owners stand above every role. Without a role one stands at 0.
    pub fn rank(&self) -> i64 {
        if self.owner {
            return i64::MAX;
        }
        self.roles
            .iter()
            .map(|role| i64::from(role.position))
            .max()
            .unwrap_or(0)
    }

    /// Whether this person may act on the other. Nobody moderates an owner, an
    /// equal or themselves.
    pub fn outranks(&self, other: &Self) -> bool {
        self.user != other.user && !other.owner && (self.owner || self.rank() > other.rank())
    }
}

/// The overrides of one category or channel.
pub(super) struct Layer<'a> {
    pub scope: Scope,
    pub overrides: &'a [Override],
}

fn applies(person: &Person, target: &Target) -> bool {
    match target {
        Target::Role(id) => person.roles.iter().any(|role| role.id == *id),
        Target::Member(id) => person.user == *id,
    }
}

/// Everyone first, then the held roles. Then each layer in turn: role denials,
/// role grants, own denials, own grants. Owners and administrators skip the
/// layers, except for grants that must be explicit. A bot is cut down to its
/// own grants at the end. Reports every bit that changes and what changed it.
fn walk(
    person: &Person,
    layers: &[Layer],
    channel: Option<&Id>,
    note: &mut dyn FnMut(Permissions, Source),
) -> Permissions {
    if !person.member {
        note(Permissions::KNOWN, Source::NotMember);
        return Permissions::NONE;
    }
    let mut held = Permissions::NONE;
    if let Some(bot) = &person.bot {
        held = bot.grants;
        note(held, Source::Bot);
    }
    for role in &person.roles {
        note(
            role.permissions.without(held),
            Source::Role {
                role: role.id.clone(),
            },
        );
        held = held.with(role.permissions);
    }
    let everything = if person.owner {
        Some(Source::Owner)
    } else if held.contains(Permission::Administrator) {
        let role = person
            .roles
            .iter()
            .find(|role| role.permissions.contains(Permission::Administrator));
        Some(role.map_or(Source::Bot, |role| Source::Administrator {
            role: role.id.clone(),
        }))
    } else {
        None
    };
    for layer in layers {
        for (members, deny) in [(false, true), (false, false), (true, true), (true, false)] {
            for entry in layer.overrides {
                if matches!(entry.target, Target::Member(_)) != members
                    || !applies(person, &entry.target)
                {
                    continue;
                }
                let changed = if deny {
                    held.both(entry.deny)
                } else {
                    entry.allow.without(held)
                };
                if changed.is_empty() {
                    continue;
                }
                held = if deny {
                    held.without(changed)
                } else {
                    held.with(changed)
                };
                note(
                    changed,
                    Source::Override {
                        scope: layer.scope.clone(),
                        target: entry.target.clone(),
                    },
                );
            }
        }
    }
    if let Some(source) = everything {
        note(Permissions::ALL.without(held), source);
        held = held.with(Permissions::ALL);
    }
    if let Some(bot) = &person.bot {
        let elsewhere =
            channel.is_some_and(|id| bot.channels.as_ref().is_some_and(|only| !only.contains(id)));
        let kept = if elsewhere {
            Permissions::NONE
        } else {
            bot.grants
        };
        note(held.without(kept), Source::Bot);
        held = held.both(kept);
    }
    held
}

pub(super) fn resolve(person: &Person, layers: &[Layer], channel: Option<&Id>) -> Permissions {
    walk(person, layers, channel, &mut |_, _| {})
}

/// The same walk, with what had the last word on each permission.
pub(super) fn explain(
    person: &Person,
    layers: &[Layer],
    channel: Option<&Id>,
) -> (Permissions, Vec<Decision>) {
    let mut by = vec![Source::Nobody; Permission::ALL.len()];
    let held = walk(person, layers, channel, &mut |bits, source| {
        for permission in Permission::ALL {
            if bits.contains(*permission) {
                by[*permission as usize] = source.clone();
            }
        }
    });
    let decisions = Permission::ALL
        .iter()
        .map(|permission| {
            let allowed = held.has(*permission);
            // Allowed without its own bit means through `Administrator`.
            let decider = if allowed && !held.contains(*permission) {
                Permission::Administrator
            } else {
                *permission
            };
            Decision {
                permission: *permission,
                allowed,
                by: by[decider as usize].clone(),
            }
        })
        .collect();
    (held, decisions)
}

pub(super) fn is_everyone(role: &Id) -> bool {
    role.as_str() == EVERYONE
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng, rngs::StdRng};

    /// The rules of 1.x, written again from `resolvePermissions` as plainly as
    /// possible: maps and masks, no tracking of what decided.
    fn model(person: &Person, layers: &[Layer], channel: &Id) -> u64 {
        const ADMINISTRATOR: u64 = 1 << 22;
        const ALL: u64 = (1 << 50) - 1;
        const EXPLICIT: u64 = 1 << 50;
        let apply = |mut bits: u64| {
            for layer in layers {
                let of = |members: bool| {
                    layer.overrides.iter().filter(move |o| match &o.target {
                        Target::Role(id) => {
                            !members && person.roles.iter().any(|role| role.id == *id)
                        }
                        Target::Member(id) => members && *id == person.user,
                    })
                };
                for members in [false, true] {
                    bits &= !of(members).fold(0, |all, o| all | o.deny.bits());
                    bits |= of(members).fold(0, |all, o| all | o.allow.bits());
                }
            }
            bits
        };
        if !person.member {
            return 0;
        }
        let base = match &person.bot {
            Some(bot) => bot.grants.bits(),
            None => person
                .roles
                .iter()
                .fold(0, |all, role| all | role.permissions.bits()),
        };
        let mut bits = apply(base);
        if person.owner || base & ADMINISTRATOR != 0 {
            bits = ALL | (bits & !ALL);
        }
        if let Some(bot) = &person.bot {
            if bot.channels.as_ref().is_some_and(|c| !c.contains(channel)) {
                return 0;
            }
            bits &= bot.grants.bits();
        }
        // The new grant of 2.0 is the only bit that 1.x didn't know.
        bits & (ALL | EXPLICIT)
    }

    fn id(name: impl Into<String>) -> Id {
        Id::new(name).unwrap()
    }

    fn mask(rng: &mut StdRng) -> Permissions {
        // Sparse, so that administrators stay rare and bits often collide.
        let bits = rng.random::<u64>() & rng.random::<u64>() & Permissions::KNOWN.bits();
        let keep = if rng.random_ratio(1, 8) {
            u64::MAX
        } else {
            !(1 << 22)
        };
        Permissions::from_bits(bits & keep)
    }

    fn overrides(rng: &mut StdRng) -> Vec<Override> {
        let mut list = Vec::new();
        for i in 0..5 {
            let role = match i {
                0 => id(EVERYONE),
                n => id(format!("r{n}")),
            };
            for target in [Target::Role(role), Target::Member(id(format!("u{i}")))] {
                if rng.random_ratio(1, 2) {
                    let allow = mask(rng);
                    let deny = mask(rng).without(allow);
                    list.push(Override {
                        target,
                        allow,
                        deny,
                    });
                }
            }
        }
        list
    }

    fn person(rng: &mut StdRng) -> Person {
        let bot = rng.random_ratio(1, 6).then(|| Bot {
            grants: mask(rng),
            channels: rng
                .random_ratio(1, 2)
                .then(|| HashSet::from([id(format!("c{}", rng.random_range(0..2)))])),
        });
        let mut roles = Vec::new();
        if bot.is_none() {
            for n in (0..5).rev() {
                if n == 0 || rng.random_ratio(1, 3) {
                    roles.push(Held {
                        id: if n == 0 {
                            id(EVERYONE)
                        } else {
                            id(format!("r{n}"))
                        },
                        position: n,
                        permissions: mask(rng),
                    });
                }
            }
        }
        Person {
            user: id(format!("u{}", rng.random_range(0..5))),
            member: rng.random_ratio(9, 10),
            owner: bot.is_none() && rng.random_ratio(1, 10),
            banned: false,
            timeout_until: None,
            bot,
            roles,
        }
    }

    #[test]
    fn every_random_case_matches_the_model_and_its_explanation() {
        for seed in 0..20_000 {
            let mut rng = StdRng::seed_from_u64(seed);
            let person = person(&mut rng);
            let (category, own) = (overrides(&mut rng), overrides(&mut rng));
            let channel = id("c1");
            let layers = [
                Layer {
                    scope: Scope::Category(id("k1")),
                    overrides: &category,
                },
                Layer {
                    scope: Scope::Channel(channel.clone()),
                    overrides: &own,
                },
            ];
            for layers in [&layers[..0], &layers[..1], &layers[1..], &layers[..]] {
                let held = resolve(&person, layers, Some(&channel));
                assert_eq!(held.bits(), model(&person, layers, &channel), "seed {seed}");
                let (same, decisions) = explain(&person, layers, Some(&channel));
                assert_eq!(same, held);
                for decision in decisions {
                    let Decision {
                        permission,
                        allowed,
                        by,
                    } = decision;
                    assert_eq!(allowed, held.has(permission), "seed {seed}");
                    // Nothing is allowed without someone who allowed it, and what
                    // is named really speaks about this permission.
                    match by {
                        Source::Nobody | Source::NotMember => assert!(!allowed, "seed {seed}"),
                        Source::Owner => assert!(person.owner && allowed),
                        Source::Administrator { .. } => assert!(allowed),
                        Source::Bot => assert!(person.bot.is_some()),
                        Source::Role { role } => {
                            let role = person.roles.iter().find(|held| held.id == role).unwrap();
                            assert!(allowed && role.permissions.has(permission));
                        }
                        Source::Override { scope, target } => {
                            let layer = layers.iter().find(|l| l.scope == scope).unwrap();
                            let entry = layer.overrides.iter().find(|o| o.target == target);
                            let entry = entry.unwrap();
                            let said = if allowed { entry.allow } else { entry.deny };
                            assert!(said.has(permission), "seed {seed} {permission:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn rank_protects_owners_equals_and_oneself() {
        let make = |name: &str, position: i32, owner: bool| Person {
            user: id(name),
            member: true,
            owner,
            banned: false,
            timeout_until: None,
            bot: None,
            roles: vec![Held {
                id: id("r"),
                position,
                permissions: Permissions::NONE,
            }],
        };
        let (owner, peer) = (make("a", 0, true), make("b", 9, true));
        let (high, low, equal) = (
            make("c", 5, false),
            make("d", 4, false),
            make("e", 5, false),
        );
        assert!(owner.outranks(&high) && high.outranks(&low));
        for (actor, target) in [
            (&owner, &peer),
            (&owner, &owner),
            (&high, &owner),
            (&high, &equal),
            (&low, &high),
            (&high, &high),
        ] {
            assert!(
                !actor.outranks(target),
                "{:?} {:?}",
                actor.user,
                target.user
            );
        }
    }
}
