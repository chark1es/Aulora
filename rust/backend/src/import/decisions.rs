//! What everyone may do, before and after.
//!
//! The rules of 1.x are written here a second time, from `resolvePermissions` in
//! `packages/core/src/permissions.ts` and `lib/permissions.ts`, and read the
//! export directly. So a mistake in an importer can't hide in both answers.
use super::{
    access::{
        BanRow, CategoryRow, ChannelMemberRow, ChannelRow, FEATURE, GrantRow, MemberRow, Overwrite,
        RoleRow, ServerRow, TargetType, role,
    },
    target::{Check, Old, Target, USER},
};
use crate::{
    Result, State,
    access::{self, Scope},
    stored_id,
};
use aulora_api::access::{EVERYONE, Permission, Permissions};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const VIEW_CHANNEL: u64 = 1;
const ADMINISTRATOR: u64 = 1 << 22;
/// The 50 permissions of 1.x.
const ALL: u64 = (1 << 50) - 1;

struct Channel {
    category: Option<String>,
    /// Private channels and conversations are listed for their members only.
    closed: bool,
    overrides: Vec<Overwrite>,
}

/// The whole policy of the old server.
struct Before {
    roles: Vec<(String, u64)>,
    categories: HashMap<String, Vec<Overwrite>>,
    channels: BTreeMap<String, Channel>,
    joined: HashMap<String, HashSet<String>>,
    members: HashMap<String, MemberRow>,
    owners: BTreeSet<String>,
    bots: HashMap<String, GrantRow>,
    bans: HashMap<String, Vec<Option<i64>>>,
}

/// One account and its rights in the workspace.
struct Person<'a> {
    id: &'a str,
    owner: bool,
    bot: Option<&'a GrantRow>,
    roles: HashSet<&'a str>,
    /// Before any override.
    base: u64,
}

fn has(mask: u64, flag: u64) -> bool {
    mask & (ADMINISTRATOR | flag) != 0
}

impl Before {
    async fn load(to: &mut Target) -> Result<Self> {
        let mut roles = Vec::new();
        for old in to.table::<RoleRow>("roles").await? {
            roles.push((
                old.row.name(&old.id).to_owned(),
                old.row.permissions.0 as u64,
            ));
        }
        let categories = to.table::<CategoryRow>("categories").await?;
        let channels = to.table::<ChannelRow>("channels").await?;
        let mut joined: HashMap<String, HashSet<String>> = HashMap::new();
        for Old { row, .. } in to.table::<ChannelMemberRow>("channelMembers").await? {
            joined
                .entry(row.user_id)
                .or_default()
                .insert(row.channel_id);
        }
        let members = to.table::<MemberRow>("members").await?;
        let mut servers = to.table::<ServerRow>("server").await?;
        servers.sort_by_key(|server| server.created_at);
        let owners = servers.first().map(|server| server.row.owners());
        let owners = owners.into_iter().flatten().map(str::to_owned).collect();
        let bots = to.table::<GrantRow>("bots").await?;
        let mut bans: HashMap<String, Vec<Option<i64>>> = HashMap::new();
        for Old { row, .. } in to.table::<BanRow>("bans").await? {
            let ends = row.expires_at.map(|at| at.0);
            bans.entry(row.user_id).or_default().push(ends);
        }
        Ok(Self {
            roles,
            categories: categories
                .into_iter()
                .map(|old| (old.id, old.row.overrides))
                .collect(),
            channels: channels
                .into_iter()
                .map(|old| {
                    let channel = Channel {
                        closed: old.row.private == Some(true) || old.row.is_direct(),
                        category: old.row.category_id,
                        overrides: old.row.overrides,
                    };
                    (old.id, channel)
                })
                .collect(),
            joined,
            members: members
                .into_iter()
                .map(|old| (old.row.user_id.clone(), old.row))
                .collect(),
            owners,
            bots: bots
                .into_iter()
                .map(|old| (old.row.user_id.clone(), old.row))
                .collect(),
            bans,
        })
    }

    /// `None` for an account that isn't a member. An owner always was one.
    fn person<'a>(&'a self, id: &'a str) -> Option<Person<'a>> {
        let member = self.members.get(id);
        if let Some(bot) = self.bots.get(id) {
            let grants = bot.grants() as u64;
            return (bot.enabled && member.is_some()).then(|| Person {
                id,
                owner: false,
                bot: Some(bot),
                roles: HashSet::new(),
                base: grants,
            });
        }
        let owner = self.owners.contains(id);
        if member.is_none() && !owner {
            return None;
        }
        let held = member.into_iter().flat_map(|member| &member.role_ids);
        let mut roles: HashSet<&str> = held.map(|name| role(name)).collect();
        roles.insert(EVERYONE);
        // A role that doesn't exist gives nothing, and no override applies to it.
        roles.retain(|name| self.roles.iter().any(|(known, _)| known == name));
        let base = self
            .roles
            .iter()
            .filter(|(name, _)| roles.contains(name.as_str()))
            .fold(0, |all, (_, mask)| all | mask);
        Some(Person {
            id,
            owner,
            bot: None,
            roles,
            base,
        })
    }

