//! The commercial license and its monthly reports, for owners. A license
//! never decides what anyone can read or do.
use crate::{Command, Query};
use serde::{Deserialize, Serialize};

pub mod path {
    /// A confirmed owner. [`SetKey`](super::SetKey) → [`License`](super::License).
    pub const KEY: &str = "/v2/admin/license";
    /// An owner. Asks the licensing server now. `{}` →
    /// [`Verified`](super::Verified).
    pub const VERIFY: &str = "/v2/admin/license/verify";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LicenseState {
    /// No key. Personal and noncommercial use needs none.
    Unlicensed,
    Active,
    Expired,
    Invalid,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct License {
    pub state: LicenseState,
    pub tier: Option<String>,
    pub licensee: Option<String>,
    pub issued_at: Option<i64>,
    pub expires_at: Option<i64>,
    /// The state in words for people.
    pub note: String,
    pub license_id: Option<String>,
    /// `monthly-active-users`, or missing for a fixed number of seats.
    pub billing_model: Option<String>,
    /// The first 8 and last 4 characters of the key.
    pub masked_key: Option<String>,
    pub tags: Vec<String>,
    /// When the licensing server last answered.
    pub checked_at: Option<i64>,
    /// Why the last try got no usable answer.
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GetLicense {}
impl Query for GetLicense {
    const NAME: &'static str = "licensing.license";
    type Output = License;
}

/// One UTC month. It holds a number and nobody's name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Month {
    pub license_id: String,
    /// Such as `2026-12`.
    pub month: String,
    pub active_users: i64,
    pub reported_at: Option<i64>,
    pub reported_users: Option<i64>,
    /// The licensing server has accepted the last report of this month.
    pub final_reported: bool,
}

/// The newest 13 months.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GetUsage {}
impl Query for GetUsage {
    const NAME: &'static str = "licensing.usage";
    type Output = Vec<Month>;
}

/// Not a command, because a command leaves a digest of its arguments behind.
#[derive(Serialize, Deserialize)]
pub struct SetKey {
    pub key: String,
}

/// Needs a recent confirmation. Reports that wait are still delivered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoveKey {}
impl Command for RemoveKey {
    const NAME: &'static str = "licensing.remove_key";
    type Output = ();
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Verified {
    pub verified: bool,
    /// Why no usable answer came. A key that was refused is no error: its
    /// state says so.
    pub error: Option<String>,
}
