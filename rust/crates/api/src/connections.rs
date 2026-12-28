//! Accounts at other services that someone connects to their own account:
//! GitHub, Google Calendar and Google Drive. This has nothing to do with
//! signing in with the same provider.
//!
//! 1. The client makes a random verifier and posts [`Start`]. It opens the
//!    address from [`Started`] in the system browser.
//! 2. The browser comes back like a sign-in does, see
//!    [`Return`](crate::identity::Return), with a `code` or an `error`. Besides
//!    the errors of a sign-in there are `wrong_account`, if another account was
//!    connected before, and `scope_missing`, if a permission wasn't ticked.
//! 3. The client posts [`Collect`] and shows whose account it got.
//! 4. After the person agrees, it sends [`Activate`], or else [`Discard`].
//!
//! `user:<id>` announces every change as `connection` with the service.
use crate::{Command, Id, Query, identity::Return};
use serde::{Deserialize, Serialize};

pub mod path {
    /// Signed in. [`Start`](super::Start) → [`Started`](super::Started).
    pub const START: &str = "/v2/connections/start";
    /// `GET` in the system browser. [`Started`](super::Started) has the address.
    pub const GO: &str = "/v2/connections/go";
    /// Signed in. [`Collect`](super::Collect) → [`Pending`](super::Pending).
    pub const COLLECT: &str = "/v2/connections/collect";
    /// An owner who confirmed recently. [`StartApp`](super::StartApp) →
    /// [`Started`](super::Started).
    pub const GITHUB_APP_START: &str = "/v2/connections/github-app/start";
    /// `GET` in the system browser.
    pub const GITHUB_APP_GO: &str = "/v2/connections/github-app/go";
}

/// Each one has a grant of its own, so none asks for what another needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Service {
    Github,
    GoogleCalendar,
    /// Only the files that the person picks. Connecting opens Google's picker,
    /// and connecting again adds more files.
    GoogleDrive,
}

impl Service {
    pub const ALL: [Self; 3] = [Self::Github, Self::GoogleCalendar, Self::GoogleDrive];
}

/// Google Calendar starts with `Read`. Ask for `Write` when someone first wants
/// to change something. The others have one kind of access, which is `Write`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    Read,
    Write,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Start {
    pub service: Service,
    pub access: Access,
    pub return_to: Return,
    /// SHA-256 of the verifier in lower-case hexadecimal.
    pub challenge: String,
    /// 22 to 64 letters, digits, `-` or `_`. It comes back with the result.
    pub tx: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Started {
    /// Works once and for ten minutes.
    pub url: String,
}

#[derive(Serialize, Deserialize)]
pub struct Collect {
    pub code: String,
    pub verifier: String,
}

/// Registers a GitHub App for this server. The browser comes back like after a
/// sign-in, with `done=github-app` or an `error`. The owner presses one button
/// in Aulora's page and one at GitHub.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartApp {
    /// The organization that will own the app, or nothing for the owner's own
    /// account at GitHub.
    pub organization: Option<String>,
    pub return_to: Return,
    pub tx: String,
}

/// Forgets an app that was registered with [`StartApp`]. Everyone has to connect
/// again with the next one. Tell the owner to delete it at GitHub too.
#[derive(Serialize, Deserialize)]
pub struct RemoveGithubApp {}
impl Command for RemoveGithubApp {
    const NAME: &'static str = "connections.removeGithubApp";
    type Output = ();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SetupLevel {
    Ready,
    /// Half of it is set, so it doesn't work.
    Incomplete,
    /// Not set up, and optional.
    Off,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    /// The deployment's variables.
    Deployment,
    /// Registered with [`StartApp`].
    Registered,
}
/// What an operator has set up for one service, without any secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    pub service: Service,
    pub level: SetupLevel,
    /// In plain words.
    pub detail: String,
    pub source: Option<Source>,
    /// Variables that are needed and not set.
    pub missing: Vec<String>,
    /// The address to register at the service.
    pub callback: String,
    pub webhook: Option<String>,
    /// The settings of a registered app at GitHub.
    pub manage_url: Option<String>,
}
/// For owners.
#[derive(Serialize, Deserialize)]
pub struct GetSetup {}
impl Query for GetSetup {
    const NAME: &'static str = "connections.setup";
    type Output = Vec<Setup>;
}

/// Somebody's account at the service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Stays the same when the name changes.
    pub id: String,
    /// A GitHub login or a Google address.
    pub name: String,
}

/// A grant that isn't in use yet. It is given back if nobody activates it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    pub id: Id,
    pub service: Service,
    pub account: Account,
    pub access: Access,
    /// Files picked in Google Drive.
    pub picked: usize,
    pub expires_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Lost {
    /// The service no longer accepts the grant. Mostly someone revoked it there.
    Revoked,
    /// A personal access token from 1.x, which 2.0 doesn't use.
    Retired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    /// The operator hasn't set this service up, or it is switched off for the
    /// workspace. Don't offer it. With an `id` there is a grant, which is kept and
    /// not used, and can still be disconnected.
    Unavailable,
    NotConnected,
    Active,
    /// It has to be connected again, with the same account.
    Lost,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub service: Service,
    pub state: State,
    /// Changes when the person disconnects and connects again.
    pub id: Option<Id>,
    pub account: Option<Account>,
    pub access: Option<Access>,
    pub lost: Option<Lost>,
    pub connected_at: Option<i64>,
    /// The service asked for a pause until then.
    pub resting_until: Option<i64>,
}

/// Your own connections, one for each service.
#[derive(Serialize, Deserialize)]
pub struct Connections {}
impl Query for Connections {
    const NAME: &'static str = "connections.list";
    type Output = Vec<Connection>;
}

/// Starts using a collected grant. It replaces an older one of the same account.
#[derive(Serialize, Deserialize)]
pub struct Activate {
    pub pending: Id,
}
impl Command for Activate {
    const NAME: &'static str = "connections.activate";
    type Output = ();
}

/// Gives a collected grant back unused.
#[derive(Serialize, Deserialize)]
pub struct Discard {
    pub pending: Id,
}
impl Command for Discard {
    const NAME: &'static str = "connections.discard";
    type Output = ();
}

/// Stops using the account, removes what was read through it, and revokes the
/// grant at the service.
#[derive(Serialize, Deserialize)]
pub struct Disconnect {
    pub service: Service,
    /// Google Drive: the links that the person was shown before they agreed.
    #[serde(default)]
    pub reviewed: Vec<String>,
}
impl Command for Disconnect {
    const NAME: &'static str = "connections.disconnect";
    type Output = ();
}
