//! Bots: accounts that a program acts through, their code, and the tokens that
//! let an AI client work on them.
//!
//! **A bot program** exchanges its API token at [`path::TOKEN`] for a session of
//! an hour. With that it uses the same commands, queries and streams as a
//! person, under its own rights, and [`path::EVENTS`] if it would rather ask
//! than listen.
//!
//! **Secrets** are made by the client, like invite codes, and shown once. The
//! server keeps a digest, so a command that is sent twice still gives one token.
use crate::{
    Command, Id, Query,
    access::{Permission, Permissions},
    chat::Message,
};
use serde::{Deserialize, Serialize};

pub mod path {
    /// `POST` with `Authorization: Bot abt_…`. Returns [`Access`](super::Access).
    pub const TOKEN: &str = "/bots/token";
    /// `POST` an [`Ask`](super::Ask) as a bot. Returns [`Events`](super::Events).
    pub const EVENTS: &str = "/v2/bots/events";
    /// What 1.x bots call instead of Convex. Set `AULORA_CONVEX_URL` to the
    /// workspace's address with this at the end.
    pub const BRIDGE: &str = "/bots/v1";
    /// The MCP server.
    pub const MCP: &str = "/api/mcp";
}

/// Whoever lets somebody into a call vouches for them, and a program can't. Bots of 1.x could have
/// these.
pub const AT_THE_DOOR: Permissions =
    Permissions::of(&[Permission::CreateGuestLinks, Permission::ManageGuestAccess]);

/// No bot ever gets these. They would let whoever controls its code reach
/// further than what the owner looked at.
pub const BLOCKED: Permissions = AT_THE_DOOR.with(Permissions::of(&[
    Permission::Administrator,
    Permission::ManageRoles,
    Permission::ManageWorkspace,
    Permission::ManageBots,
    Permission::ManageWebhooks,
    Permission::CreateInvites,
    Permission::DeleteInvites,
    Permission::ViewAuditLog,
]));

pub const MAX_BOTS: usize = 25;
pub const MAX_FILES: usize = 50;
pub const MAX_FILE_BYTES: usize = 256 * 1024;
pub const MAX_TOTAL_BYTES: usize = 1024 * 1024;
pub const MAX_ENV: usize = 32;
pub const MAX_ENV_BYTES: usize = 4096;
/// In UTF-16 units, as in 1.x.
pub const MAX_NAME: usize = 32;
pub const MAX_DESCRIPTION: usize = 200;
/// Kept for each bot.
pub const MAX_LOG_LINES: usize = 500;
pub const MAX_MCP_TOKENS: usize = 25;
/// How long an MCP token may work.
pub const MCP_DAYS: [u32; 4] = [7, 30, 90, 365];
/// How long the server keeps an event for bots that ask.
pub const EVENTS_MS: i64 = 60 * 60 * 1000;
/// How long a bot's session lasts.
pub const ACCESS_MS: i64 = 60 * 60 * 1000;

/// What a client puts in front of 32 random bytes in base64url without padding.
pub const TOKEN_PREFIX: &str = "abt_";
pub const MCP_PREFIX: &str = "amt_";

