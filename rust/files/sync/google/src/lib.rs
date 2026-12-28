//! Google Drive API v3 behind the engine's [`Drive`] trait, for grants with the
//! `drive.file` scope and no other.
//!
//! - No request is made twice here. Retries, their budget and their backoff are the
//!   engine's, which journals them. The one exception is an expired access token,
//!   refreshed once.
//! - Nothing logs a token, a session URI, an address or a name. See [`Trace`].
//! - Google Docs, Sheets and Slides are only looked at and exported, see [`Native`].
//! - There is no `drives.list`, no delete of a file or a revision, and no way to
//!   take a pin back.

mod editors;
mod error;
mod http;
mod native;
mod quota;
mod trace;
mod upload;
mod wire;

pub use editors::undone;
pub use native::{MOST_EXPORT, Native};
pub use quota::Quota;
pub use trace::{Event, NoTrace, Trace};

use aulora_drive_sync::{
    Account, Call, ChangePage, ChangesQuery, Chunk, Drive, DriveError, Grant, Head, Metadata,
    NewFile, Permission, PermissionPage, Reply, RevisionMeta, RevisionPage, SessionUri,
    UploadReply,
};
use http::{Method, Request};
use serde_json::json;
use std::{fmt, pin::Pin, sync::Arc};

/// Every chunk before the last is a multiple of this ([Upload file data][up]).
///
/// [up]: https://developers.google.com/workspace/drive/api/guides/manage-uploads
pub const CHUNK_MULTIPLE: u64 = 256 * 1024;

const HEAD: &str = "id,headRevisionId,md5Checksum,size,version";
const METADATA: &str = "id,name,driveId,trashed,mimeType,capabilities(canModifyContent,canShare)";
const REVISION: &str =
    "id,modifiedTime,md5Checksum,size,keepForever,lastModifyingUser(permissionId)";
const PERMISSION: &str = "id,type,emailAddress,domain,role,expirationTime,allowFileDiscovery,\
     deleted,permissionDetails(inherited)";

/// An access token, which nothing prints.
#[derive(Clone)]
pub struct AccessToken(pub String);

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccessToken(<redacted>)")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    /// The grant was revoked, or is not known.
    #[error("the grant gives no access")]
    Revoked,
    #[error("the token endpoint did not answer")]
    Unavailable,
}

pub type TokenReply<'a> =
    Pin<Box<dyn Future<Output = Result<AccessToken, TokenError>> + Send + 'a>>;

/// The server's grant store: it keeps refresh tokens encrypted and hands out
/// access tokens by the engine's opaque reference.
pub trait Tokens: Send + Sync + 'static {
    /// A token for the grant. `rejected` is one that Google has just refused, so
    /// the same one is not to come back.
    fn access<'a>(&'a self, grant: &'a str, rejected: Option<&'a AccessToken>) -> TokenReply<'a>;
}

/// Where the API is. Only tests have it somewhere else than Google.
#[derive(Clone, Debug)]
pub struct Endpoint {
    /// Scheme, host and port, without a slash at the end.
    pub origin: String,
}

const GOOGLE: &str = "https://www.googleapis.com";

impl Default for Endpoint {
    fn default() -> Self {
        Self {
            origin: GOOGLE.into(),
        }
    }
}

impl Endpoint {
    /// A stand-in is all of Google in one place.
    fn of(&self, service: http::Service) -> &str {
        match service {
            http::Service::Docs if self.origin == GOOGLE => "https://docs.googleapis.com",
            http::Service::Sheets if self.origin == GOOGLE => "https://sheets.googleapis.com",
            http::Service::Slides if self.origin == GOOGLE => "https://slides.googleapis.com",
            _ => &self.origin,
        }
    }
}

pub struct GoogleDrive {
    endpoint: Endpoint,
    /// For everything but bytes sent to a session.
    client: reqwest::Client,
    /// Keeps no connection, so that no byte of an upload is ever sent again on a
    /// new one behind the engine's back.
    uploads: reqwest::Client,
    tokens: Arc<dyn Tokens>,
    quota: Quota,
    trace: Arc<dyn Trace>,
}

impl GoogleDrive {
    pub fn new(
        endpoint: Endpoint,
        tokens: Arc<dyn Tokens>,
        quota: Quota,
        trace: Arc<dyn Trace>,
    ) -> Result<Self, reqwest::Error> {
        let builder = || {
            reqwest::Client::builder()
                // 308 means "go on" here (fact O), and a token follows no redirect.
                .redirect(reqwest::redirect::Policy::none())
                // Closing the connection is what enforces a deadline (R0).
                .http1_only()
                // Whether to ask again is the engine's to say, never this client's.
                .retry(reqwest::retry::never())
                .user_agent("aulora-drive")
        };
        Ok(Self {
            endpoint,
            client: builder().build()?,
            uploads: builder().pool_max_idle_per_host(0).build()?,
            tokens,
            quota,
            trace,
        })
    }