    fn banned(&self, id: &str, now: i64) -> bool {
        let mut bans = self.bans.get(id).into_iter().flatten();
        bans.any(|ends| ends.is_none_or(|ends| ends > now))
    }

    /// `channelPermissions`. Without a channel, `workspacePermissions`.
    fn mask(&self, person: &Person, channel: Option<(&str, &Channel)>) -> u64 {
        let mut mask = if person.owner || has(person.base, ADMINISTRATOR) {
            ALL
        } else {
            let mut mask = person.base;
            if let Some((_, channel)) = channel {
                let category = channel.category.as_ref();
                let inherited = category.and_then(|id| self.categories.get(id));
                for list in [inherited, Some(&channel.overrides)].into_iter().flatten() {
                    mask = person.apply(mask, list);
                }
            }
            mask
        };
        if let Some(bot) = person.bot {
            let elsewhere = channel.is_some_and(|(id, _)| {
                let only = bot.allowed_channel_ids.as_ref();
                only.is_some_and(|only| !only.iter().any(|allowed| allowed == id))
            });
            mask = if elsewhere {
                0
            } else {
                mask & bot.grants() as u64
            };
        }
        mask & ALL
    }

    /// Where the person sees something, with their rights there.
    fn visible(&self, person: &Person) -> BTreeMap<&str, u64> {
        let joined = self.joined.get(person.id);
        let mut visible = BTreeMap::new();
        for (id, channel) in &self.channels {
            let mask = self.mask(person, Some((id.as_str(), channel)));
            let shown = if channel.closed {
                joined.is_some_and(|joined| joined.contains(id))
            } else {
                has(mask, VIEW_CHANNEL)
            };
            if shown {
                visible.insert(id.as_str(), mask);
            }
        }
        visible
    }
}

impl Person<'_> {
    /// `applyOverwrites`: denials and grants of roles, then of the person.
    fn apply(&self, mut mask: u64, overrides: &[Overwrite]) -> u64 {
        for wanted in [TargetType::Role, TargetType::Member] {
            let applies = |entry: &&Overwrite| {
                entry.target_type == wanted
                    && match wanted {
                        TargetType::Role => self.roles.contains(role(&entry.target_id)),
                        TargetType::Member => entry.target_id == self.id,
                    }
            };
            for entry in overrides.iter().filter(applies) {
                mask &= !(entry.deny.0 as u64);
            }
            for entry in overrides.iter().filter(applies) {
                mask |= entry.allow.0 as u64;
            }
        }
        mask
    }
}

/// The permissions in a mask, for people.
fn names(mask: u64) -> String {
    let mask = Permissions::from_bits(mask);
    let names: Vec<String> = Permission::ALL
        .iter()
        .filter(|permission| mask.contains(**permission))
        .map(|permission| format!("{permission:?}"))
        .collect();
    names.join(", ")
}

fn difference(before: u64, after: u64) -> Option<String> {
    let (lost, gained) = (before & !after, after & !before);
    let part = |mask: u64, what: &str| (mask != 0).then(|| format!("{what} {}", names(mask)));
    let parts: Vec<String> = [part(lost, "lost"), part(gained, "gained")]
        .into_iter()
        .flatten()
        .collect();
    (!parts.is_empty()).then(|| parts.join(" and "))
}

#[derive(Deserialize)]
struct Anyone {}

pub(super) struct Decisions;

impl Check for Decisions {
    const FEATURE: &'static str = FEATURE;

    async fn run(_: &State, to: &mut Target) -> Result<String> {
        let before = Before::load(to).await?;
        let accounts = to.table::<Anyone>(USER).await?;
        let mut people: BTreeSet<String> = accounts.into_iter().map(|old| old.id).collect();
        people.extend(before.bots.keys().cloned());
        // Whoever has a membership here must have had one there.
        let members: Vec<String> = sqlx::query_scalar("SELECT user_id FROM members")
            .fetch_all(to.db())
            .await?;
        people.extend(members);
        let mut decisions = 0;
        for id in &people {
            decisions += compare(to, &before, id).await?;
        }
        Ok(format!(
            "What {} people and bots may do in {} channels, {decisions} decisions in all.",
            people.len(),
            before.channels.len()
        ))
    }
}

