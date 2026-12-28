//! Resumable uploads ([Upload file data][up]). A session's address is as good as a
//! token: it is checked before anything is sent to it, and never written down here.
//!
//! [up]: https://developers.google.com/workspace/drive/api/guides/manage-uploads

use crate::{
    AccessToken, GoogleDrive, error,
    http::{Answer, Request, outcome, read_up_to},
    trace::Event,
    wire,
};
use aulora_drive_sync::{Call, Chunk, DriveError, Reply, SessionUri, UploadReply};
use std::time::Duration;
use tokio::time::Instant;

/// The completion body is a handful of fields.
const MOST_BODY: usize = 64 * 1024;

impl GoogleDrive {
    /// Open a session, whose address comes in a header.
    pub(crate) async fn session(&self, call: &Call, request: Request) -> Reply<SessionUri> {
        let read = |answer: Answer| async move {
            let location = answer.response.headers().get("location");
            let location = location.and_then(|v| v.to_str().ok());
            let uri = location.ok_or(DriveError::Unreadable)?;
            match self.is_ours(uri) {
                true => Ok(SessionUri(uri.to_owned())),
                false => Err(DriveError::Unreadable),
            }
        };
        self.send(call, request, read).await
    }

    /// A token and a file's bytes go to the API's own origin and nowhere else.
    fn is_ours(&self, uri: &str) -> bool {
        let rest = uri.strip_prefix(self.endpoint.origin.as_str());
        rest.is_some_and(|rest| rest.starts_with("/upload/drive/v3/files"))
    }

    pub(crate) async fn put_chunk(
        &self,
        call: &Call,
        uri: &SessionUri,
        chunk: &Chunk<'_>,
    ) -> Reply<UploadReply> {
        let end = chunk.offset + chunk.bytes.len() as u64;
        if chunk.bytes.is_empty() || end > chunk.total {
            return Err(DriveError::Refused(400));
        }
        let range = format!("bytes {}-{}/{}", chunk.offset, end - 1, chunk.total);
        let method = match end == chunk.total {
            true => "upload final chunk",
            false => "upload chunk",
        };
        self.put(call, uri, (method, range), chunk.bytes, chunk.total)
            .await
    }

    /// An empty `PUT` asks how much the session holds.
    pub(crate) async fn put_status(
        &self,
        call: &Call,
        uri: &SessionUri,
        total: u64,
    ) -> Reply<UploadReply> {
        let range = format!("bytes */{total}");
        self.put(call, uri, ("upload status", range), &[], total)
            .await
    }

    /// One `PUT`, on a connection of its own that ends with it. It is made once: a
    /// 401 on bytes is the engine's to look into with a status query, like any
    /// other answer that does not say what arrived.
    async fn put(
        &self,
        call: &Call,
        uri: &SessionUri,
        (method, range): (&'static str, String),
        bytes: &[u8],
        total: u64,
    ) -> Reply<UploadReply> {
        if !self.is_ours(&uri.0) {
            return Err(DriveError::Refused(400));
        }
        let started = Instant::now();
        let until = started + Duration::from_millis(u64::try_from(call.timeout_ms).unwrap_or(0));
        let mut status = None;
        let reply = tokio::time::timeout_at(until, async {
            let _slot = self
                .quota
                .enter(&call.grant, until)
                .await
                .ok_or(DriveError::RateLimited)?;
            let token = self.token(call, None).await?;
            let mut answer = self.put_once(uri, &range, bytes, &token).await?;
            if answer.status == 401 && bytes.is_empty() {
                let token = self.token(call, Some(&token)).await?;
                answer = self.put_once(uri, &range, bytes, &token).await?;
            }
            status = Some(answer.status);
            match answer.status {
                200 | 201 => {
                    self.quota.answered(&call.grant);
                    Ok(UploadReply::Done(completed(answer).await))
                }
                308 => held(&answer, total),
                _ => Err(self.refused(call, answer, false).await),
            }
        })
        .await
        .unwrap_or(Err(DriveError::Timeout));
        self.trace.record(Event {
            method,
            // The session's address is no file ID, and no log's business.
            file: None,
            grant: call.grant.clone(),
            shared_drive: call.shared_drive.clone(),
            // Said when the session was opened.
            all_drives: false,
            status,
            outcome: outcome(&reply),
            took: started.elapsed(),
        });
        reply
    }

    async fn put_once(
        &self,
        uri: &SessionUri,
        range: &str,
        bytes: &[u8],
        token: &AccessToken,
    ) -> Reply<Answer> {
        let response = self
            .uploads
            .put(&uri.0)
            .bearer_auth(&token.0)
            .header("content-length", bytes.len().to_string())
            .header("content-range", range)
            .body(bytes.to_vec())
            .send()
            .await
            .map_err(|e| error::failed(&e))?;
        Ok(Answer {
            status: response.status().as_u16(),
            response,
        })
    }
}

/// What a 2xx says of the file. The upload is complete whatever the body holds, and
/// a body that lacks a field says nothing at all (K2, K4).
async fn completed(answer: Answer) -> Option<aulora_drive_sync::CompletedFile> {
    let body = read_up_to(answer.response, MOST_BODY).await.ok()?;
    serde_json::from_slice::<wire::File>(&body)
        .ok()?
        .completed()
}

/// `Range: bytes=0-N` says that N+1 bytes are there. No header says that none is.
fn held(answer: &Answer, total: u64) -> Reply<UploadReply> {
    let Some(range) = answer.response.headers().get("range") else {
        return Ok(UploadReply::Incomplete { received: 0 });
    };
    let received = range.to_str().ok().and_then(received);
    match received.filter(|n| *n <= total) {
        Some(received) => Ok(UploadReply::Incomplete { received }),
        None => Err(DriveError::Unreadable),
    }
}

fn received(range: &str) -> Option<u64> {
    let last: u64 = range.strip_prefix("bytes=0-")?.parse().ok()?;
    last.checked_add(1)
}

#[cfg(test)]
mod tests {
    use super::received;

    #[test]
    fn a_range_is_read_from_its_start_or_not_at_all() {
        assert_eq!(received("bytes=0-42"), Some(43));
        assert_eq!(received("bytes=5-42"), None);
        assert_eq!(received("0-42"), None);
        assert_eq!(received("bytes=0-18446744073709551615"), None);
    }
}
