//! Accounts, sign-in, second factors and sessions.
//!
//! Whatever carries a password, code or token is a plain `POST` and not a
//! command. A command leaves a digest of its arguments and a copy of its
//! output in the database for 31 days, and neither belongs there.
//!
//! The server keeps a browser's session in a cookie that scripts can't read,
//! so [`SignIn::Session`] has a token only for native clients.
use crate::{Command, Id, Query};
use serde::{Deserialize, Serialize};

pub mod path {
    /// `GET`: [`Methods`](super::Methods).
    pub const METHODS: &str = "/v2/auth/methods";
    /// [`Register`](super::Register) → [`Mailed`](super::Mailed).
    pub const REGISTER: &str = "/v2/auth/register";
    /// [`Verify`](super::Verify) → [`SignIn`](super::SignIn).
    pub const VERIFY: &str = "/v2/auth/verify";
    /// [`Resend`](super::Resend) → `null`.
    pub const RESEND: &str = "/v2/auth/verify/resend";
    /// Signed in. Mails a code to the account's own address. `{}` →
    /// [`Mailed`](super::Mailed).
    pub const VERIFY_OWN: &str = "/v2/auth/verify/own";
    /// [`Password`](super::Password) → [`SignIn`](super::SignIn).
    pub const SIGN_IN: &str = "/v2/auth/sign-in";
    /// [`Answer`](super::Answer) → [`SignIn`](super::SignIn).
    pub const FACTOR: &str = "/v2/auth/factor";
    /// `GET` in the system browser, with the query of [`Visit`](super::Visit).
    pub const START: &str = "/v2/auth/start";
    /// [`Exchange`](super::Exchange) → [`SignIn`](super::SignIn).
    pub const EXCHANGE: &str = "/v2/auth/exchange";
    /// Signed in and confirmed. The same visit as for a sign-in, but it connects
    /// the provider to this account. [`Connect`](super::Connect) → `null`.
    pub const CONNECT: &str = "/v2/auth/connect";
    /// [`Forgot`](super::Forgot) → `null`, whether or not there is an account.
    pub const RESET: &str = "/v2/auth/reset";
    /// [`Reset`](super::Reset) → [`Removed`](super::Removed) or `null`. Ends
    /// every session.
    pub const RESET_FINISH: &str = "/v2/auth/reset/finish";
    /// Signed in, `{}` → `null`, right after the session has ended. Its sockets
    /// can still get what was on its way for two seconds, so close them first.
    /// The browser keeps a cookie that opens nothing any more.
    pub const SIGN_OUT: &str = "/v2/auth/sign-out";
    /// Signed in. [`Confirm`](super::Confirm) → `null`.
    pub const CONFIRM: &str = "/v2/auth/confirm";
    /// Signed in. [`ChangePassword`](super::ChangePassword) → `null`. Ends
    /// every other session.
    pub const PASSWORD: &str = "/v2/auth/password";
    /// Signed in and confirmed, `{}` → [`Enrollment`](super::Enrollment).
    pub const FACTOR_ENROLL: &str = "/v2/auth/factor/enroll";
    /// Signed in. [`Code`](super::FactorCode) → [`BackupCodes`](super::BackupCodes).
    pub const FACTOR_ENABLE: &str = "/v2/auth/factor/enable";
    /// Signed in and confirmed, `{}` → new [`BackupCodes`](super::BackupCodes).
    pub const FACTOR_CODES: &str = "/v2/auth/factor/codes";
    /// Signed in. [`Code`](super::FactorCode) → `null`.
    pub const FACTOR_REMOVE: &str = "/v2/auth/factor/remove";
    /// `GET`: [`Setup`](super::Setup).
    pub const SETUP: &str = "/v2/setup";
    /// [`Claim`](super::Claim) → [`SignIn`](super::SignIn).
    pub const CLAIM: &str = "/v2/setup/claim";
    /// A confirmed owner. [`ChangeSettings`](super::ChangeSettings) → `null`.
    pub const SETTINGS: &str = "/v2/admin/sign-in";
    /// An owner. [`Probe`](super::Probe) → `null` if the provider answers.
    pub const PROBE: &str = "/v2/admin/sign-in/probe";
    /// A confirmed owner. [`ChangeMail`](super::ChangeMail) → `null`.
    pub const MAIL: &str = "/v2/admin/mail";
    /// An owner. [`TestMail`](super::TestMail) → `null` once a relay accepted it.
    pub const MAIL_TEST: &str = "/v2/admin/mail/test";
}

/// What the person sees in the list of sessions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Device {
    /// For example `Mira's laptop`.
    pub name: String,
    /// For example `macos`, `android` or `web`.
    pub platform: String,
}

