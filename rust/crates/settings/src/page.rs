//! The pages: what each one needs from the server, when that is another, and who may see it.

use aulora_account::{Account, Standing};
use aulora_api::{
    Id,
    access::{
        AllowedAddress, Allowlist, Audit, Bans, ChannelMembers, Explain, GetOverrides, GetSettings,
        Invites, Permission, Scope, Staying, Target,
    },
    administration::{GetDeadJobs, GetEnvironment, GetOverview, STREAM as ADMINISTRATION},
    bots::{Bots, GetGrants, GetRunner, GetSource, Logs, McpTokens, Revisions},
    connections::GetSetup,
    identity::{GetMailSettings, GetMe, GetSignInSettings, Sessions},
    licensing::{GetLicense, GetUsage},
    notifications::Devices,
    operations::{Backups, GetUpdates},
    people::{Directory, GetProfile, GetStatus, Section},
    transcripts::GetTranscriptionSettings,
    webhooks::Webhooks,
};
use serde::{Deserialize, Serialize};

use crate::{
    Field, May, Rights, Why,
    asks::{Need, config, many, one, one_about, ways},
    words::NAMED,
};

/// The stream about bots, for those who manage them.
const BOTS: &str = "bots";

/// One page. Two views of the same one share everything that is on it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Page {
    // One's own account.
    Profile,
    /// Address, password, second factor, providers and the end of the account.
    Security,
    /// Where someone is signed in, and which devices are woken.
    Devices,
    // The workspace.
    Workspace,
    Channels,
    Channel(Id),
    Category(Id),
    Roles,
    Role(Id),
    People,
    Person(Id),
    /// Who can come in: invites, and addresses that need none.
    Invites,
    Bans,
    Audit,
    Webhooks,
    Bots,
    Bot(Id),
    /// What this revision of a bot changes, before somebody lets it run.
    Revision(Id, i64),
    /// Tokens with which an AI client works on bots.
    BotTokens,
    /// What writes down calls and sums them up, and for how long that is kept.
    Transcripts,
    // The server.
    Overview,
    Storage,
    Variables,
    SignIn,
    Mail,
    Backups,
    Updates,
    License,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Area {
    Account,
    Workspace,
    Server,
}

/// What someone looks for on a page. Every view of the page has the same.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// A part of a name.
    pub name: String,
    pub actor: Option<Id>,
    /// A whole action such as `role.create`, or a group such as `role.`.
    pub action: Option<String>,
    pub from: Option<i64>,
    pub until: Option<i64>,
}

impl Filter {
    /// The question of [`Page::People`].
    pub fn directory(&self) -> Directory {
        let name = self.name.trim();
        Directory {
            section: Section::All,
            search: (!name.is_empty()).then(|| name.to_owned()),
            after: None,
        }
    }

    /// The question of [`Page::Audit`].
    pub fn audit(&self) -> Audit {
        Audit {
            actor: self.actor.clone(),
            action: self.action.clone(),
            from: self.from,
            until: self.until,
            before: None,
        }
    }
}

impl Page {
    /// Those that a list of pages shows, in its order. The others belong to one of them.
    pub const LISTED: [Self; 22] = [
        Self::Profile,
        Self::Security,
        Self::Devices,
        Self::Workspace,
        Self::Channels,
        Self::Roles,
        Self::People,
        Self::Invites,
        Self::Bans,
        Self::Audit,
        Self::Webhooks,
        Self::Bots,
        Self::BotTokens,
        Self::Transcripts,
        Self::Overview,
        Self::Storage,
        Self::Variables,
        Self::SignIn,
        Self::Mail,
        Self::Backups,
        Self::Updates,
        Self::License,
    ];

