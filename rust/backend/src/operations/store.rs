//! Object storage for backups: whole objects between a bucket and the disk.
use crate::Env;
use anyhow::{Context, anyhow, bail, ensure};
use aulora_operator::check::{SAME_BUCKET, is_same_bucket};
use reqwest::{Response, StatusCode, redirect::Policy};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle, actions::ListObjectsV2};
use sha2::{Digest, Sha256};
use std::{path::Path, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Checked when a transfer starts, so a long one may outlast it.
const SIGNED_FOR: Duration = Duration::from_secs(300);
/// Without a byte.
const SILENCE: Duration = Duration::from_secs(60);
/// The buckets if the settings name none.
const BUCKET: &str = "aulora";
const BACKUPS: &str = "aulora-backups";

/// What a file on disk or an object holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Digested {
    pub sha256: String,
    pub bytes: u64,
}

pub(super) struct Store {
    bucket: Bucket,
    credentials: Credentials,
    client: reqwest::Client,
    host: String,
}

/// Fails if the settings give the second copy of backups the bucket that has the files.
pub(super) fn check(env: &Env) -> anyhow::Result<()> {
    let files = (
        env.get("S3_ENDPOINT_URL").unwrap_or_default(),
        env.get("S3_BUCKET").unwrap_or(BUCKET),
    );
    let second = (
        env.get("BACKUP_S3_ENDPOINT_URL").unwrap_or_default(),
        env.get("BACKUP_BUCKET").unwrap_or(BACKUPS),
    );
    ensure!(!is_same_bucket(files, second), "{SAME_BUCKET}");
    Ok(())
}

fn failed(error: reqwest::Error) -> anyhow::Error {
    anyhow!("object storage: {}", aulora_files::why_failed(error))
}

fn accepted(response: Response, what: &str) -> anyhow::Result<Response> {
    let status = response.status();
    ensure!(
        status.is_success(),
        "object storage refused to {what} (HTTP {})",
        status.as_u16()
    );
    Ok(response)
}

impl Store {
    pub fn new(
        endpoint: &str,
        bucket: &str,
        region: &str,
        key: &str,
        secret: &str,
    ) -> anyhow::Result<Self> {
        let endpoint: url::Url = endpoint.parse().context("the storage address is invalid")?;
        let host = endpoint.host_str().unwrap_or_default().to_owned();
        let bucket = Bucket::new(
            endpoint,
            UrlStyle::Path,
            bucket.to_owned(),
            region.to_owned(),
        )
        .map_err(|_| anyhow!("the storage address or bucket name is invalid"))?;
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .read_timeout(SILENCE)
            .redirect(Policy::none())
            .build()
            .map_err(failed)?;
        Ok(Self {
            bucket,
            credentials: Credentials::new(key, secret),
            client,
            host,
        })
    }

    /// The server's own bucket. `None` if no storage is configured.
    pub fn of_server(env: &Env) -> anyhow::Result<Option<Self>> {
        let Some(endpoint) = env.get("S3_ENDPOINT_URL") else {
            return Ok(None);
        };
        Self::new(
            endpoint,
            env.get("S3_BUCKET").unwrap_or(BUCKET),
            env.get("S3_REGION").unwrap_or("us-east-1"),
            env.get("S3_ACCESS_KEY").context("set S3_ACCESS_KEY")?,
            env.get("S3_SECRET_KEY").context("set S3_SECRET_KEY")?,
        )
        .map(Some)
    }