/// How far a sign-in has come.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SignIn {
    Session {
        user: Id,
        session: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        /// Show this. It happens only once for an account.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        removed: Option<Removed>,
    },
    /// Send the second factor to [`path::FACTOR`].
    Factor {
        challenge: String,
        expires_at: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        removed: Option<Removed>,
    },
    /// The address isn't proven. Send the mailed code to [`path::VERIFY`].
    Verify(Mailed),
}

/// Someone proved the address of an account for the first time, from outside.
/// These older ways in were removed, because nobody knows who made them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Removed {
    /// Offer to set a new one.
    pub password: bool,
    /// Provider IDs that can be connected again.
    pub providers: Vec<String>,
    pub sessions: usize,
}

/// A code is on its way to `email`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mailed {
    /// Keep it secret. The code works only together with it.
    pub proof: String,
    pub email: String,
    pub expires_at: i64,
}

#[derive(Serialize, Deserialize)]
pub struct Register {
    pub email: String,
    pub password: String,
    pub name: String,
}
#[derive(Serialize, Deserialize)]
pub struct Verify {
    pub proof: String,
    pub code: String,
    #[serde(default)]
    pub device: Device,
}
#[derive(Serialize, Deserialize)]
pub struct Resend {
    pub proof: String,
}
#[derive(Serialize, Deserialize)]
pub struct Password {
    pub email: String,
    pub password: String,
    #[serde(default)]
    pub device: Device,
}
/// Six digits from an authenticator, or one of the backup codes.
#[derive(Serialize, Deserialize)]
pub struct Answer {
    pub challenge: String,
    pub code: String,
    #[serde(default)]
    pub device: Device,
}

/// The way back from the browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Return {
    /// `aulora://auth/callback`, with the result in the query.
    App,
    /// `/auth/return` on the server, for platforms that open verified links in
    /// the app. The result is in the fragment.
    Link,
    /// The web client, with the result in the fragment.
    Web,
}
/// Makes a random verifier, and keeps it with `tx` until the browser returns.
/// The result has `tx` and `server`, and either `code` or `error`. Ignore it
/// if `tx` isn't yours.
#[derive(Serialize, Deserialize)]
pub struct Visit {
    pub provider: String,
    pub r#return: Return,
    /// SHA-256 of the verifier, in lower-case hexadecimal.
    pub challenge: String,
    /// Random, 22 to 64 letters, digits, `-` or `_`.
    pub tx: String,
}
/// How long a visit to a provider may take.
pub const VISIT_MS: i64 = 10 * 60 * 1000;

#[derive(Serialize, Deserialize)]
pub struct Exchange {
    pub code: String,
    pub verifier: String,
    #[serde(default)]
    pub device: Device,
}
#[derive(Serialize, Deserialize)]
pub struct Connect {
    pub code: String,
    pub verifier: String,
}
#[derive(Serialize, Deserialize)]
pub struct Forgot {
    pub email: String,
}
#[derive(Serialize, Deserialize)]
pub struct Reset {
    pub token: String,
    pub password: String,
}