    pub fn area(&self) -> Area {
        match self {
            Self::Profile | Self::Security | Self::Devices => Area::Account,
            Self::Overview
            | Self::Storage
            | Self::Variables
            | Self::SignIn
            | Self::Mail
            | Self::Backups
            | Self::Updates
            | Self::License => Area::Server,
            _ => Area::Workspace,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Profile => "Profile",
            Self::Security => "Sign-in and security",
            Self::Devices => "Devices",
            Self::Workspace => "Workspace",
            Self::Channels => "Channels",
            Self::Channel(_) => "Channel",
            Self::Category(_) => "Category",
            Self::Roles => "Roles",
            Self::Role(_) => "Role",
            Self::People => "Members",
            Self::Person(_) => "Member",
            Self::Invites => "Invites",
            Self::Bans => "Bans",
            Self::Audit => "Audit log",
            Self::Webhooks => "Webhooks",
            Self::Bots => "Bots",
            Self::Bot(_) => "Bot",
            Self::Revision(..) => "Revision",
            Self::BotTokens => "Tokens for AI clients",
            Self::Transcripts => "Transcripts",
            Self::Overview => "Server",
            Self::Storage => "Storage",
            Self::Variables => "Server settings",
            Self::SignIn => "Ways to sign in",
            Self::Mail => "Mail",
            Self::Backups => "Backups",
            Self::Updates => "Updates",
            Self::License => "License",
        }
    }

    /// Whether this person may see it, whatever they may change there.
    pub fn seen_by(&self, account: &Account, now: i64) -> May {
        if self.area() == Area::Account {
            return Ok(());
        }
        let rights = rights(account, now)?;
        let any = |rights: &Rights, all: &[Permission]| {
            let first = rights.sees(all[0]);
            let other = all.iter().any(|one| rights.sees(*one).is_ok());
            if other { Ok(()) } else { first }
        };
        match self {
            Self::Workspace => rights.sees(Permission::ManageWorkspace),
            Self::Channels => rights.sees(Permission::ManageChannels),
            Self::Category(id) => {
                rights.sees(Permission::ManageChannels)?;
                let mut all = account.lists.categories().iter();
                there(all.any(|one| one.id == *id))
            }
            // A right can also come from the channel or its category.
            Self::Channel(id) => {
                let channel = account.lists.channel(id).ok_or(Why::Gone)?;
                let has = channel.permissions.has(Permission::ManageChannels);
                let has = has && !channel.kind.is_direct();
                has.then_some(())
                    .ok_or(Why::Needs(Permission::ManageChannels))
            }
            Self::Roles => rights.sees(Permission::ManageRoles),
            Self::Role(id) => {
                rights.sees(Permission::ManageRoles)?;
                there(account.lists.roles().iter().any(|one| one.id == *id))
            }
            // Every member may look at the others.
            Self::People | Self::Person(_) => Ok(()),
            Self::Invites => any(
                &rights,
                &[Permission::CreateInvites, Permission::DeleteInvites],
            ),
            Self::Bans => rights.sees(Permission::Ban),
            Self::Audit => rights.sees(Permission::ViewAuditLog),
            Self::Webhooks => {
                let here = |one: &aulora_api::access::Channel| {
                    !one.kind.is_direct() && one.permissions.has(Permission::ManageWebhooks)
                };
                let anywhere = account.lists.channels().any(here);
                if anywhere {
                    Ok(())
                } else {
                    rights.sees(Permission::ManageWebhooks)
                }
            }
            Self::Bots | Self::Bot(_) | Self::Revision(..) | Self::BotTokens => {
                rights.sees(Permission::ManageBots)
            }
            Self::Transcripts => rights.sees(Permission::ManageTranscription),
            _ => rights.owns(),
        }
    }

