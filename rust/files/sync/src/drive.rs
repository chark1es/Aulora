//! The calls the plan allows on Drive, and nothing else: no `drives.list`, and no
//! delete of a file or a revision. Each carries its deadline and shared-drive
//! context. `all_drives` is `supportsAllDrives` as it goes on the wire; the
//! revision methods have no such parameter (fact T), so they take none.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Debug)]
pub struct Call {
    /// The opaque reference of the grant the request is made with.
    pub grant: String,
    /// The adapter closes the connection when this has passed (R0).
    pub timeout_ms: i64,
    /// The shared drive the target lives in.
    pub shared_drive: Option<String>,
}

/// An upload session's address. Treated like a token.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionUri(pub String);

impl fmt::Debug for SessionUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionUri(<redacted>)")
    }
}

/// `files.get` of `id,headRevisionId,md5Checksum,size,version`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub id: String,
    pub revision: String,
    pub md5: String,
    pub size: u64,
    pub version: i64,
}

/// What linking and each job check before writing.
#[derive(Clone, Debug)]
pub struct Metadata {
    pub name: String,
    pub drive_id: Option<String>,
    pub trashed: bool,
    /// `capabilities.canModifyContent`.
    pub can_modify: bool,
    /// A Docs, Sheets or Slides file, which is never pushed (U1).
    pub google_native: bool,
    /// `capabilities.canShare`.
    pub can_share: bool,
}

/// Whose a grant is: `about.get` of `user(permissionId,emailAddress)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Permanent, and the same as in a revision's `lastModifyingUser`.
    pub id: String,
    pub address: String,
}

/// Whom a permission is for, by address or domain.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Grantee {
    User(String),
    Group(String),
    Domain(String),
    /// Whoever has the link.
    Anyone,
    /// Somebody of whom Drive says no address, by the permission's ID. Google gives each person,
    /// group and domain one ID on every file. Access can't be given to them.
    Unnamed(String),
}

/// Weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Role {
    Reader,
    Commenter,
    Writer,
    FileOrganizer,
    Organizer,
    Owner,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permission {
    pub id: String,
    pub who: Grantee,
    pub role: Role,
    /// `expirationTime`, RFC 3339.
    pub expires: Option<String>,
    /// From a folder or the shared drive, not from the file itself.
    pub inherited: bool,
    /// `allowFileDiscovery`, for a domain or everybody.
    pub discoverable: bool,
}

#[derive(Clone, Debug)]
pub struct PermissionPage {
    pub permissions: Vec<Permission>,
    pub next: Option<String>,
}

/// A permission to make. Drive sends nobody a mail about it.
#[derive(Clone, Debug)]
pub struct Grant<'a> {
    pub who: &'a Grantee,
    pub role: Role,
    pub expires: Option<&'a str>,
    pub discoverable: bool,
}

/// A file to make under an ID that `generate_id` gave. It has no parent, so it is
/// the grant holder's alone in their own Drive.
#[derive(Clone, Debug)]
pub struct NewFile<'a> {
    pub id: &'a str,
    pub name: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionMeta {
    pub id: String,
    pub modified_time: String,
    pub md5: String,
    pub size: u64,
    pub keep_forever: bool,
    pub last_user: Option<String>,
}

#[derive(Clone, Debug)]
pub struct RevisionPage {
    pub revisions: Vec<RevisionMeta>,
    pub next: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ChangesQuery<'a> {
    pub page_token: &'a str,
    pub drive_id: Option<&'a str>,
    pub all_drives: bool,
    pub include_items_from_all_drives: bool,
}

#[derive(Clone, Debug)]
pub struct Change {
    pub file_id: String,
    pub removed: bool,
    /// The file's state when the page was read, or earlier (A9).
    pub head: Option<Head>,
}

#[derive(Clone, Debug)]
pub struct ChangePage {
    pub changes: Vec<Change>,
    pub next: Option<String>,
    pub new_start: Option<String>,
}

/// The File body of a completed upload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletedFile {
    pub id: String,
    pub revision: String,
    pub md5: String,
    pub size: u64,
    pub version: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UploadReply {
    /// 200 or 201. A status reply may come without a body (A5).
    Done(Option<CompletedFile>),
    /// 308, with the bytes the server holds (the end of `Range`, plus one).
    Incomplete { received: u64 },
}

/// One `PUT` of bytes to a session.
#[derive(Debug)]
pub struct Chunk<'a> {
    pub offset: u64,
    pub total: u64,
    pub bytes: &'a [u8],
    /// Milliseconds from now in which the first of them has to leave. The adapter waits for a place
    /// in the quota, for a token and for a connection first, and if that takes longer it sends
    /// nothing and answers [`DriveError::Unsent`].
    pub leave_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DriveError {
    #[error("not found")]
    NotFound,
    /// 403 `userRateLimitExceeded` or `rateLimitExceeded`, or 429.
    #[error("rate limited")]
    RateLimited,
    #[error("server error")]
    Server,
    #[error("transport failure")]
    Transport,
    #[error("timed out")]
    Timeout,
    /// A reply that could not be read.
    #[error("unreadable reply")]
    Unreadable,
    /// A page token that no longer works.
    #[error("page token expired")]
    PageExpired,
    /// 401 or a permission 403: the grant no longer reaches the file.
    #[error("access denied")]
    Denied,
    /// Any other non-retryable 4xx.
    #[error("request refused ({0})")]
    Refused(u16),
    /// Not one byte of the content left, because it would have been too late (R24).
    #[error("not sent in time")]
    Unsent,
    /// 409: a file with this ID exists already.
    #[error("it exists already")]
    Exists,
}

