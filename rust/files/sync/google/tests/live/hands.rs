//! What the run does beside Aulora: the files that it makes, and the second person who saves
//! into them. Nothing here takes the ID of a file from outside.

use aulora_drive_sync::{
    Call, Chunk, Drive, DriveError, Grant, Grantee, Head, Role, SessionUri, UploadReply,
};
use aulora_google_drive::{AccessToken, GoogleDrive, TokenError, TokenReply, Tokens};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Whose account Aulora uses, and who saves in Drive beside it.
pub const A: &str = "account-a";
pub const B: &str = "account-b";
/// The address of Google's token endpoint.
pub const TOKENS: &str = "https://oauth2.googleapis.com/token";
const TIMEOUT_MS: i64 = 180_000;

/// Refresh tokens and the client they belong to. It has no `Debug`, so nothing prints them.
pub struct Refresh {
    client: reqwest::Client,
    endpoint: String,
    id: String,
    secret: String,
    tokens: BTreeMap<&'static str, String>,
    kept: tokio::sync::Mutex<BTreeMap<String, (String, Instant)>>,
}

impl Refresh {
    pub fn new(endpoint: &str, id: String, secret: String, a: String, b: String) -> Self {
        Self {
            client: client(),
            endpoint: endpoint.to_owned(),
            id,
            secret,
            tokens: BTreeMap::from([(A, a), (B, b)]),
            kept: tokio::sync::Mutex::default(),
        }
    }

    async fn ask(&self, refresh: &str) -> Result<(String, Instant), TokenError> {
        let form = [
            ("client_id", self.id.as_str()),
            ("client_secret", self.secret.as_str()),
            ("refresh_token", refresh),
            ("grant_type", "refresh_token"),
        ];
        let sent = self.client.post(&self.endpoint).form(&form).send().await;
        let answer = sent.map_err(|_| TokenError::Unavailable)?;
        let status = answer.status().as_u16();
        let body = answer.bytes().await.map_err(|_| TokenError::Unavailable)?;
        match status {
            200 => {}
            400 | 401 => return Err(TokenError::Revoked),
            _ => return Err(TokenError::Unavailable),
        }
        let body: Value = serde_json::from_slice(&body).map_err(|_| TokenError::Unavailable)?;
        let token = body["access_token"].as_str();
        let token = token.ok_or(TokenError::Unavailable)?.to_owned();
        // A new one a minute before Google stops taking this one.
        let lasts = body["expires_in"].as_u64().unwrap_or(0).saturating_sub(60);
        Ok((token, Instant::now() + Duration::from_secs(lasts)))
    }
}

impl Tokens for Refresh {
    fn access<'a>(&'a self, grant: &'a str, rejected: Option<&'a AccessToken>) -> TokenReply<'a> {
        Box::pin(async move {
            let refresh = self.tokens.get(grant).ok_or(TokenError::Revoked)?;
            let mut kept = self.kept.lock().await;
            let good = |(token, until): &&(String, Instant)| {
                *until > Instant::now() && rejected.is_none_or(|old| old.0 != *token)
            };
            if let Some((token, _)) = kept.get(grant).filter(good) {
                return Ok(AccessToken(token.clone()));
            }
            let new = self.ask(refresh).await?;
            kept.insert(grant.to_owned(), new.clone());
            Ok(AccessToken(new.0))
        })
    }
}

fn client() -> reqwest::Client {
    let builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(TIMEOUT_MS.unsigned_abs()));
    builder.build().expect("a client")
}

pub fn call(grant: &str, shared: Option<&str>) -> Call {
    Call {
        grant: grant.to_owned(),
        timeout_ms: TIMEOUT_MS,
        shared_drive: shared.map(str::to_owned),
    }
}

pub struct Hands {
    pub drive: Arc<GoogleDrive>,
    http: reqwest::Client,
    origin: String,
    tokens: Arc<dyn Tokens>,
    /// B's address, whom each new file is shared with.
    address: String,
    /// The files that this run has made, with the shared drive that each is on. Nobody touches
    /// any other.
    made: Mutex<BTreeMap<String, Option<String>>>,
}

impl Hands {
    pub fn new(
        drive: Arc<GoogleDrive>,
        origin: String,
        tokens: Arc<dyn Tokens>,
        address: String,
    ) -> Self {
        Self {
            drive,
            http: client(),
            origin,
            tokens,
            address,
            made: Mutex::default(),
        }
    }

    pub fn is_ours(&self, file: &str) -> bool {
        self.made.lock().unwrap().contains_key(file)
    }

    /// Google has just given out this ID for a file that Aulora is about to make.
    pub fn is_made(&self, file: &str) {
        let mut made = self.made.lock().unwrap();
        made.entry(file.to_owned()).or_default();
    }