    fn files(&self, file: &str, rest: &str) -> String {
        format!("/drive/v3/files/{}{rest}", http::segment(file))
    }

    fn all_drives(request: Request, all_drives: bool) -> Request {
        match all_drives {
            true => request.query("supportsAllDrives", "true"),
            false => request,
        }
    }
}

impl Drive for GoogleDrive {
    fn chunk_multiple(&self) -> u64 {
        CHUNK_MULTIPLE
    }

    async fn about(&self, call: &Call) -> Reply<Account> {
        let request = Request::new("about.get", Method::GET, "/drive/v3/about")
            .query("fields", "user(permissionId,emailAddress)");
        let about: wire::About = self.json(call, request).await?;
        about.account()
    }

    async fn metadata(&self, call: &Call, file: &str, all_drives: bool) -> Reply<Metadata> {
        let request = Request::new("files.get", Method::GET, self.files(file, ""))
            .of(file)
            .query("fields", METADATA);
        let request = Self::all_drives(request, all_drives);
        let found: wire::File = self.json(call, request).await?;
        found.metadata()
    }

    async fn head(&self, call: &Call, file: &str, all_drives: bool) -> Reply<Head> {
        let request = Request::new("files.get", Method::GET, self.files(file, ""))
            .of(file)
            .query("fields", HEAD);
        let request = Self::all_drives(request, all_drives);
        let found: wire::File = self.json(call, request).await?;
        found.head().ok_or(DriveError::Unreadable)
    }

    async fn download(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        max: usize,
    ) -> Reply<Vec<u8>> {
        let request = Request::new("files.get media", Method::GET, self.files(file, ""))
            .of(file)
            .query("alt", "media");
        self.media(call, Self::all_drives(request, all_drives), max)
            .await
    }

    async fn list_revisions(
        &self,
        call: &Call,
        file: &str,
        page: Option<&str>,
    ) -> Reply<RevisionPage> {
        // No `supportsAllDrives` exists for any revision method (fact T).
        let fields = format!("nextPageToken,revisions({REVISION})");
        let request = Request::new(
            "revisions.list",
            Method::GET,
            self.files(file, "/revisions"),
        )
        .of(file)
        .query("fields", fields)
        .query("pageSize", "1000")
        .page(page);
        let found: wire::Revisions = self.json(call, request).await?;
        found.page()
    }

    async fn revision(&self, call: &Call, file: &str, revision: &str) -> Reply<RevisionMeta> {
        let path = self.files(file, &format!("/revisions/{}", http::segment(revision)));
        let request = Request::new("revisions.get", Method::GET, path)
            .of(file)
            .query("fields", REVISION);
        let found: wire::Revision = self.json(call, request).await?;
        found.meta()
    }

    async fn download_revision(
        &self,
        call: &Call,
        file: &str,
        revision: &str,
        max: usize,
    ) -> Reply<Vec<u8>> {
        let path = self.files(file, &format!("/revisions/{}", http::segment(revision)));
        let request = Request::new("revisions.get media", Method::GET, path)
            .of(file)
            .query("alt", "media");
        self.media(call, request, max).await
    }

    async fn pin_revision(&self, call: &Call, file: &str, revision: &str) -> Reply<RevisionMeta> {
        let path = self.files(file, &format!("/revisions/{}", http::segment(revision)));
        let request = Request::new("revisions.update", Method::PATCH, path)
            .of(file)
            .query("fields", REVISION)
            // Never false: Drive refuses it, and Aulora never asks (fact E).
            .body(json!({ "keepForever": true }));
        let found: wire::Revision = self.json(call, request).await?;
        found.meta()
    }

    async fn start_page_token(
        &self,
        call: &Call,
        drive_id: Option<&str>,
        all_drives: bool,
    ) -> Reply<String> {
        let path = "/drive/v3/changes/startPageToken";
        let mut request = Request::new("changes.getStartPageToken", Method::GET, path)
            .query("fields", "startPageToken");
        if let Some(drive) = drive_id {
            request = request.query("driveId", drive);
        }
        let request = Self::all_drives(request, all_drives);
        let found: wire::StartToken = self.json(call, request).await?;
        found.start_page_token.ok_or(DriveError::Unreadable)
    }

