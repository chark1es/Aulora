//! Who may do what, and why not. It decides what an app offers. The server checks every
//! request again, by the same rules (`rust/backend/src/access`).

use aulora_api::{
    Id,
    access::{Channel, EVERYONE, Me, MemberView, Permission, Permissions, Role},
    bots::{BLOCKED, Bot},
};

use crate::words::right;

/// Why something isn't possible now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The app doesn't know yet.
    Unknown,
    /// It was deleted, or this person can't see it any more.
    Gone,
    NotMember,
    /// Until this time they can read, and nothing else.
    Timeout(i64),
    /// None of their roles allows it.
    Needs(Permission),
    OwnersOnly,
    /// That person's highest role isn't below theirs.
    TheirRank,
    /// That role isn't below their highest one.
    RoleRank,
    Yourself,
    /// Nobody can hand out what they don't have.
    NotYours,
    /// Everybody has this role.
    Everyone,
    /// A bot has rights of its own and no roles.
    Bot,
    BotNever,
    BotRights,
    Retired,
    LastOwner,
    IsOwner,
    IsNoOwner,
    /// The deployment allows no changes in the app.
    Locked,
    Conversation,
}

impl Why {
    /// For the place where the action would be.
    pub fn message(self) -> String {
        let text = match self {
            Self::Unknown => "One moment, this is still loading.",
            Self::Gone => "This doesn’t exist any more, or you can’t see it.",
            Self::NotMember => "You aren’t in this workspace.",
            Self::Timeout(_) => "You’re in a timeout. You can read, and change nothing.",
            Self::Needs(needed) => {
                let needed = right(needed);
                return format!("Your roles don’t allow this. It takes the right “{needed}”.");
            }
            Self::OwnersOnly => "Only an owner can do this.",
            Self::TheirRank => "Their highest role isn’t below yours.",
            Self::RoleRank => "This role isn’t below your highest one.",
            Self::Yourself => "You can’t do this to yourself.",
            Self::NotYours => "You can’t give a right that you don’t have.",
            Self::Everyone => "Everybody always has this role.",
            Self::Bot => "A bot has rights of its own, and no roles.",
            Self::BotNever => "No bot can have this right.",
            Self::BotRights => "This bot has rights that you don’t have.",
            Self::Retired => "Nobody can give this right any more.",
            Self::LastOwner => "There must always be at least one owner.",
            Self::IsOwner => "They are an owner already.",
            Self::IsNoOwner => "They aren’t an owner.",
            Self::Locked => "Whoever runs this server has switched off changes in the app.",
            Self::Conversation => "This doesn’t work in a conversation.",
        };
        text.to_owned()
    }
}

pub type May = Result<(), Why>;

fn check(allowed: bool, why: Why) -> May {
    if allowed { Ok(()) } else { Err(why) }
}

/// One person at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Rights<'a> {
    pub me: &'a Me,
    /// All of the workspace.
    pub roles: &'a [Role],
    /// The server's time.
    pub now: i64,
}

