//! Backups and updates, for owners.
use crate::{Command, Id, Query};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupState {
    Requested,
    Running,
    Succeeded,
    /// Complete, except for files that the server had already lost.
    Incomplete,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupTrigger {
    Scheduled,
    Manual,
    /// Before an update.
    Update,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub id: Id,
    pub trigger: BackupTrigger,
    pub state: BackupState,
    pub requested_at: i64,
    pub finished_at: Option<i64>,
    pub bytes: Option<i64>,
    /// Its name, which a restore takes.
    pub name: Option<String>,
    /// All copies are on the disk that also holds the data.
    pub one_disk: bool,
    pub message: Option<String>,
    /// The last trial restore of this backup, and whether it found everything.
    pub checked_at: Option<i64>,
    pub check_passed: Option<bool>,
}

/// The newest 50 backups.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Backups {}
impl Query for Backups {
    const NAME: &'static str = "operations.backups";
    type Output = Vec<Backup>;
}

/// Asks the backup runner for one now. While one waits, this returns that one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestBackup {}
impl Command for RequestBackup {
    const NAME: &'static str = "operations.request_backup";
    type Output = Id;
}

/// Turns the nightly backups on or off. Owners can ask for one in either case. After they
/// were off, the runner makes up for the last night at once.
///
/// It is refused if the deployment has turned them off, see
/// [`Backups::can_switch`](crate::administration::Backups::can_switch).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SwitchNights {
    pub on: bool,
}
impl Command for SwitchNights {
    const NAME: &'static str = "operations.switch_nights";
    type Output = ();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateAction {
    Check,
    /// Fetches the images and changes nothing that runs.
    Download,
    /// Backs up, stops, migrates and starts the new version.
    Install,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    Idle,
    Checking,
    Downloading,
    Ready,
    Installing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateProvider {
    /// `auloractl watch` on the machine itself.
    Host,
    Coolify,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Updates {
    pub provider: UpdateProvider,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub notes: Option<String>,
    pub phase: UpdatePhase,
    /// What the host does right now, in words.
    pub step: Option<String>,
    pub error: Option<String>,
    pub automatic: bool,
    pub checked_at: Option<i64>,
    /// Whether something is there to carry out a request.
    pub connected: bool,
    /// Why nothing leaves this server, if it is a restored copy.
    pub held: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GetUpdates {}
impl Query for GetUpdates {
    const NAME: &'static str = "operations.updates";
    type Output = Updates;
}

/// Queues one fixed operation. Nobody can name an image or address.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestUpdate {
    pub action: UpdateAction,
    /// Which version somebody has read about and wants. [`UpdateAction::Install`] needs it, and
    /// installs that one or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}
impl RequestUpdate {
    /// For everything but the installation.
    pub fn of(action: UpdateAction) -> Self {
        let version = None;
        Self { action, version }
    }

    /// `version` is the [`Updates::latest_version`] that was on the screen.
    pub fn install(version: Option<String>) -> Self {
        let action = UpdateAction::Install;
        Self { action, version }
    }
}
impl Command for RequestUpdate {
    const NAME: &'static str = "operations.request_update";
    type Output = ();
}