/// Proves again who is there. With a second factor only its code counts.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Confirm {
    Password(String),
    Code(String),
}
#[derive(Serialize, Deserialize)]
pub struct ChangePassword {
    /// Missing for people who never had one.
    #[serde(default)]
    pub current: Option<String>,
    pub password: String,
}
/// Show both once. It protects nothing until [`path::FACTOR_ENABLE`].
#[derive(Serialize, Deserialize)]
pub struct Enrollment {
    /// Base32, for typing.
    pub secret: String,
    /// `otpauth://`, for a QR code.
    pub uri: String,
}
#[derive(Serialize, Deserialize)]
pub struct FactorCode {
    pub code: String,
}
/// Show them once. Each works once.
#[derive(Serialize, Deserialize)]
pub struct BackupCodes {
    pub codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Methods {
    /// Email and password.
    pub local: bool,
    pub register: bool,
    pub min_password_length: usize,
    pub providers: Vec<Provider>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Provider {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    /// Someone owns this server.
    pub claimed: bool,
    /// Test mail has been accepted too, so others can join.
    pub complete: bool,
    /// Once someone owns it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Welcome>,
}

/// What everybody may know about a workspace before they sign in, as in 1.x.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Welcome {
    pub name: String,
    /// Empty if nobody wrote one.
    #[serde(default)]
    pub description: String,
    /// The generated icon is drawn from this.
    pub icon_seed: String,
    /// Whether there is an uploaded one, at [`LOGO`](crate::attachments::LOGO).
    pub logo: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Claim {
    pub token: String,
    pub workspace: String,
    pub email: String,
    pub password: String,
    pub name: String,
    #[serde(default)]
    pub device: Device,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Me {
    pub user: Id,
    pub email: String,
    pub email_verified: bool,
    pub name: String,
    pub has_password: bool,
    /// The provider IDs that sign in to this account.
    pub providers: Vec<String>,
    pub factor: bool,
    pub backup_codes_left: usize,
}
#[derive(Serialize, Deserialize)]
pub struct GetMe {}
impl Query for GetMe {
    const NAME: &'static str = "identity.me";
    type Output = Me;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: Id,
    pub device: Device,
    pub created_at: i64,
    pub seen_at: i64,
    pub current: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Sessions {}
impl Query for Sessions {
    const NAME: &'static str = "identity.sessions";
    type Output = Vec<Session>;
}

#[derive(Serialize, Deserialize)]
pub struct RevokeSession {
    pub session: Id,
}
impl Command for RevokeSession {
    const NAME: &'static str = "identity.revoke_session";
    type Output = ();
}
/// Ends every session but this one.
#[derive(Serialize, Deserialize)]
pub struct RevokeOthers {}
impl Command for RevokeOthers {
    const NAME: &'static str = "identity.revoke_others";
    type Output = ();
}
/// Refused for the last way to sign in. Needs a recent confirmation.
#[derive(Serialize, Deserialize)]
pub struct Unlink {
    pub provider: String,
}
impl Command for Unlink {
    const NAME: &'static str = "identity.unlink";
    type Output = ();
}
/// Removes the account, its sessions and what is personal. Shared history
/// stays. Needs a recent confirmation, and works for people who never joined.
#[derive(Serialize, Deserialize)]
pub struct DeleteAccount {}
impl Command for DeleteAccount {
    const NAME: &'static str = "identity.delete_account";
    type Output = ();
}
/// An owner lets someone who lost their second factor sign in without it.
/// Needs a recent confirmation. Every session of that person ends.
#[derive(Serialize, Deserialize)]
pub struct RecoverFactor {
    pub user: Id,
}
impl Command for RecoverFactor {
    const NAME: &'static str = "identity.recover_factor";
    type Output = ();
}

/// Where a setting's value comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Environment,
    Owner,
    Unset,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub key: String,
    pub source: Source,
    /// Only what an owner saved here, and never a secret.
    pub value: Option<String>,
    pub secret: bool,
    pub updated_at: Option<i64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInSettings {
    /// The deployment allows no changes here.
    pub locked: bool,
    pub settings: Vec<Setting>,
    /// `local` and the provider IDs, with an owner's choice.
    pub switches: Vec<Switch>,
    /// The callback address to register at each provider.
    pub callbacks: Vec<Provider>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Switch {
    pub method: String,
    pub enabled: bool,
}
/// For owners.
#[derive(Serialize, Deserialize)]
pub struct GetSignInSettings {}
impl Query for GetSignInSettings {
    const NAME: &'static str = "identity.settings";
    type Output = SignInSettings;
}
/// Everything is applied together, or nothing is.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeSettings {
    pub set: Vec<(String, String)>,
    /// Goes back to the environment's value.
    pub clear: Vec<String>,
    pub switches: Vec<Switch>,
}
#[derive(Serialize, Deserialize)]
pub struct Probe {
    pub provider: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MailProvider {
    Smtp,
    Resend,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tls {
    /// From the first byte, usually on port 465.
    Implicit,
    /// Required before anything is sent, usually on port 587.
    Starttls,
    /// Only for a relay on a private network, and never with a password.
    None,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailSettings {
    pub source: Source,
    pub provider: Option<MailProvider>,
    pub sender: String,
    pub host: String,
    pub port: u16,
    pub tls: Tls,
    pub username: String,
    pub has_password: bool,
    pub has_resend_key: bool,
    pub tested_at: Option<i64>,
}
/// For owners.
#[derive(Serialize, Deserialize)]
pub struct GetMailSettings {}
impl Query for GetMailSettings {
    const NAME: &'static str = "mail.settings";
    type Output = MailSettings;
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeMail {
    pub provider: MailProvider,
    pub sender: String,
    #[serde(default)]
    pub host: String,
    pub port: u16,
    pub tls: Tls,
    #[serde(default)]
    pub username: String,
    /// Missing keeps the saved one, unless the host or username changes.
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub resend_key: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub struct TestMail {
    pub to: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_gets_no_token() {
        let id = |id: &str| Id::new(id).unwrap();
        let session = SignIn::Session {
            user: id("u"),
            session: id("s"),
            token: None,
            removed: None,
        };
        assert_eq!(
            serde_json::to_string(&session).unwrap(),
            r#"{"type":"session","user":"u","session":"s"}"#
        );
        let verify = SignIn::Verify(Mailed {
            proof: "p".into(),
            email: "e".into(),
            expires_at: 1,
        });
        assert_eq!(
            serde_json::to_string(&verify).unwrap(),
            r#"{"type":"verify","proof":"p","email":"e","expiresAt":1}"#
        );
    }
}