impl Rights<'_> {
    /// Reading works in a timeout too.
    pub fn sees(&self, permission: Permission) -> May {
        let has = self.me.permissions.has(permission);
        check(has, Why::Needs(permission))
    }

    /// Whether they can change anything at all.
    pub fn acts(&self) -> May {
        match self.me.timeout_until {
            Some(until) if until > self.now => Err(Why::Timeout(until)),
            _ => Ok(()),
        }
    }

    pub fn may(&self, permission: Permission) -> May {
        self.acts()?;
        self.sees(permission)
    }

    pub fn owns(&self) -> May {
        check(self.me.owner, Why::OwnersOnly)
    }

    fn rank_of(&self, owner: bool, held: &[Id]) -> i64 {
        if owner {
            return i64::MAX;
        }
        let held = self.roles.iter().filter(|role| held.contains(&role.id));
        let highest = held.map(|role| i64::from(role.position)).max();
        highest.unwrap_or(0)
    }

    fn rank(&self) -> i64 {
        self.rank_of(self.me.owner, &self.me.roles)
    }

    fn outranks(&self, member: &MemberView) -> May {
        if member.user == self.me.user {
            return Err(Why::Yourself);
        }
        let theirs = self.rank_of(member.owner, &member.roles);
        let above = !member.owner && (self.me.owner || self.rank() > theirs);
        check(above, Why::TheirRank)
    }

    /// Kick, ban or time out this member, by the right that it takes.
    pub fn moderate(&self, permission: Permission, member: &MemberView) -> May {
        self.may(permission)?;
        self.outranks(member)
    }

    pub fn name(&self, member: &MemberView) -> May {
        if member.user == self.me.user {
            self.may(Permission::ChangeOwnNickname)
        } else {
            self.moderate(Permission::ManageNicknames, member)
        }
    }

    /// Change the name, the color and the place of a role.
    pub fn role(&self, role: &Role) -> May {
        self.may(Permission::ManageRoles)?;
        let below = self.me.owner || self.rank() > i64::from(role.position);
        check(below, Why::RoleRank)
    }

    pub fn delete_role(&self, role: &Role) -> May {
        self.role(role)?;
        check(role.id.as_str() != EVERYONE, Why::Everyone)
    }

    pub fn role_rights(&self, role: &Role) -> May {
        self.role(role)?;
        check(
            role.id.as_str() != EVERYONE || self.me.owner,
            Why::OwnersOnly,
        )
    }

    /// Hand out these rights. Whoever keeps a right that is there already gives nothing.
    pub fn give(&self, rights: Permissions) -> May {
        check(rights.both(Permissions::RETIRED).is_empty(), Why::Retired)?;
        check(self.holds(rights), Why::NotYours)
    }

    fn holds(&self, rights: Permissions) -> bool {
        let own = self.me.permissions;
        own.contains(Permission::Administrator) || rights.without(own).is_empty()
    }

    /// Give this member a role, or take it away.
    pub fn assign(&self, member: &MemberView, role: &Role, gives: bool) -> May {
        self.may(Permission::ManageRoles)?;
        check(role.id.as_str() != EVERYONE, Why::Everyone)?;
        check(!member.bot, Why::Bot)?;
        self.role(role)?;
        // An owner needs a way to give themselves a right that only a role brings.
        if !(self.me.owner && member.user == self.me.user) {
            self.outranks(member)?;
        }
        check(!gives || self.holds(role.permissions), Why::NotYours)
    }

    pub fn promote(&self, member: &MemberView) -> May {
        self.owns()?;
        check(!member.bot, Why::Bot)?;
        check(!member.owner, Why::IsOwner)
    }

    /// `owners` is how many there are.
    pub fn demote(&self, member: &MemberView, owners: usize) -> May {
        self.owns()?;
        check(member.owner, Why::IsNoOwner)?;
        check(owners > 1, Why::LastOwner)
    }

    /// Change this channel, or who can see it.
    pub fn channel(&self, channel: &Channel) -> May {
        self.there(channel, Permission::ManageChannels)
    }

    pub fn webhooks(&self, channel: &Channel) -> May {
        self.there(channel, Permission::ManageWebhooks)
    }

    fn there(&self, channel: &Channel, permission: Permission) -> May {
        self.acts()?;
        check(!channel.kind.is_direct(), Why::Conversation)?;
        let has = channel.permissions.has(permission);
        check(has, Why::Needs(permission))
    }

    /// Change what a bot does, which is acting as that bot.
    pub fn bot(&self, bot: &Bot) -> May {
        self.may(Permission::ManageBots)?;
        check(self.holds(bot.grants), Why::BotRights)
    }

    /// Give a bot this right.
    pub fn give_bot(&self, permission: Permission) -> May {
        self.may(Permission::ManageBots)?;
        check(!BLOCKED.contains(permission), Why::BotNever)?;
        self.give(Permissions::of(&[permission]))
    }
}