/// Whether this looks like a secret of that kind: the prefix and 43 characters.
pub fn is_secret(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|random| {
        random.len() == 43
            && random
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Typescript,
    Python,
}

impl Language {
    /// The file that a hosted bot starts from.
    pub const fn entry(self) -> &'static str {
        match self {
            Self::Typescript => "main.ts",
            Self::Python => "main.py",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Template {
    /// Answers `!ping`, and waves when it is mentioned.
    #[default]
    Hello,
    Blank,
}

/// What the runner last said about a hosted bot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Stopped,
    Starting,
    Running,
    Crashed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bot {
    pub id: Id,
    /// The author of its messages, and its row among the members.
    pub user: Id,
    pub name: String,
    pub description: Option<String>,
    /// Of the newest revision.
    pub language: Language,
    /// While it is off, no token of it works.
    pub enabled: bool,
    pub grants: Permissions,
    /// How many channels it is limited to. `None` is every channel that the grants reach.
    /// [`GetGrants`] says which, because all of them for every bot wouldn't fit into one answer.
    pub limited_to: Option<u32>,
    /// The last characters of the API token, if there is one.
    pub token_hint: Option<String>,
    pub created_by: Id,
    pub created_at: i64,
    /// The newest code and environment.
    pub revision: i64,
    /// What the server runs. `None` if the bot isn't hosted here.
    pub deployed: Option<i64>,
    /// Whoever deployed it. It stops with them, unless somebody else deploys the same revision
    /// before: then it goes on, and is theirs.
    #[serde(default)]
    pub deployed_by: Option<Id>,
    pub status: Status,
    pub status_message: Option<String>,
    pub status_at: i64,
    /// The old server ran its program, and since the move from 1.x nothing does. Say so
    /// next to its name. It ends when a person deploys it, or when a program elsewhere
    /// signs in with its token.
    #[serde(default)]
    pub stands_still: bool,
    /// What stopped, because whoever held it isn't a member any more or lost something that the
    /// bot has. Say so next to its name. It ends with a new token or deployment, and
    /// [`RevokeToken`] and [`Undeploy`] say that the bot needs none.
    #[serde(default)]
    pub lost: Vec<Lost>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lost {
    /// The API token.
    Token,
    /// The code that the server ran.
    Code,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct File {
    pub path: String,
    pub content: String,
}

/// The name of a variable. Its value can be set, and never read back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Variable {
    pub name: String,
    /// Whether the value isn't the one that is deployed.
    pub changed: bool,
}

/// One state of the code and environment. It never changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    pub revision: i64,
    pub language: Language,
    pub by: Id,
    /// An AI client made it with that person's token.
    pub mcp: bool,
    pub at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub revision: Revision,
    /// By path.
    pub files: Vec<File>,
    pub env: Vec<Variable>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    Stdout,
    Stderr,
    /// Written by the runner.
    System,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub stream: Output,
    pub text: String,
    pub at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Runner {
    /// The operator lets this server run bots. Otherwise they run elsewhere.
    pub hosting: bool,
    /// It asked for work in the last half minute.
    pub online: bool,
    pub seen_at: Option<i64>,
}

/// The snapshot of the stream `bots`, for people who manage them. Its event
/// `bot` has a [`BotChange`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotsSnapshot {
    pub bots: Vec<Bot>,
    pub runner: Runner,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotChange {
    pub id: Id,
    /// `None` once it is deleted.
    pub bot: Option<Bot>,
}

/// Who wrote a message, also after the bot or webhook is gone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Author {
    pub user: Id,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpScope {
    Read,
    /// Also makes new bots and new revisions. A person deploys them.
    Write,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToken {
    pub id: Id,
    pub name: String,
    pub scope: McpScope,
    /// `None` is every bot.
    pub bots: Option<Vec<Id>>,
    pub hint: String,
    pub created_by: Id,
    pub created_at: i64,
    pub expires_at: i64,
    pub last_used_at: Option<i64>,
}

/// What a bot gets for its API token.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Access {
    /// Send it as `Authorization: Bearer …`.
    pub token: String,
    pub expires_at: i64,
    pub user_id: Id,
    pub bot_id: Id,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Ask {
    /// From the last answer. Without one, only what happens from now on.
    #[serde(default)]
    pub cursor: Option<i64>,
    /// By default 100, and at most 200.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// New kinds can come, so skip what you don't know.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Happened {
    Posted {
        message: Message,
    },
    Edited {
        message: Message,
    },
    /// The message has no text any more.
    Deleted {
        message: Message,
    },
    Reacted {
        message: Id,
        user: Id,
        emoji: String,
        added: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotEvent {
    pub seq: i64,
    pub at: i64,
    pub channel: Id,
    /// The bot did this itself.
    pub own: bool,
    pub what: Happened,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Events {
    /// Of this contract.
    pub version: u32,
    pub events: Vec<BotEvent>,
    pub cursor: i64,
    /// Events after the cursor that was sent are already gone. Read the history
    /// of the channels if that matters, and go on from the new cursor.
    pub missed: bool,
}

// All of these need `ManageBots`.
/// What a bot may do, and where. `None` is every channel that the grants reach.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Granted {
    pub grants: Permissions,
    pub channels: Option<Vec<Id>>,
}

requests! { Command:
    /// It starts switched off and without any permission.
    CreateBot("bots.create") -> Id {
        name: String,
        #[serde(default)]
        description: Option<String>,
        language: Language,
        #[serde(default)]
        template: Template,
    }
    /// Fields left out stay as they are. An empty description removes it.
    UpdateBot("bots.update") -> () {
        bot: Id,
        #[serde(default)]
        name: Option<String>,
        /// What the person saw when they changed it. See
        /// [`UpdateWorkspace`](crate::access::UpdateWorkspace).
        #[serde(default)]
        before_name: Option<String>,
        #[serde(default)]
        description: Option<String>,
        /// Empty if there was none.
        #[serde(default)]
        before_description: Option<String>,
    }
    /// Switching off ends its sessions at once and stops the hosted program.
    SwitchBot("bots.switch") -> () {
        bot: Id,
        enabled: bool,
    }
    /// Replaces the grants and the channels. Nobody can grant what they don't
    /// hold, and nobody can grant what is in [`BLOCKED`].
    ///
    /// It is large, because both lists can name every channel. It is refused if whoever made the
    /// token or deployed the code would get further in a channel with the bot than by themselves.
    SetGrants("bots.set_grants", LARGE = true) -> () {
        bot: Id,
        grants: Permissions,
        /// `None` is every channel that the grants reach.
        channels: Option<Vec<Id>>,
        /// What it had when the person changed it. If somebody else has changed that since, it is a
        /// [`Conflict`](crate::Code::Conflict): an old set would give back what they took away.
        /// Clients always send it.
        #[serde(default)]
        before: Option<Granted>,
    }
    /// Makes a new revision and returns its number. It doesn't run before
    /// [`Deploy`]. Saving what is there already changes nothing.
    ///
    /// A request can have [`MAX_LARGE_FRAME`](crate::MAX_LARGE_FRAME) bytes. Each file
    /// fits, and more than that goes in several. Each of them makes a revision.
    ///
    /// With `base` it is refused with [`Conflict`](crate::Code::Conflict) if one of these files,
    /// or the language that it changes, isn't as in that revision any more. Whatever else has
    /// changed since is kept, so several requests for one save all name the same base.
    SaveFiles("bots.save_files", LARGE = true) -> i64 {
        bot: Id,
        #[serde(default)]
        files: Vec<File>,
        /// Paths to delete.
        #[serde(default)]
        delete: Vec<String>,
        /// Also changes the language of the new revision.
        #[serde(default)]
        language: Option<Language>,
        /// The revision that somebody looked at when they made these changes. Without one this
        /// writes over whatever is there.
        #[serde(default)]
        base: Option<i64>,
    }
    /// Makes a new revision too, because a value can change what a bot does.
    SetEnv("bots.set_env") -> i64 {
        bot: Id,
        #[serde(default)]
        set: Vec<Setting>,
        #[serde(default)]
        remove: Vec<String>,
    }
    /// Runs exactly this revision, with its environment. This is where a person
    /// approves what an AI client wrote.
    Deploy("bots.deploy") -> () {
        bot: Id,
        revision: i64,
    }
    /// Whoever sends it answers for the revision that runs, in place of `holder`, who is
    /// [`Bot::deployed_by`]. The program goes on without a pause. If something else runs by now, or
    /// nothing, or if somebody else took it over, it is a [`Conflict`](crate::Code::Conflict):
    /// nobody may start again by this what has just been stopped.
    TakeOver("bots.take_over") -> () {
        bot: Id,
        revision: i64,
        holder: Option<Id>,
    }
    /// The server stops running it. Its account and API token go on.
    Undeploy("bots.undeploy") -> () {
        bot: Id,
    }
    /// Starts the hosted program again.
    RestartBot("bots.restart") -> () {
        bot: Id,
    }
    /// Replaces the API token and ends the bot's sessions. Make the token
    /// with [`TOKEN_PREFIX`].
    SetToken("bots.set_token") -> () {
        bot: Id,
        token: String,
    }
    RevokeToken("bots.revoke_token") -> () {
        bot: Id,
    }
    /// What it wrote stays, under its name.
    DeleteBot("bots.delete") -> () {
        bot: Id,
    }
    /// Make the token with [`MCP_PREFIX`].
    CreateMcpToken("bots.create_mcp_token") -> Id {
        name: String,
        scope: McpScope,
        /// `None` is every bot, also later ones.
        bots: Option<Vec<Id>>,
        /// One of [`MCP_DAYS`].
        days: u32,
        token: String,
    }
    RevokeMcpToken("bots.revoke_mcp_token") -> () {
        id: Id,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub name: String,
    pub value: String,
}

requests! { Query:
    Bots("bots.list") -> Vec<Bot> {}
    /// What one bot may do, and where.
    GetGrants("bots.grants") -> Granted {
        bot: Id,
    }
    /// The newest first. The server keeps the last fifty and the deployed one.
    Revisions("bots.revisions") -> Vec<Revision> {
        bot: Id,
    }
    GetSource("bots.source") -> Source {
        bot: Id,
        /// By default the newest.
        #[serde(default)]
        revision: Option<i64>,
    }
    /// The newest lines, oldest first. They can quote whatever the bot reads. It is refused if the
    /// bot sees or reads more in a channel than the person who asks. The server deletes them when
    /// somebody makes the token or deploys the code who did neither before.
    Logs("bots.logs") -> Vec<LogLine> {
        bot: Id,
        /// By default 200, and at most [`MAX_LOG_LINES`].
        #[serde(default)]
        limit: Option<u32>,
    }
    GetRunner("bots.runner") -> Runner {}
    McpTokens("bots.mcp_tokens") -> Vec<McpToken> {}
    /// What up to [`MAX_LOOKUP`](crate::people::MAX_LOOKUP) accounts of bots are called, also of
    /// deleted ones. Any member may ask, to label messages.
    BotNames("bots.names") -> Vec<Author> {
        users: Vec<Id>,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blocked_rights_are_those_of_1x_and_the_door() {
        // `packages/core/src/bots.ts` is the original.
        let source = include_str!("../../../../packages/core/src/bots.ts");
        let list = source.split("BOT_BLOCKED_PERMISSIONS: bigint =").nth(1);
        let list = list.unwrap().split(';').next().unwrap();
        let mut names: Vec<&str> = list
            .split('|')
            .map(|name| name.trim().trim_start_matches("Permission."))
            .collect();
        names.sort();
        let mut ours: Vec<String> = Permission::ALL
            .iter()
            .filter(|permission| BLOCKED.without(AT_THE_DOOR).contains(**permission))
            .map(|permission| format!("{permission:?}"))
            .collect();
        ours.sort();
        assert_eq!(ours, names);
    }

    #[test]
    fn a_secret_has_its_prefix_and_all_of_its_bytes() {
        let random = "Aa0-_".repeat(9)[..43].to_owned();
        assert!(is_secret(&format!("abt_{random}"), TOKEN_PREFIX));
        for bad in [
            format!("amt_{random}"),
            format!("abt_{}", &random[1..]),
            format!("abt_{random}x"),
            format!("abt_{}=", &random[1..]),
            random,
        ] {
            assert!(!is_secret(&bad, TOKEN_PREFIX), "{bad}");
        }
    }
}
