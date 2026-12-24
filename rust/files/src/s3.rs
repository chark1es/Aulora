//! An S3-compatible store: `rusty-s3` signs, `reqwest` sends.

use crate::{ObjectStore, StoreError};
use reqwest::{Response, StatusCode};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle, actions::ListObjectsV2};
use std::time::Duration;

const SIGNED_FOR: Duration = Duration::from_secs(60);

pub struct S3 {
    bucket: Bucket,
    credentials: Credentials,
    client: reqwest::Client,
}

// reqwest's errors name the URL, which here carries a signature.
fn failed(error: reqwest::Error) -> StoreError {
    StoreError::Failed(error.without_url().to_string())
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
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(failed)?;
        Ok(Self {
            bucket,
            credentials: Credentials::new(key_id, secret),
            client,
        })
    }

    async fn page(
        &self,
        prefix: &str,
        token: Option<String>,
    ) -> Result<(Vec<String>, Option<String>), StoreError> {
        let mut action = self.bucket.list_objects_v2(Some(&self.credentials));
        action.query_mut().insert("prefix", prefix.to_owned());
        if let Some(token) = token {
            action.query_mut().insert("continuation-token", token);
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
        let mut keys = Vec::with_capacity(parsed.contents.len());
        for object in parsed.contents {
            // The signer asks for encoded keys; ours hold only the separator.
            keys.push(object.key.replace("%2F", "/"));
        }
        Ok((keys, parsed.next_continuation_token))
    }
}

impl ObjectStore for S3 {
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), StoreError> {
        let url = self
            .bucket
            .put_object(Some(&self.credentials), key)
            .sign(SIGNED_FOR);
        let response = self
            .client
            .put(url)
            .body(bytes)
            .send()
            .await
            .map_err(failed)?;
        status(&response)
    }

    async fn get(&self, key: &str, max: usize) -> Result<Option<Vec<u8>>, StoreError> {
        let url = self
            .bucket
            .get_object(Some(&self.credentials), key)
            .sign(SIGNED_FOR);
        let mut response = self.client.get(url).send().await.map_err(failed)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        status(&response)?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            if bytes.len() + chunk.len() > max {
                return Err(StoreError::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(Some(bytes))
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let url = self
            .bucket
            .delete_object(Some(&self.credentials), key)
            .sign(SIGNED_FOR);
        let response = self.client.delete(url).send().await.map_err(failed)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        status(&response)
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        let (mut keys, mut token) = self.page(prefix, None).await?;
        while let Some(next) = token {
            let (more, following) = self.page(prefix, Some(next)).await?;
            keys.extend(more);
            token = following;
        }
        Ok(keys)
    }
}
