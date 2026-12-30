//! The 2.0 wire contract, shared by the server and every client.
//!
//! Each feature adds a module with its own commands, queries and event data.
//! Nothing here needs a central list, so features can grow side by side.
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;

#[macro_use]
pub mod access;
pub mod administration;
pub mod attachments;
pub mod board;
pub mod bots;
pub mod calendar;
pub mod calls;
pub mod chat;
pub mod connections;
pub mod documents;
pub mod files;
mod frame;
pub mod github;
pub mod guests;
mod id;
pub mod identity;
pub mod licensing;
pub mod meetings;
pub mod notes;
pub mod notifications;
pub mod operations;
pub mod people;
mod plain;
pub mod transcripts;
pub mod webhooks;
pub use frame::{Client, Server};
pub use id::Id;
pub use plain::{decode, read};

pub const API_VERSION: u32 = 2;
pub const DISCOVERY: &str = "/.well-known/aulora-v2.json";
pub const CONFIG: &str = "/v2/config";
pub const SYNC: &str = "/v2/sync";
/// `POST /v2/command` with a [`Call`] and `POST /v2/query/<name>` with its arguments.
pub const COMMAND: &str = "/v2/command";
pub const QUERY: &str = "/v2/query";
/// The largest frame that a client may send.
pub const MAX_CLIENT_FRAME: usize = 256 * 1024;
/// The largest frame with a command that is [`Command::LARGE`], so that a note of
/// 100,000 characters fits in any script, and so does each file of a bot, and what a bot may
/// do in 5,000 channels, before and after. The server decides by the start of the frame:
/// `args` has to come last, and once, as [`Call`] writes it.
pub const MAX_LARGE_FRAME: usize = 1024 * 1024;
/// The largest frame that the server sends.
pub const MAX_SERVER_FRAME: usize = 4 * 1024 * 1024;
/// How long an epoch accepts new operations. Receipts outlive it.
pub const EPOCH_MS: i64 = 14 * 24 * 60 * 60 * 1000;

/// A change of durable state, applied at most once for each operation ID.
pub trait Command: Serialize + DeserializeOwned + Send + 'static {
    /// `feature.action`, for example `chat.send`.
    const NAME: &'static str;
    /// It carries a whole document or a long list, so its frame may have [`MAX_LARGE_FRAME`]
    /// bytes. Every other frame ends at [`MAX_CLIENT_FRAME`]. The server
    /// refuses a larger one, and a client can tell before it sends.
    const LARGE: bool = false;
    type Output: Serialize + DeserializeOwned + Send;
}

/// A read. It has no effect and needs no operation ID.
pub trait Query: Serialize + DeserializeOwned + Send + 'static {
    const NAME: &'static str;
    type Output: Serialize + DeserializeOwned + Send;
}

/// For a field where leaving it out means something else than `null`.
pub(crate) fn given<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

/// One command as sent. A retry repeats every field except `epoch`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub op: Id,
    /// From the `Welcome` of the connection that sends it.
    pub epoch: i64,
    pub name: String,
    pub args: Value,
}

impl Call {
    pub fn new<C: Command>(op: Id, epoch: i64, command: &C) -> serde_json::Result<Self> {
        Ok(Self {
            op,
            epoch,
            name: C::NAME.into(),
            args: serde_json::to_value(command)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// The request itself is wrong. Sending it again can't help.
    Invalid,
    /// The session is missing, expired or revoked.
    SignInRequired,
    /// Signed in, and not allowed.
    Denied,
    /// Signed in, but this needs a recent proof that it's really them. Ask for
    /// the password or second factor, then send it again.
    ConfirmRequired,
    /// Missing, or hidden from this account. The two are never told apart.
    NotFound,
    /// It lost to another change, or the operation ID was used for something else.
    Conflict,
    /// The operation's epoch has ended and nothing was committed under its ID.
    Expired,
    RateLimited,
    /// Try again with the same operation ID.
    Unavailable,
}

/// Why the session of this device is over. It stands as `reason` beside the `code` and the
/// `message` of a 401 to whoever sent the token as a bearer, and in
/// [`Server::SignInRequired`]. It says nothing about other sessions, or about who did it.
///
/// Without one the server doesn't know. The token can be made up, or from before a restore from
/// a backup, or its session was over so long ago that nothing of it is left. **Then keep what
/// somebody wrote on this device**, as with every reason but [`Self::Ended`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionOver {
    /// Somebody signed this device out, or the account was deleted or lost its place in the
    /// workspace. Delete everything of it here.
    Ended,
    /// The password was changed or reset, or went when somebody proved that the address is
    /// theirs. The same person can sign in again.
    PasswordChanged,
    /// Nobody used it for too long.
    RanOut,
}

impl SessionOver {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ended => "ended",
            Self::PasswordChanged => "password_changed",
            Self::RanOut => "ran_out",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        let all = [Self::Ended, Self::PasswordChanged, Self::RanOut];
        all.into_iter().find(|one| one.name() == name)
    }

    /// Out of the body of a 401. Nothing for a reason that only a newer server has.
    pub fn of(body: &Value) -> Option<Self> {
        Self::named(body.get("reason")?.as_str()?)
    }
}

/// As [`SessionOver::of`] reads it. A reason that nobody knows must not hide the frame.
pub(crate) fn reason<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SessionOver>, D::Error> {
    let reason = Value::deserialize(deserializer)?;
    Ok(reason.as_str().and_then(SessionOver::named))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub code: Code,
    /// Safe to show. It never carries internal detail.
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovery {
    pub api_version: u32,
    pub sync_path: String,
    pub config_path: String,
}

impl Default for Discovery {
    fn default() -> Self {
        Self {
            api_version: API_VERSION,
            sync_path: SYNC.into(),
            config_path: CONFIG.into(),
        }
    }
}

/// Public facts about the server, readable before signing in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub api_version: u32,
    pub version: String,
    pub min_client_version: String,
    pub recommended_client_version: Option<String>,
    /// Each feature adds its own names, for example `calls`.
    pub capabilities: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_has_exactly_the_three_agreed_fields() {
        assert_eq!(
            serde_json::to_value(Discovery::default()).unwrap(),
            serde_json::json!({"apiVersion":2,"syncPath":"/v2/sync","configPath":"/v2/config"})
        );
    }

    #[test]
    fn only_what_carries_a_whole_document_or_list_is_large() {
        const { assert!(notes::CreateNote::LARGE && notes::UpdateNote::LARGE) };
        const { assert!(bots::SaveFiles::LARGE && !bots::SetEnv::LARGE) };
        const { assert!(bots::SetGrants::LARGE && !access::SetOverrides::LARGE) };
        const { assert!(!notes::CreateFolder::LARGE && !board::UpdateCard::LARGE) };
    }

    #[test]
    fn frames_round_trip_and_refuse_unknown_fields() {
        let call = Call {
            op: Id::new("op-1").unwrap(),
            epoch: 7,
            name: "chat.send".into(),
            args: serde_json::json!({"body":"hi"}),
        };
        let text = serde_json::to_string(&Client::Command(call.clone())).unwrap();
        assert_eq!(
            serde_json::from_str::<Client>(&text).unwrap(),
            Client::Command(call)
        );
        let ping = serde_json::to_string(&Client::Ping).unwrap();
        assert_eq!(ping, r#"{"type":"ping"}"#);
        let extra = r#"{"type":"subscribe","stream":"a","cursor":null,"admin":true}"#;
        assert!(serde_json::from_str::<Client>(extra).is_err());
    }
}
