//! What owners see and change about the server itself.
//!
//! Sign-in, mail, backups and updates have their own requests in
//! [`identity`](crate::identity) and [`operations`](crate::operations).
//!
//! The stream [`STREAM`] tells owners that something changed. Its events have
//! no data, and their kind says what to ask for again: `overview`, `settings`,
//! `storage` or `license`.
use crate::{Command, Query, identity::Source, licensing::License, operations::BackupState};
use serde::{Deserialize, Serialize};

pub const STREAM: &str = "administration";

pub mod path {
    /// A confirmed owner. [`ChangeOverrides`](super::ChangeOverrides) → `null`.
    pub const SETTINGS: &str = "/v2/admin/settings";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    Ok,
    /// Works, and shouldn't stay like this.
    Warning,
    Broken,
    /// Not set up, and optional.
    Off,
}

/// One thing that the server depends on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    /// For example `backups`, `mail` or `object storage`.
    pub what: String,
    pub level: Level,
    /// What is wrong and what to do, in words for people.
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    pub value: i64,
    /// Large tables are counted in the background, so the number can be half
    /// an hour old.
    pub exact: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Counts {
    /// People and bots.
    pub members: Count,
    /// Without conversations.
    pub channels: Count,
    /// Missing while the server has no such feature.
    pub devices: Option<Count>,
    pub files: Option<Count>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    pub used_bytes: Option<Count>,
    /// Deleted for everybody, and still stored for some days. While this is more
    /// than the quota, nobody can upload.
    pub deleted_bytes: Option<Count>,
    /// 0 means no limit.
    pub quota_bytes: i64,
    pub max_upload_bytes: i64,
}

impl Storage {
    /// No server takes a larger file, whatever its setting says.
    pub const LARGEST_UPLOAD: i64 = 16 << 30;

    /// The largest file that someone can really upload.
    pub fn largest_upload(&self) -> i64 {
        self.max_upload_bytes.min(Self::LARGEST_UPLOAD)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastBackup {
    pub state: BackupState,
    pub at: i64,
    pub bytes: Option<i64>,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backups {
    /// Whether one is made every night.
    pub nightly: bool,
    /// Whether an owner can change that, with
    /// [`SwitchNights`](crate::operations::SwitchNights). Not if the deployment has turned
    /// them off.
    #[serde(default)]
    pub can_switch: bool,
    /// The last one that ended, however it ended.
    pub last: Option<LastBackup>,
    /// The last one that lacks nothing, as far as anybody knows. A later one can lack files, or
    /// have failed its trial restore.
    pub last_good_at: Option<i64>,
    /// The last trial restore that found everything.
    pub last_checked_at: Option<i64>,
}

/// Each number stops at 10,000.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Jobs {
    /// Waiting, also for a later time.
    pub queued: i64,
    pub running: i64,
    /// Gave up. See [`GetDeadJobs`].
    pub dead: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyHealth {
    Ready,
    /// Nothing has shown yet that it is the right one.
    Unproven,
    Blocked,
}

/// An encryption key, without anything of the key itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptionKey {
    pub version: String,
    pub provider: String,
    pub active: bool,
    pub health: KeyHealth,
    /// For an older key: since when nothing on this server needs it. Backups from
    /// before that still do.
    pub unused_since: Option<i64>,
    /// What the last look still found, for an older key.
    pub used_by: Vec<KeyUse>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyUse {
    /// `table.column`, or `attachments` for uploaded files.
    pub place: String,
    pub values: i64,
    /// They end by themselves, after a month at the latest.
    pub ends: bool,
}

/// Everything is sealed again with the active key, after a change of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resealing {
    /// The active version.
    pub version: String,
    /// Columns of the database, and the uploaded files as one more.
    pub places: i64,
    pub finished: i64,
    /// Values that have the active key now.
    pub moved: i64,
    /// Values that couldn't be opened, and so keep the older key in use.
    pub failed: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub version: String,
    pub api_version: u32,
    pub min_client_version: String,
    pub recommended_client_version: Option<String>,
    /// Of Postgres.
    pub database_version: String,
    /// The newest migration.
    pub schema: i64,
    pub counts: Counts,
    pub storage: Storage,
    pub backups: Backups,
    pub jobs: Jobs,
    pub license: License,
    pub keys: Vec<EncryptionKey>,
    /// `None` once no older key is in use here, and before the first change of the key.
    pub resealing: Option<Resealing>,
    /// The worst first.
    pub checks: Vec<Check>,
    /// When mail, storage, calls and push were last tried.
    pub checked_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GetOverview {}
impl Query for GetOverview {
    const NAME: &'static str = "administration.overview";
    type Output = Overview;
}

/// Tries everything again soon. An `overview` event follows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CheckNow {}
impl Command for CheckNow {
    const NAME: &'static str = "administration.check_now";
    type Output = ();
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeadJobs {
    pub kind: String,
    pub count: i64,
    /// Of the newest one.
    pub error: Option<String>,
    pub newest_at: i64,
}

/// Background work that gave up, by kind.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GetDeadJobs {}
impl Query for GetDeadJobs {
    const NAME: &'static str = "administration.dead_jobs";
    type Output = Vec<DeadJobs>;
}

/// Queues every dead job of one kind again. Answers how many there were.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RetryJobs {
    pub kind: String,
}
impl Command for RetryJobs {
    const NAME: &'static str = "administration.retry_jobs";
    type Output = u64;
}

/// From now on these win over the deployment's `UPLOAD_MAX_BYTES`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetStorage {
    /// 0 means no limit.
    pub quota_bytes: i64,
    pub max_upload_bytes: i64,
}
impl Command for SetStorage {
    const NAME: &'static str = "administration.set_storage";
    type Output = ();
}

/// Where a variable can be changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    /// With [`ChangeOverrides`].
    Here,
    /// With [`identity::ChangeSettings`](crate::identity::ChangeSettings).
    SignIn,
    /// With [`identity::ChangeMail`](crate::identity::ChangeMail).
    Mail,
    /// With [`SetStorage`].
    Storage,
    /// Only by whoever runs the server, who then restarts it.
    Deployment,
}

/// One variable that the server reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Variable {
    pub key: String,
    pub group: String,
    pub help: String,
    pub default: String,
    pub secret: bool,
    pub place: Place,
    pub source: Source,
    /// Only what an owner saved here, and never a secret. What the deployment
    /// set is never shown.
    pub value: Option<String>,
    pub updated_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    /// The deployment allows no changes in the app.
    pub locked: bool,
    pub variables: Vec<Variable>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GetEnvironment {}
impl Query for GetEnvironment {
    const NAME: &'static str = "administration.environment";
    type Output = Environment;
}

/// Everything is applied together, or nothing is. It takes effect at once and
/// on every server process.
///
/// This is a plain `POST` and not a command, because a value can be a secret.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeOverrides {
    pub set: Vec<(String, String)>,
    /// Goes back to the deployment's value.
    pub clear: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_is_promised_a_larger_upload_than_there_is() {
        let of = |bytes: i64| {
            let wire = serde_json::json!({"quotaBytes": 0, "maxUploadBytes": bytes});
            let storage: Storage = serde_json::from_value(wire).unwrap();
            storage.largest_upload()
        };
        assert_eq!(of(25 << 20), 25 << 20);
        assert_eq!(of(i64::MAX), 16 << 30);
    }
}
