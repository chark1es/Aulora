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
use bytes::Bytes;
use http_body::{Body, Frame, SizeHint};
use std::{
    pin::Pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll},
    time::Duration,
};
use tokio::time::{Instant, timeout_at};

/// The completion body is a handful of fields.
const MOST_BODY: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
#[error("too late to send this")]
struct TooLate;

/// When the content left. Nothing in it if it was refused then.
type Left = Arc<OnceLock<Option<Instant>>>;

/// Content that is asked for once there is a connection to send it on, and is refused if that is
/// after `by`. Then the connection ends, and Google has none of it.
struct Leaving {
    bytes: Option<Bytes>,
    by: Option<Instant>,
    left: Left,
}

impl Body for Leaving {
    type Data = Bytes;
    type Error = TooLate;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, TooLate>>> {
        let Some(bytes) = self.bytes.take() else {
            return Poll::Ready(None);
        };
        let now = Instant::now();
        let late = self.by.is_some_and(|by| now > by);
        let _ = self.left.set((!late).then_some(now));
        Poll::Ready(Some(match late {
            true => Err(TooLate),
            false => Ok(Frame::data(bytes)),
        }))
    }

    fn is_end_stream(&self) -> bool {
        self.bytes.is_none()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.bytes.as_ref().map_or(0, |b| b.len() as u64))
    }
}

/// One `PUT` to a session.
struct Put<'a> {
    method: &'static str,
    range: String,
    bytes: &'a [u8],
    total: u64,
    leave_ms: Option<i64>,
}

fn millis(ms: i64) -> Duration {
    Duration::from_millis(u64::try_from(ms).unwrap_or(0))
}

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
        let put = Put {
            method,
            range,
            bytes: chunk.bytes,
            total: chunk.total,
            leave_ms: chunk.leave_ms,
        };
        self.put(call, uri, put).await
    }

    /// An empty `PUT` asks how much the session holds.
    pub(crate) async fn put_status(
        &self,
        call: &Call,
        uri: &SessionUri,
        total: u64,
    ) -> Reply<UploadReply> {
        let put = Put {
            method: "upload status",
            range: format!("bytes */{total}"),
            bytes: &[],
            total,
            leave_ms: None,
        };
        self.put(call, uri, put).await
    }

    /// One `PUT`, on a connection of its own that ends with it. It is made once: a
    /// 401 on bytes is the engine's to look into with a status query, like any
    /// other answer that does not say what arrived.
    async fn put(&self, call: &Call, uri: &SessionUri, put: Put<'_>) -> Reply<UploadReply> {
        if !self.is_ours(&uri.0) {
            return Err(DriveError::Refused(400));
        }
        let started = Instant::now();
        let until = started + millis(call.timeout_ms);
        let by = put.leave_ms.map(|ms| started + millis(ms));
        let left = Left::default();
        let mut status = None;
        let reply = timeout_at(until, async {
            // Whatever has to be waited for comes out of the time that the content has to leave.
            let wait = by.map_or(until, |by| by.min(until));
            let slot = self.quota.enter(&call.grant, wait).await;
            let _slot = slot.ok_or(match by {
                Some(_) => DriveError::Unsent,
                None => DriveError::RateLimited,
            })?;
            let token = timeout_at(wait, self.token(call, None)).await;
            let token = token.map_err(|_| match by {
                Some(_) => DriveError::Unsent,
                None => DriveError::Timeout,
            })??;
            let answer = self.put_once(uri, &put, &token, (by, &left)).await;
            if left.get() == Some(&None) {
                return Err(DriveError::Unsent);
            }
            let mut answer = answer?;
            if answer.status == 401 && put.bytes.is_empty() {
                let token = self.token(call, Some(&token)).await?;
                answer = self.put_once(uri, &put, &token, (by, &left)).await?;
            }
            status = Some(answer.status);
            match answer.status {
                200 | 201 => {
                    self.quota.answered(&call.grant);
                    Ok(UploadReply::Done(completed(answer).await))
                }
                308 => held(&answer, put.total),
                _ => Err(self.refused(call, answer, false).await),
            }
        })
        .await
        .unwrap_or(Err(DriveError::Timeout));
        self.trace.record(Event {
            method: put.method,
            // The session's address is no file ID, and no log's business.
            file: None,
            grant: call.grant.clone(),
            shared_drive: call.shared_drive.clone(),
            // Said when the session was opened.
            all_drives: false,
            status,
            outcome: outcome(&reply),
            took: started.elapsed(),
            left: left.get().copied().flatten().map(|at| at - started),
        });
        reply
    }

    async fn put_once(
        &self,
        uri: &SessionUri,
        put: &Put<'_>,
        token: &AccessToken,
        (by, left): (Option<Instant>, &Left),
    ) -> Reply<Answer> {
        let body = match put.bytes.is_empty() {
            true => reqwest::Body::from(Vec::<u8>::new()),
            false => reqwest::Body::wrap(Leaving {
                bytes: Some(Bytes::copy_from_slice(put.bytes)),
                by,
                left: left.clone(),
            }),
        };
        let response = self
            .uploads
            .put(&uri.0)
            .bearer_auth(&token.0)
            .header("content-length", put.bytes.len().to_string())
            .header("content-range", &put.range)
            .body(body)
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
    use super::*;

    fn leaving(by: Option<Instant>) -> (Result<Option<Bytes>, TooLate>, Option<Option<Instant>>) {
        let left = Left::default();
        let mut body = Leaving {
            bytes: Some(Bytes::from_static(b"synthetic-U")),
            by,
            left: left.clone(),
        };
        assert_eq!(body.size_hint().exact(), Some(11));
        let mut context = Context::from_waker(std::task::Waker::noop());
        let Poll::Ready(frame) = Pin::new(&mut body).poll_frame(&mut context) else {
            panic!("it is there");
        };
        let frame = frame.transpose();
        assert!(body.is_end_stream());
        let bytes = frame.map(|frame| frame.and_then(|frame| frame.into_data().ok()));
        (bytes, left.get().copied())
    }

    #[tokio::test(start_paused = true)]
    async fn content_leaves_in_time_or_not_at_all() {
        let by = Instant::now() + Duration::from_secs(2);
        let (sent, left) = leaving(Some(by));
        assert_eq!(sent.unwrap().unwrap(), &b"synthetic-U"[..]);
        assert_eq!(left, Some(Some(Instant::now())));
        // A connection can take longer than that.
        tokio::time::advance(Duration::from_millis(2_001)).await;
        let (sent, left) = leaving(Some(by));
        assert!(sent.is_err());
        assert_eq!(left, Some(None));
        assert!(leaving(None).0.is_ok());
    }

    #[test]
    fn a_range_is_read_from_its_start_or_not_at_all() {
        assert_eq!(received("bytes=0-42"), Some(43));
        assert_eq!(received("bytes=5-42"), None);
        assert_eq!(received("0-42"), None);
        assert_eq!(received("bytes=0-18446744073709551615"), None);
    }
}
