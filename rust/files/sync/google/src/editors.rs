//! Google Docs, Sheets and Slides through their own APIs, for a person who edits one. The
//! engine has nothing to do with this. Like everything here a write is sent once, and
//! whoever sent it finds out what became of it if no answer comes: see [`undone`].
use crate::{
    GoogleDrive,
    http::{self, Method, Request, Service},
};
use aulora_drive_sync::{Call, DriveError, Reply};
use serde::Deserialize;
use serde_json::Value;

/// A document at Google's limit of about a million letters, with a style for each few.
const MOST: usize = 96 * 1024 * 1024;

/// Whether nothing at all came of a write that ended like this. Anything else, such as no
/// answer or a server's error, can hide a success.
pub fn undone(error: DriveError) -> bool {
    matches!(
        error,
        DriveError::Denied
            | DriveError::NotFound
            | DriveError::RateLimited
            | DriveError::Refused(_)
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Written {
    write_control: Option<Control>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Control {
    required_revision_id: Option<String>,
}

fn spreadsheet(file: &str, rest: &str) -> String {
    format!("/v4/spreadsheets/{}{rest}", http::segment(file))
}

fn presentation(file: &str, rest: &str) -> String {
    format!("/v1/presentations/{}{rest}", http::segment(file))
}

fn document(file: &str, rest: &str) -> String {
    format!("/v1/documents/{}{rest}", http::segment(file))
}

impl GoogleDrive {
    /// All tabs of a document, as JSON. For somebody who may edit it, suggestions are part
    /// of the text, because Google counts places like that.
    pub async fn document(&self, call: &Call, file: &str) -> Reply<Vec<u8>> {
        let request = Request::new("documents.get", Method::GET, document(file, ""))
            .at(Service::Docs)
            .of(file)
            .query("includeTabsContent", "true")
            .query("suggestionsViewMode", "DEFAULT_FOR_CURRENT_ACCESS");
        self.media(call, request, MOST).await
    }

    /// What the mask names, and of cells only those in the ranges.
    pub async fn spreadsheet(
        &self,
        call: &Call,
        file: &str,
        ranges: &[String],
        fields: &str,
    ) -> Reply<Vec<u8>> {
        let mut request = Request::new("spreadsheets.get", Method::GET, spreadsheet(file, ""))
            .at(Service::Sheets)
            .of(file)
            .query("fields", fields);
        for range in ranges {
            request = request.query("ranges", range);
        }
        self.media(call, request, MOST).await
    }

    /// Makes all requests in the body, or none. There is no revision to name: whoever
    /// writes last wins.
    pub async fn change_spreadsheet(&self, call: &Call, file: &str, body: &Value) -> Reply<()> {
        let path = spreadsheet(file, ":batchUpdate");
        let request = Request::new("spreadsheets.batchUpdate", Method::POST, path)
            .at(Service::Sheets)
            .of(file)
            .once()
            .body(body.clone());
        self.done(call, request).await
    }

    /// What the mask names of a presentation.
    pub async fn presentation(&self, call: &Call, file: &str, fields: &str) -> Reply<Vec<u8>> {
        let request = Request::new("presentations.get", Method::GET, presentation(file, ""))
            .at(Service::Slides)
            .of(file)
            .query("fields", fields);
        self.media(call, request, MOST).await
    }

    /// Makes all requests in the body, or none. Gives the revision after it.
    pub async fn change_presentation(
        &self,
        call: &Call,
        file: &str,
        body: &Value,
    ) -> Reply<Option<String>> {
        let path = presentation(file, ":batchUpdate");
        let request = Request::new("presentations.batchUpdate", Method::POST, path)
            .at(Service::Slides)
            .of(file)
            .once()
            .body(body.clone());
        let written: Written = self.json(call, request).await?;
        Ok(written
            .write_control
            .and_then(|control| control.required_revision_id))
    }

    /// Makes all requests in the body, or none. Gives the revision after it, if Google
    /// says so.
    pub async fn change_document(
        &self,
        call: &Call,
        file: &str,
        body: &Value,
    ) -> Reply<Option<String>> {
        let path = document(file, ":batchUpdate");
        let request = Request::new("documents.batchUpdate", Method::POST, path)
            .at(Service::Docs)
            .of(file)
            .once()
            .body(body.clone());
        let written: Written = self.json(call, request).await?;
        Ok(written
            .write_control
            .and_then(|control| control.required_revision_id))
    }
}