/// Compares one account everywhere, and returns the number of decisions.
async fn compare(to: &mut Target, before: &Before, id: &str) -> Result<usize> {
    let user = stored_id(id.to_owned())?;
    let now = to.now();
    let person = before.person(id);
    let banned = before.banned(id, now);
    let after = access::effective(to.db(), &user, &Scope::Workspace, now).await?;
    let mut changes = Vec::new();
    let member = person.is_some();
    if member != after.member {
        changes.push(if member {
            "isn't a member any more".to_owned()
        } else {
            "has become a member".to_owned()
        });
    }
    if person.as_ref().is_some_and(|person| person.owner) != after.owner {
        changes.push(if after.owner {
            "has become an owner".to_owned()
        } else {
            "isn't an owner any more".to_owned()
        });
    }
    if banned != after.banned {
        changes.push(if banned {
            "isn't banned any more".to_owned()
        } else {
            "is banned now".to_owned()
        });
    }
    let timeout = before
        .members
        .get(id)
        .filter(|_| member)
        .and_then(|row| row.timeout_until)
        .map(|at| at.0)
        .filter(|until| *until > now);
    if timeout != after.timeout_until {
        changes.push("has another timeout".to_owned());
    }

    let old = person
        .as_ref()
        .map_or(0, |person| before.mask(person, None));
    if let Some(what) = difference(old, after.permissions.bits() & ALL) {
        changes.push(format!("{what} in the workspace"));
    }
    // 1.x left it to each caller to look at a ban. 2.0 always does.
    let visible = match &person {
        Some(person) if !banned => before.visible(person),
        _ => BTreeMap::new(),
    };
    let seen: BTreeMap<String, u64> = access::visible_channels(to.db(), &user, now)
        .await?
        .into_iter()
        .map(|(channel, mask)| (channel.into(), mask.bits() & ALL))
        .collect();
    for (channel, old) in &visible {
        match seen.get(*channel) {
            None => changes.push(format!("doesn't see the channel {channel} any more")),
            Some(new) => {
                if let Some(what) = difference(*old, *new) {
                    changes.push(format!("{what} in the channel {channel}"));
                }
            }
        }
    }
    for channel in seen.keys() {
        if !visible.contains_key(channel.as_str()) {
            changes.push(format!("sees the channel {channel} now"));
        }
    }
    for change in changes {
        to.changed(id, format!("someone {change}"));
    }
    Ok((before.channels.len() + 1) * Permission::ALL.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::Mask;

    fn entry(id: &str, target_type: TargetType, allow: i64, deny: i64) -> Overwrite {
        Overwrite {
            target_id: id.into(),
            target_type,
            allow: Mask(allow),
            deny: Mask(deny),
        }
    }

    fn before() -> Before {
        let member = |id: &str, roles: &[&str]| -> (String, MemberRow) {
            let row = serde_json::json!({"userId": id, "roleIds": roles, "joinedAt": 0});
            (id.into(), serde_json::from_value(row).unwrap())
        };
        let channel = |category: Option<&str>, closed, overrides| Channel {
            category: category.map(str::to_owned),
            closed,
            overrides,
        };
        Before {
            roles: vec![
                ("everyone".into(), 1),
                ("mod".into(), 4),
                ("admin".into(), ADMINISTRATOR),
            ],
            categories: HashMap::from([(
                "k".into(),
                vec![
                    entry("@everyone", TargetType::Role, 0, 1),
                    entry("mod", TargetType::Role, 1, 0),
                ],
            )]),
            channels: BTreeMap::from([
                ("open".into(), channel(None, false, vec![])),
                (
                    "limited".into(),
                    channel(
                        Some("k"),
                        false,
                        vec![entry("sam", TargetType::Member, 1, 0)],
                    ),
                ),
                // Its category is gone.
                ("closed".into(), channel(Some("gone"), true, vec![])),
            ]),
            joined: HashMap::from([("sam".into(), HashSet::from(["closed".into()]))]),
            members: HashMap::from([
                member("sam", &["@everyone"]),
                member("mira", &["mod", "deleted"]),
                member("ada", &["admin"]),
                member("bot_1", &["admin"]),
            ]),
            owners: BTreeSet::from(["owner".into()]),
            bots: HashMap::from([(
                "bot_1".into(),
                GrantRow {
                    user_id: "bot_1".into(),
                    enabled: true,
                    grants: Mask(ADMINISTRATOR as i64 | 1),
                    allowed_channel_ids: Some(vec!["open".into()]),
                },
            )]),
            bans: HashMap::from([("sam".into(), vec![Some(5), Some(9)])]),
        }
    }

    #[test]
    fn the_old_rules_are_those_of_the_typescript() {
        let before = before();
        let seen = |id: &str| {
            let person = before.person(id).unwrap();
            before.visible(&person).into_iter().collect::<Vec<_>>()
        };
        // Own grants beat the category's denial. A closed channel needs a seat.
        assert_eq!(seen("sam"), [("closed", 1), ("limited", 1), ("open", 1)]);
        assert_eq!(seen("mira"), [("limited", 5), ("open", 5)]);
        // Administrators and owners skip overrides, but not membership.
        assert_eq!(seen("ada"), [("limited", ALL), ("open", ALL)]);
        assert_eq!(seen("owner"), [("limited", ALL), ("open", ALL)]);
        // A bot has its grants, where it may be, and no role.
        assert_eq!(seen("bot_1"), [("open", ADMINISTRATOR | 1)]);
        assert!(before.person("stranger").is_none());
        // Any ban counts, until the moment that it ends.
        assert!(before.banned("sam", 8) && !before.banned("sam", 9));
    }

    #[test]
    fn differences_have_names() {
        assert_eq!(difference(5, 5), None);
        let both = difference(1, 4).unwrap();
        assert_eq!(both, "lost ViewChannel and gained ManageRoles");
    }
}
