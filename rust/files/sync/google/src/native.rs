//! Google Docs, Sheets and Slides. They have no bytes of their own, so the sync engine
//! never touches them. All that is done with one here is to look at it and to have Google
//! write a copy in another format. **Nothing in this file changes anything in Drive.**
use crate::{
    GoogleDrive,
    http::{self, Method, Request},
    wire,
};
use aulora_drive_sync::{Call, Reply};

const FIELDS: &str =
    "id,name,driveId,trashed,mimeType,modifiedTime,capabilities(canDownload,canModifyContent)";
/// Google exports nothing larger ([files.export][export]).
///
/// [export]: https://developers.google.com/workspace/drive/api/reference/rest/v3/files/export
pub const MOST_EXPORT: usize = 10 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Native {
    pub name: String,
    /// `application/vnd.google-apps.document` and the like.
    pub mime: String,
    /// When its content last changed, as Google writes it (RFC 3339).
    pub modified: String,
    pub trashed: bool,
    pub drive_id: Option<String>,
    /// False if its owner doesn't let this person copy it.
    pub can_download: bool,
    pub can_edit: bool,
}

impl GoogleDrive {
    pub async fn native(&self, call: &Call, file: &str) -> Reply<Native> {
        let request = Request::new("files.get", Method::GET, self.files(file, ""))
            .of(file)
            .query("fields", FIELDS);
        let found: wire::File = self.json(call, Self::all_drives(request, true)).await?;
        found.native()
    }

    /// Google's own conversion into this type. Two exports of the same document aren't the
    /// same bytes. This method has no `supportsAllDrives`.
    pub async fn export(&self, call: &Call, file: &str, mime: &str) -> Reply<Vec<u8>> {
        let path = format!("/drive/v3/files/{}/export", http::segment(file));
        let request = Request::new("files.export", Method::GET, path)
            .of(file)
            .query("mimeType", mime);
        self.media(call, request, MOST_EXPORT).await
    }
}