    async fn list_changes(&self, call: &Call, query: &ChangesQuery<'_>) -> Reply<ChangePage> {
        let fields = "nextPageToken,newStartPageToken,changes(changeType,fileId,removed,\
             file(id,headRevisionId,md5Checksum,size,version))";
        let mut request = Request::new("changes.list", Method::GET, "/drive/v3/changes")
            .query("fields", fields)
            .query("pageSize", "1000")
            .query("spaces", "drive")
            .query("includeRemoved", "true")
            .page(Some(query.page_token));
        if let Some(drive) = query.drive_id {
            request = request.query("driveId", drive);
        }
        if query.include_items_from_all_drives {
            request = request.query("includeItemsFromAllDrives", "true");
        }
        let request = Self::all_drives(request, query.all_drives);
        let found: wire::Changes = self.json(call, request).await?;
        found.page()
    }

    async fn start_upload(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        length: u64,
    ) -> Reply<SessionUri> {
        let path = format!("/upload/drive/v3/files/{}", http::segment(file));
        let request = Request::new("files.update", Method::PATCH, path)
            .of(file)
            .query("uploadType", "resumable")
            .query("fields", HEAD)
            .header("X-Upload-Content-Length", length.to_string())
            // The bytes alone change: no name, type or time (fact W).
            .body(json!({}));
        self.session(call, Self::all_drives(request, all_drives))
            .await
    }

    async fn send_chunk(
        &self,
        call: &Call,
        _session: &str,
        uri: &SessionUri,
        chunk: Chunk<'_>,
    ) -> Reply<UploadReply> {
        self.put_chunk(call, uri, &chunk).await
    }

    async fn upload_status(
        &self,
        call: &Call,
        _session: &str,
        uri: &SessionUri,
        total: u64,
    ) -> Reply<UploadReply> {
        self.put_status(call, uri, total).await
    }

    async fn generate_id(&self, call: &Call) -> Reply<String> {
        let request = Request::new(
            "files.generateIds",
            Method::GET,
            "/drive/v3/files/generateIds",
        )
        .query("count", "1")
        .query("space", "drive")
        .query("type", "files")
        .query("fields", "ids");
        let found: wire::Ids = self.json(call, request).await?;
        found.ids.into_iter().next().ok_or(DriveError::Unreadable)
    }

    async fn start_create(
        &self,
        call: &Call,
        file: &NewFile<'_>,
        length: u64,
    ) -> Reply<SessionUri> {
        let request = Request::new("files.create", Method::POST, "/upload/drive/v3/files")
            .of(file.id)
            .query("uploadType", "resumable")
            // A Workspace may share new files with a whole domain by default.
            .query("ignoreDefaultVisibility", "true")
            .query("fields", HEAD)
            .header("X-Upload-Content-Length", length.to_string())
            // No parent: it goes to the holder's own Drive.
            .body(json!({ "id": file.id, "name": file.name }));
        self.session(call, request).await
    }

    async fn rename(&self, call: &Call, file: &str, all_drives: bool, name: &str) -> Reply<()> {
        let request = Request::new("files.update", Method::PATCH, self.files(file, ""))
            .of(file)
            .query("fields", "id")
            .body(json!({ "name": name }));
        let request = Self::all_drives(request, all_drives);
        self.json::<wire::File>(call, request).await.map(drop)
    }

    async fn list_permissions(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        page: Option<&str>,
    ) -> Reply<PermissionPage> {
        let path = self.files(file, "/permissions");
        let request = Request::new("permissions.list", Method::GET, path)
            .of(file)
            .query("fields", format!("nextPageToken,permissions({PERMISSION})"))
            .query("pageSize", "100")
            .page(page);
        let request = Self::all_drives(request, all_drives);
        let found: wire::Permissions = self.json(call, request).await?;
        found.page()
    }

    async fn grant(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        grant: &Grant<'_>,
    ) -> Reply<Permission> {
        let path = self.files(file, "/permissions");
        let request = Request::new("permissions.create", Method::POST, path)
            .of(file)
            .query("fields", PERMISSION)
            .query("sendNotificationEmail", "false")
            .body(wire::grant(grant)?);
        let request = Self::all_drives(request, all_drives);
        let found: wire::Permission = self.json(call, request).await?;
        found.permission().ok_or(DriveError::Unreadable)
    }

    async fn revoke(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        permission: &str,
    ) -> Reply<()> {
        let path = self.files(file, &format!("/permissions/{}", http::segment(permission)));
        let request = Request::new("permissions.delete", Method::DELETE, path).of(file);
        self.done(call, Self::all_drives(request, all_drives)).await
    }
}