    /// The streams that it follows. Those of the account itself come without asking.
    pub(crate) fn stream(&self) -> Option<&'static str> {
        match self {
            Self::Bots | Self::Bot(_) | Self::Revision(..) | Self::BotTokens => Some(BOTS),
            _ if self.area() == Area::Server => Some(ADMINISTRATION),
            _ => None,
        }
    }

    pub(crate) fn needs(&self, account: &Account, filter: &Filter) -> Vec<Need> {
        let me = &account.kept.user;
        let member = account.lists.standing() == Standing::Member;
        match self {
            Self::Profile if member => vec![
                one(GetMe {}),
                one(GetProfile { user: me.clone() }),
                one(GetStatus {}),
            ],
            // Someone outside has only a name.
            Self::Profile => vec![one(GetMe {})],
            Self::Security => vec![one(GetMe {}), ways()],
            Self::Devices => vec![one(Sessions {}), one(Devices {})],
            Self::Workspace => {
                let mut needs = vec![one(GetSettings {}), config()];
                // Whether the server is ready for what someone switches on. Not everybody may
                // ask for all of it.
                if let Some(me) = account.lists.me() {
                    if me.owner {
                        needs.push(one(GetSetup {}));
                    }
                    if me.permissions.has(Permission::ManageTranscription) {
                        needs.push(one(GetTranscriptionSettings {}));
                    }
                }
                needs
            }
            Self::Channels | Self::Roles | Self::Role(_) => vec![],
            Self::Channel(id) => {
                let scope = Scope::Channel(id.clone());
                let channel = account.lists.channel(id);
                let mut needs = vec![overrides(scope)];
                // Who is in a private one, and who would be in it if a public one became that.
                if channel.is_some_and(|channel| channel.private) {
                    let (channel, before) = (id.clone(), None);
                    needs.push(many(ChannelMembers { channel, before }));
                } else if channel
                    .is_some_and(|channel| channel.permissions.has(Permission::ManageChannels))
                {
                    let channel = id.clone();
                    // One more, because this person is among them.
                    needs.push(one_about(Staying { channel }, |people| {
                        people.iter().take(NAMED + 1).cloned().collect()
                    }));
                }
                needs
            }
            Self::Category(id) => vec![overrides(Scope::Category(id.clone()))],
            Self::People => vec![many(filter.directory())],
            Self::Person(user) => {
                let mut needs = vec![one(GetProfile { user: user.clone() })];
                let own = user == me;
                let may = |me: &aulora_api::access::Me| me.permissions.has(Permission::ManageRoles);
                if own || account.lists.me().is_some_and(may) {
                    needs.push(one(Explain {
                        user: Some(user.clone()),
                        scope: Scope::Workspace,
                    }));
                }
                needs
            }
            Self::Invites => vec![
                many(Invites { before: None }),
                one_about(Allowlist {}, |list| {
                    let by = |one: &AllowedAddress| one.added_by.clone();
                    list.iter().map(by).collect()
                }),
            ],
            Self::Bans => vec![many(Bans { before: None })],
            Self::Audit => vec![many(filter.audit())],
            Self::Webhooks => vec![many(Webhooks { before: None })],
            Self::Bots => vec![bots(), one(GetRunner {})],
            Self::Bot(bot) => vec![
                bots(),
                one(GetGrants { bot: bot.clone() }),
                one(GetRunner {}),
                one_about(Revisions { bot: bot.clone() }, |list| {
                    list.iter().map(|one| one.by.clone()).collect()
                }),
                one(GetSource {
                    bot: bot.clone(),
                    revision: None,
                }),
                one(Logs {
                    bot: bot.clone(),
                    limit: None,
                }),
            ],
            // [`Settings`](crate::Settings) adds the one that runs, once it is known.
            Self::Revision(bot, revision) => vec![
                bots(),
                one(GetRunner {}),
                one_about(source_of(bot, *revision), |source| {
                    vec![source.revision.by.clone()]
                }),
            ],
            Self::BotTokens => vec![
                one_about(McpTokens {}, |list| {
                    list.iter().map(|one| one.created_by.clone()).collect()
                }),
                bots(),
            ],
            // The stream about it is for those who may read transcripts, which is another right.
            // So this is asked for again and again: see `is_about_transcripts`.
            Self::Transcripts => vec![one(GetTranscriptionSettings {})],
            Self::Overview => vec![one(GetOverview {}), one(GetDeadJobs {})],
            Self::Storage => vec![one(GetOverview {})],
            Self::Variables => vec![one(GetEnvironment {})],
            Self::SignIn => vec![one(GetSignInSettings {})],
            Self::Mail => vec![one(GetMailSettings {})],
            Self::Backups => vec![one(Backups {}), one(GetOverview {})],
            Self::Updates => vec![one(GetUpdates {})],
            Self::License => vec![one(GetLicense {}), one(GetUsage {})],
        }
    }

    /// Whether this field comes with the workspace's own stream, and not as an answer.
    pub(crate) fn is_named(&self, field: &Field) -> bool {
        match self {
            Self::Workspace | Self::Channel(_) | Self::Category(_) => {
                matches!(field, Field::Name | Field::About)
            }
            Self::Role(_) => true,
            _ => false,
        }
    }

    /// The events of that stream which bring those fields.
    pub(crate) fn named_by(&self) -> &'static [&'static str] {
        match self {
            Self::Workspace => &["workspace"],
            Self::Channel(_) => &["channel", "access"],
            Self::Category(_) => &["categories"],
            Self::Role(_) => &["roles"],
            _ => &[],
        }
    }

    /// Whether this event can change what is on the page.
    pub(crate) fn concerns(&self, from: From<'_>, kind: &str) -> bool {
        let one_of = |kinds: &[&str]| kinds.contains(&kind);
        match (self, from) {
            (Self::Profile, From::Own) => kind == "status",
            (Self::Profile, From::People) => kind == "profile",
            (Self::Workspace, From::Workspace) => kind == "workspace",
            (Self::Channel(_) | Self::Category(_), From::Workspace) => {
                one_of(&["channel", "access", "categories"])
            }
            (Self::People | Self::Person(_), From::People) => kind == "profile",
            (Self::People, From::Workspace) => kind == "member",
            (Self::Person(_), From::Workspace) => one_of(&["member", "roles", "access"]),
            (Self::Invites, From::Workspace) => kind == "invite",
            (Self::Bans, From::Workspace) => kind == "member",
            (Self::Webhooks, From::Workspace) => one_of(&["channel", "access"]),
            (_, From::Other(stream)) => {
                self.stream() == Some(stream)
                    && (stream != ADMINISTRATION
                        || match self {
                            Self::Storage => one_of(&["storage", "overview"]),
                            Self::Variables | Self::SignIn | Self::Mail => kind == "settings",
                            Self::License => kind == "license",
                            _ => true,
                        })
            }
            _ => false,
        }
    }
}