impl DriveError {
    pub fn retryable(self) -> bool {
        matches!(
            self,
            Self::RateLimited | Self::Server | Self::Transport | Self::Timeout | Self::Unreadable
        )
    }
}

pub type Reply<T> = Result<T, DriveError>;

/// An adapter to one Drive. It cannot delete a file or a revision, and a pin can
/// only be set: whatever Aulora does on a live grant, it takes nothing out of a
/// file's history (D17 rule 3). Permissions are read on a linked file, and made or
/// removed only on a copy that Aulora made.
///
/// ```compile_fail,E0599
/// # use aulora_drive_sync::{Call, Drive};
/// async fn deletes<D: Drive>(drive: &D, call: &Call) {
///     let _ = drive.delete_revision(call, "file", "revision").await;
/// }
/// ```
/// ```no_run
/// # use aulora_drive_sync::{Call, Drive};
/// async fn reads<D: Drive>(drive: &D, call: &Call) {
///     let _ = drive.revision(call, "file", "revision").await;
/// }
/// ```
pub trait Drive: Send + Sync + 'static {
    /// Every chunk before the last must be a multiple of this many bytes.
    fn chunk_multiple(&self) -> u64;

    fn about(&self, call: &Call) -> impl Future<Output = Reply<Account>> + Send;

    fn metadata(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
    ) -> impl Future<Output = Reply<Metadata>> + Send;

    fn head(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
    ) -> impl Future<Output = Reply<Head>> + Send;

    /// `files.get?alt=media`, refusing anything over `max` bytes.
    fn download(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        max: usize,
    ) -> impl Future<Output = Reply<Vec<u8>>> + Send;

    fn list_revisions(
        &self,
        call: &Call,
        file: &str,
        page: Option<&str>,
    ) -> impl Future<Output = Reply<RevisionPage>> + Send;

    /// `revisions.get` of `id,modifiedTime,md5Checksum,size,keepForever,
    /// lastModifyingUser`.
    fn revision(
        &self,
        call: &Call,
        file: &str,
        revision: &str,
    ) -> impl Future<Output = Reply<RevisionMeta>> + Send;

    /// `revisions.get?alt=media`, refusing anything over `max` bytes. Drive
    /// serves only pinned revisions (fact D).
    fn download_revision(
        &self,
        call: &Call,
        file: &str,
        revision: &str,
        max: usize,
    ) -> impl Future<Output = Reply<Vec<u8>>> + Send;

    /// `revisions.update` with `keepForever=true`. Nobody can take it back
    /// (fact E), and it says nothing of who set the flag (D17).
    fn pin_revision(
        &self,
        call: &Call,
        file: &str,
        revision: &str,
    ) -> impl Future<Output = Reply<RevisionMeta>> + Send;

    fn start_page_token(
        &self,
        call: &Call,
        drive_id: Option<&str>,
        all_drives: bool,
    ) -> impl Future<Output = Reply<String>> + Send;

    fn list_changes(
        &self,
        call: &Call,
        query: &ChangesQuery<'_>,
    ) -> impl Future<Output = Reply<ChangePage>> + Send;

    /// Open a resumable `files.update` session on the same file ID.
    fn start_upload(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        length: u64,
    ) -> impl Future<Output = Reply<SessionUri>> + Send;

    /// `session` is Aulora's own ID for the session. It is not sent.
    fn send_chunk(
        &self,
        call: &Call,
        session: &str,
        uri: &SessionUri,
        chunk: Chunk<'_>,
    ) -> impl Future<Output = Reply<UploadReply>> + Send;

    /// An empty `PUT` with `Content-Range: bytes */<total>`.
    fn upload_status(
        &self,
        call: &Call,
        session: &str,
        uri: &SessionUri,
        total: u64,
    ) -> impl Future<Output = Reply<UploadReply>> + Send;

    /// `files.generateIds` for one file.
    fn generate_id(&self, call: &Call) -> impl Future<Output = Reply<String>> + Send;

    /// Open a resumable `files.create` session. `Exists` if the ID is taken.
    fn start_create(
        &self,
        call: &Call,
        file: &NewFile<'_>,
        length: u64,
    ) -> impl Future<Output = Reply<SessionUri>> + Send;

    /// `files.update` of the name alone.
    fn rename(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        name: &str,
    ) -> impl Future<Output = Reply<()>> + Send;

    /// `permissions.list`, inherited ones included.
    fn list_permissions(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        page: Option<&str>,
    ) -> impl Future<Output = Reply<PermissionPage>> + Send;

    /// `permissions.create` with `sendNotificationEmail=false`.
    fn grant(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        grant: &Grant<'_>,
    ) -> impl Future<Output = Reply<Permission>> + Send;

    /// `permissions.delete`. `NotFound` if it is gone already.
    fn revoke(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        permission: &str,
    ) -> impl Future<Output = Reply<()>> + Send;
}