    /// Where a second copy of each backup goes. `None` if none is configured.
    pub fn off_site(env: &Env) -> anyhow::Result<Option<Self>> {
        let Some(endpoint) = env.get("BACKUP_S3_ENDPOINT_URL") else {
            return Ok(None);
        };
        Self::new(
            endpoint,
            env.get("BACKUP_BUCKET").unwrap_or(BACKUPS),
            env.get("BACKUP_S3_REGION").unwrap_or("us-east-1"),
            env.get("BACKUP_S3_ACCESS_KEY")
                .context("set BACKUP_S3_ACCESS_KEY")?,
            env.get("BACKUP_S3_SECRET_KEY")
                .context("set BACKUP_S3_SECRET_KEY")?,
        )
        .map(Some)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub async fn create(&self) -> anyhow::Result<()> {
        let head = self
            .bucket
            .head_bucket(Some(&self.credentials))
            .sign(SIGNED_FOR);
        let known = self.client.head(head).send().await.map_err(failed)?;
        if known.status().is_success() {
            return Ok(());
        }
        let action = self.bucket.create_bucket(&self.credentials);
        let body = action.body();
        let made = self
            .client
            .put(action.sign(SIGNED_FOR))
            .body(body)
            .send()
            .await
            .map_err(failed)?;
        // Another process was faster.
        if made.status() == StatusCode::CONFLICT {
            return Ok(());
        }
        accepted(made, "create the bucket").map(drop)
    }

    /// Every key with its size.
    pub async fn list(&self, prefix: &str) -> anyhow::Result<Vec<(String, u64)>> {
        Ok(self.look(prefix, false).await?.0)
    }

    /// The next step of every key under this prefix, each up to its slash.
    pub async fn folders(&self, prefix: &str) -> anyhow::Result<Vec<String>> {
        Ok(self.look(prefix, true).await?.1)
    }

    async fn look(
        &self,
        prefix: &str,
        together: bool,
    ) -> anyhow::Result<(Vec<(String, u64)>, Vec<String>)> {
        let (mut found, mut folders) = (Vec::new(), Vec::new());
        let mut next: Option<String> = None;
        loop {
            let mut action = self.bucket.list_objects_v2(Some(&self.credentials));
            action.with_prefix(prefix.to_owned());
            if together {
                action.with_delimiter("/");
            }
            if let Some(token) = &next {
                action.with_continuation_token(token.clone());
            }
            let sent = self.client.get(action.sign(SIGNED_FOR)).send().await;
            let body = accepted(sent.map_err(failed)?, "list the bucket")?
                .text()
                .await
                .map_err(failed)?;
            let page = ListObjectsV2::parse_response(&body)
                .map_err(|_| anyhow!("object storage sent an unreadable listing"))?;
            found.extend(
                page.contents
                    .into_iter()
                    .map(|object| (object.key, object.size.unwrap_or_default())),
            );
            folders.extend(page.common_prefixes.into_iter().map(|one| one.prefix));
            match page.next_continuation_token {
                // A store that repeats a cursor would be followed forever.
                Some(token) if next.as_ref() == Some(&token) => {
                    bail!("object storage repeats its listing")
                }
                Some(token) => next = Some(token),
                None => return Ok((found, folders)),
            }
        }
    }

    async fn open(&self, key: &str) -> anyhow::Result<Option<Response>> {
        let url = self
            .bucket
            .get_object(Some(&self.credentials), key)
            .sign(SIGNED_FOR);
        let response = self.client.get(url).send().await.map_err(failed)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        accepted(response, "read an object").map(Some)
    }

    /// Writes an object to a new file. `None` if there is no such object.
    pub async fn fetch(&self, key: &str, to: &Path) -> anyhow::Result<Option<Digested>> {
        let Some(mut response) = self.open(key).await? else {
            return Ok(None);
        };
        let mut file = tokio::fs::File::create(to).await?;
        let (mut hash, mut bytes) = (Sha256::new(), 0);
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            hash.update(&chunk);
            bytes += chunk.len() as u64;
            file.write_all(&chunk).await?;
        }
        file.sync_all().await?;
        Ok(Some(Digested {
            sha256: hex(&hash.finalize()),
            bytes,
        }))
    }