/// Which stream says something.
#[derive(Clone, Copy)]
pub(crate) enum From<'a> {
    Own,
    Workspace,
    People,
    Other(&'a str),
}

fn there(there: bool) -> May {
    if there { Ok(()) } else { Err(Why::Gone) }
}

pub(crate) fn source_of(bot: &Id, revision: i64) -> GetSource {
    GetSource {
        bot: bot.clone(),
        revision: Some(revision),
    }
}

/// With the names of those who answer for what runs.
fn bots() -> Need {
    one_about(Bots {}, |bots| {
        let by = bots.iter().filter_map(|bot| bot.deployed_by.clone());
        by.collect()
    })
}

fn overrides(scope: Scope) -> Need {
    one_about(GetOverrides { scope }, |list| {
        let people = list.iter().filter_map(|one| match &one.target {
            Target::Member(id) => Some(id.clone()),
            Target::Role(_) => None,
        });
        people.collect()
    })
}

/// What this account may do in its workspace.
pub(crate) fn rights(account: &Account, now: i64) -> Result<Rights<'_>, Why> {
    let me = match account.lists.standing() {
        Standing::Unknown => return Err(Why::Unknown),
        Standing::Outside => return Err(Why::NotMember),
        Standing::Member => account.lists.me().ok_or(Why::Unknown)?,
    };
    Ok(Rights {
        me,
        roles: account.lists.roles(),
        now,
    })
}
