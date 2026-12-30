//! An S3-compatible store: `rusty-s3` signs, `reqwest` sends.

use crate::{ObjectStore, StoreError};
use reqwest::{Response, StatusCode};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle, actions::ListObjectsV2};
use std::{collections::HashSet, time::Duration};

const SIGNED_FOR: Duration = Duration::from_secs(60);
/// A delete runs while the backup lock is held.
const DELETE_WITHIN: Duration = Duration::from_secs(10);

pub struct S3 {
    bucket: Bucket,
    credentials: Credentials,
    client: reqwest::Client,
    /// For uploads. A store that refuses one may close the connection without
    /// reading the body, so these connections are never reused.
    uploader: reqwest::Client,
}

/// Why a request failed, with every cause. The error alone only says "error sending request".
/// **Never with the URL**, which reqwest puts into its text and which can carry a signature.
pub fn why_failed(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut why = error.to_string();
    let mut next = std::error::Error::source(&error);
    while let Some(cause) = next {
        let text = cause.to_string();
        // A cause can be one of reqwest's errors too, and its URL can't be taken out.
        if !text.contains("://") {
            why.push_str(": ");
            why.push_str(&text);
        }
        next = cause.source();
    }
    why
}

fn failed(error: reqwest::Error) -> StoreError {
    StoreError::Failed(why_failed(error))
}

fn status(response: &Response) -> Result<(), StoreError> {
    if response.status().is_success() {
        Ok(())
    } else {
        Err(StoreError::Failed(format!(
            "status {}",
            response.status().as_u16()
        )))
    }
}

/// `TooLarge` beyond `max` bytes.
async fn body(mut response: Response, max: usize) -> Result<Vec<u8>, StoreError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if bytes.len() + chunk.len() > max {
            return Err(StoreError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
}

impl S3 {
    pub fn new(
        endpoint: &str,
        bucket: &str,
        region: &str,
        key_id: &str,
        secret: &str,
    ) -> Result<Self, StoreError> {
        let endpoint = endpoint
            .parse()
            .map_err(|_| StoreError::Failed("invalid endpoint".into()))?;
        let bucket = Bucket::new(
            endpoint,
            UrlStyle::Path,
            bucket.to_owned(),
            region.to_owned(),
        )
        .map_err(|_| StoreError::Failed("invalid bucket".into()))?;
        let client = builder().build().map_err(failed)?;
        let uploader = builder()
            .pool_max_idle_per_host(0)
            .build()
            .map_err(failed)?;
        Ok(Self {
            bucket,
            credentials: Credentials::new(key_id, secret),
            client,
            uploader,
        })
    }

    async fn page(
        &self,
        prefix: &str,
        continuation: Option<String>,
    ) -> Result<(Vec<String>, Option<String>), StoreError> {
        let mut action = self.bucket.list_objects_v2(Some(&self.credentials));
        action.query_mut().insert("prefix", prefix.to_owned());
        if let Some(continuation) = continuation {
            action
                .query_mut()
                .insert("continuation-token", continuation);
        }
        let response = self
            .client
            .get(action.sign(SIGNED_FOR))
            .send()
            .await
            .map_err(failed)?;
        status(&response)?;
        let body = response.text().await.map_err(failed)?;
        let parsed = ListObjectsV2::parse_response(&body)
            .map_err(|_| StoreError::Failed("unreadable listing".into()))?;
        // The parser has already decoded them.
        let keys = parsed.contents.into_iter().map(|o| o.key).collect();
        Ok((keys, parsed.next_continuation_token))
    }
}

impl ObjectStore for S3 {
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), StoreError> {
        let mut action = self.bucket.put_object(Some(&self.credentials), key);
        // Signed, so that the condition cannot be dropped on the way.
        action.headers_mut().insert("if-none-match", "*");
        let response = self
            .uploader
            .put(action.sign(SIGNED_FOR))
            .header("if-none-match", "*")
            .body(bytes)
            .send()
            .await
            .map_err(failed)?;
        if response.status() == StatusCode::PRECONDITION_FAILED {
            return Err(StoreError::Exists);
        }
        status(&response)
    }

    async fn get(&self, key: &str, max: usize) -> Result<Option<Vec<u8>>, StoreError> {
        let url = self
            .bucket
            .get_object(Some(&self.credentials), key)
            .sign(SIGNED_FOR);
        let response = self.client.get(url).send().await.map_err(failed)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        status(&response)?;
        body(response, max).await.map(Some)
    }

    async fn get_part(
        &self,
        key: &str,
        from: usize,
        length: usize,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        let url = self
            .bucket
            .get_object(Some(&self.credentials), key)
            .sign(SIGNED_FOR);
        let last = (from + length).saturating_sub(1);
        let asked = self.client.get(url);
        let asked = asked.header("range", format!("bytes={from}-{last}"));
        let response = asked.send().await.map_err(failed)?;
        match response.status() {
            StatusCode::NOT_FOUND => Ok(None),
            // It ends before that.
            StatusCode::RANGE_NOT_SATISFIABLE => Ok(Some(Vec::new())),
            StatusCode::PARTIAL_CONTENT => body(response, length).await.map(Some),
            other => Err(StoreError::Failed(format!("status {}", other.as_u16()))),
        }
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let url = self
            .bucket
            .delete_object(Some(&self.credentials), key)
            .sign(SIGNED_FOR);
        let response = self
            .client
            .delete(url)
            .timeout(DELETE_WITHIN)
            .send()
            .await
            .map_err(failed)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        status(&response)
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        let (mut keys, mut continuation) = self.page(prefix, None).await?;
        let mut seen = HashSet::new();
        while let Some(next) = continuation {
            // A store that repeats a cursor would be followed forever.
            if !seen.insert(next.clone()) {
                return Err(StoreError::Failed("listing cursor repeated".into()));
            }
            let (more, following) = self.page(prefix, Some(next)).await?;
            keys.extend(more);
            continuation = following;
        }
        Ok(keys)
    }
}