    /// The digest of an object, without keeping it.
    pub async fn digest(&self, key: &str) -> anyhow::Result<Option<Digested>> {
        let Some(mut response) = self.open(key).await? else {
            return Ok(None);
        };
        let (mut hash, mut bytes) = (Sha256::new(), 0);
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            hash.update(&chunk);
            bytes += chunk.len() as u64;
        }
        Ok(Some(Digested {
            sha256: hex(&hash.finalize()),
            bytes,
        }))
    }

    pub async fn send(&self, key: &str, from: &Path) -> anyhow::Result<()> {
        let file = tokio::fs::File::open(from).await?;
        let length = file.metadata().await?.len();
        let url = self
            .bucket
            .put_object(Some(&self.credentials), key)
            .sign(SIGNED_FOR);
        let sent = self
            .client
            .put(url)
            // S3 takes no body of unknown length.
            .header("content-length", length)
            .body(file)
            .send()
            .await
            .map_err(failed)?;
        accepted(sent, "store an object").map(drop)
    }

    async fn put(&self, key: &str, bytes: Vec<u8>) -> anyhow::Result<()> {
        let url = self
            .bucket
            .put_object(Some(&self.credentials), key)
            .sign(SIGNED_FOR);
        let sent = self.client.put(url).body(bytes).send().await;
        accepted(sent.map_err(failed)?, "store an object").map(drop)
    }

    /// Fails if what is stored here is in the other bucket too, whatever the two are called.
    /// `key` is a place for a few bytes. They can be there still if the last time was cut off.
    pub async fn apart_from(&self, other: &Self, key: &str) -> anyhow::Result<()> {
        let bytes = format!("{:032x}", rand::random::<u128>()).into_bytes();
        let mark = hex(&Sha256::digest(&bytes));
        self.put(key, bytes).await?;
        let seen = other.digest(key).await;
        self.delete(key).await?;
        ensure!(
            seen?.is_none_or(|seen| seen.sha256 != mark),
            "{SAME_BUCKET}"
        );
        Ok(())
    }

    /// Stores, reads and removes a few bytes.
    pub async fn probe(&self, prefix: &str) -> anyhow::Result<()> {
        let key = format!("{prefix}{:032x}", rand::random::<u128>());
        let bytes = key.clone().into_bytes();
        self.put(&key, bytes.clone()).await?;
        let back = self.digest(&key).await;
        self.delete(&key).await?;
        let want = hex(&Sha256::digest(&bytes));
        ensure!(
            back?.is_some_and(|back| back.sha256 == want),
            "object storage returned something else than it was given"
        );
        Ok(())
    }

    pub async fn delete(&self, key: &str) -> anyhow::Result<()> {
        let url = self
            .bucket
            .delete_object(Some(&self.credentials), key)
            .sign(SIGNED_FOR);
        let done = self.client.delete(url).send().await.map_err(failed)?;
        if done.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        accepted(done, "delete an object").map(drop)
    }
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) async fn digest_file(path: &Path) -> anyhow::Result<Digested> {
    let mut file = tokio::fs::File::open(path).await?;
    let (mut hash, mut bytes) = (Sha256::new(), 0);
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
        bytes += read as u64;
    }
    Ok(Digested {
        sha256: hex(&hash.finalize()),
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_never_give_both_the_same_bucket() {
        let env = Env::new([
            ("S3_ENDPOINT_URL", "http://minio:9000"),
            ("BACKUP_S3_ENDPOINT_URL", "http://minio:9000/"),
        ]);
        check(&Env::default()).unwrap();
        check(&env).unwrap();
        let same = env.with("BACKUP_BUCKET", "aulora");
        let refused = check(&same).unwrap_err();
        assert!(
            refused.to_string().contains("for backups only"),
            "{refused}"
        );
    }

    /// An operator reads this in the doctor's answer. The URL has a signature, so it isn't in it.
    #[tokio::test]
    async fn a_failed_request_says_why_without_its_url() {
        // Nobody listens there.
        let nowhere = "http://127.0.0.1:1";
        let store = Store::new(nowhere, "bucket", "us-east-1", "id", "secret").unwrap();
        let why = format!("{:#}", store.list("a/").await.unwrap_err());
        assert!(why.contains("refused"), "{why}");
        assert!(!why.contains("://") && !why.contains("X-Amz"), "{why}");
    }
}