    /// The shared drive of a file of this run, or a refusal.
    fn ours(&self, file: &str) -> Result<Option<String>, String> {
        let made = self.made.lock().unwrap();
        let known = made.get(file).cloned();
        known.ok_or_else(|| "refused: this run hasn't made that file".into())
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response, String> {
        let token = self.tokens.access(A, None).await;
        let token = token.map_err(|e| format!("account A: {e}"))?;
        let sent = request.bearer_auth(&token.0).send().await;
        // An error of the client can have an address in it.
        let answer = sent.map_err(|_| "Google didn't answer".to_owned())?;
        match answer.status().as_u16() {
            200..300 => Ok(answer),
            status => Err(format!("Google answered with {status}")),
        }
    }

    /// Makes a file in A's Drive or on the shared drive, and lets B write to it.
    pub async fn create(
        &self,
        name: &str,
        shared: Option<&str>,
        bytes: &[u8],
    ) -> Result<String, String> {
        let mut about = json!({ "name": name });
        if let Some(drive) = shared {
            about["parents"] = json!([drive]);
        }
        let url = format!(
            "{}/upload/drive/v3/files?uploadType=resumable&supportsAllDrives=true\
             &ignoreDefaultVisibility=true&fields=id",
            self.origin
        );
        let request = self.http.post(url);
        let request = request
            .header("content-type", "application/json")
            .header("x-upload-content-type", "application/pdf")
            .header("x-upload-content-length", bytes.len())
            .body(about.to_string());
        let opened = self.send(request).await?;
        let to = opened.headers().get("location");
        let to = to.and_then(|to| to.to_str().ok()).map(str::to_owned);
        let ours = format!("{}/upload/", self.origin);
        let to = to.filter(|to| to.starts_with(&ours));
        let to = to.ok_or("Google gave no address for the upload")?;
        let total = bytes.len();
        let request = self.http.put(to);
        let request = request
            .header("content-range", format!("bytes 0-{}/{total}", total - 1))
            .body(bytes.to_vec());
        let done = self.send(request).await?.bytes().await;
        let done = done.map_err(|_| "Google's answer broke off")?;
        let done: Value = serde_json::from_slice(&done).unwrap_or_default();
        let id = done["id"].as_str().ok_or("Google named no file")?;
        let known = shared.map(str::to_owned);
        self.made.lock().unwrap().insert(id.to_owned(), known);
        if shared.is_none() {
            let grant = Grant {
                who: &Grantee::User(self.address.clone()),
                role: Role::Writer,
                expires: None,
                discoverable: false,
            };
            let given = self.drive.grant(&call(A, None), id, false, &grant).await;
            given.map_err(|e| format!("sharing it with B: {e}"))?;
        }
        Ok(id.to_owned())
    }

    /// B saves a version. Gives its ID in Google's history.
    pub async fn write(&self, file: &str, bytes: &[u8]) -> Result<String, String> {
        let shared = self.ours(file)?;
        let call = call(B, shared.as_deref());
        let total = bytes.len() as u64;
        let failed = |e: DriveError| format!("B can't save: {e}");
        let opened = self
            .drive
            .start_upload(&call, file, shared.is_some(), total);
        let uri: SessionUri = opened.await.map_err(failed)?;
        let chunk = Chunk {
            offset: 0,
            total,
            bytes,
            leave_ms: None,
        };
        match self.drive.send_chunk(&call, "", &uri, chunk).await {
            Ok(UploadReply::Done(Some(done))) => Ok(done.revision),
            Ok(_) => Err("B's save came to no end".into()),
            Err(e) => Err(failed(e)),
        }
    }

    /// Keeps this version for good, on a file of this run.
    pub async fn pin(&self, file: &str, revision: &str) -> Result<(), String> {
        let shared = self.ours(file)?;
        let call = call(A, shared.as_deref());
        let pinned = self.drive.pin_revision(&call, file, revision).await;
        pinned.map(drop).map_err(|e| format!("keeping it: {e}"))
    }

    /// The file as B sees it.
    pub async fn head(&self, file: &str) -> Result<Head, String> {
        let shared = self.ours(file)?;
        let call = call(B, shared.as_deref());
        let head = self.drive.head(&call, file, shared.is_some()).await;
        head.map_err(|e| format!("B can't look: {e}"))
    }

    pub async fn bytes(&self, file: &str) -> Result<Vec<u8>, String> {
        let shared = self.ours(file)?;
        let head = self.head(file).await?;
        let call = call(B, shared.as_deref());
        let max = usize::try_from(head.size).unwrap_or(0);
        let read = self.drive.download(&call, file, shared.is_some(), max);
        read.await.map_err(|e| format!("B can't read: {e}"))
    }

    /// Whether Google still has exactly these bytes in the file's history. Aulora never hears of
    /// this answer.
    pub async fn is_in_history(&self, file: &str, revision: &str, bytes: &[u8]) -> bool {
        let Ok(shared) = self.ours(file) else {
            return false;
        };
        let call = call(B, shared.as_deref());
        let read = self
            .drive
            .download_revision(&call, file, revision, bytes.len());
        read.await.is_ok_and(|found| found == bytes)
    }

    /// Puts all that this run has made into the trash, copies too. Gives how many it couldn't.
    pub async fn clean(&self) -> (usize, usize) {
        let made: BTreeSet<String> = self.made.lock().unwrap().keys().cloned().collect();
        let mut left = 0;
        for file in &made {
            let url = format!(
                "{}/drive/v3/files/{file}?supportsAllDrives=true&fields=id",
                self.origin
            );
            let request = self.http.patch(url);
            let request = request
                .header("content-type", "application/json")
                .body(json!({ "trashed": true }).to_string());
            left += usize::from(self.send(request).await.is_err());
        }
        (made.len(), left)
    }
}
