//! The bucket: any store that speaks S3. Every request goes through
//! [`State::outbound`](crate::State::outbound), so a test can be the store, and a
//! restored copy can read there and change nothing.
use crate::{Error, Outbound, Request, Result, Settings, State};
use aulora_api::Code;
use axum::http::Method;
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle, actions::ListObjectsV2};
use std::{collections::HashSet, time::Duration};

const SIGNED_FOR: Duration = Duration::from_secs(300);
const PATIENCE: Duration = Duration::from_secs(120);
/// A deletion holds the lock that a backup waits for.
const DELETE_WITHIN: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    /// Something is stored under this key already. Nothing was written.
    Exists,
    /// What is stored is longer than it should be.
    TooLarge,
    /// No answer, or a refusal.
    Failed,
    /// This server is a copy, which only reads. Nothing was asked.
    Held,
}

impl From<Fault> for Error {
    fn from(fault: Fault) -> Self {
        let why = match fault {
            Fault::Held => "This server is a copy. It shows files, and can't store or delete any.",
            _ => "The file storage didn't answer. Try again.",
        };
        Self::new(Code::Unavailable, why)
    }
}

#[derive(Clone)]
pub(crate) struct Storage {
    bucket: Bucket,
    credentials: Credentials,
    outbound: Outbound,
    held: bool,
}

impl Storage {
    pub(crate) fn of(state: &State) -> Result<Self> {
        Self::new(state.settings())
    }

    /// Without a running server, for a restore.
    pub(crate) fn new(settings: &Settings) -> Result<Self> {
        let env = &settings.env;
        let Some(endpoint) = env.get("S3_ENDPOINT_URL") else {
            return Err(Error::new(
                Code::Unavailable,
                "This server has no file storage yet.",
            ));
        };
        let set = |name: &str| {
            let missing = || anyhow::anyhow!("{name} isn't set");
            env.get(name).map(str::to_owned).ok_or_else(missing)
        };
        let endpoint: url::Url = endpoint
            .parse()
            .map_err(|_| anyhow::anyhow!("S3_ENDPOINT_URL is no address"))?;
        let name = env.get("S3_BUCKET").unwrap_or("aulora").to_owned();
        let region = env.get("S3_REGION").unwrap_or("us-east-1").to_owned();
        let bucket = Bucket::new(endpoint, UrlStyle::Path, name, region)
            .map_err(|_| anyhow::anyhow!("the bucket's address or name is invalid"))?;
        Ok(Self {
            bucket,
            credentials: Credentials::new(set("S3_ACCESS_KEY")?, set("S3_SECRET_KEY")?),
            held: settings.outbound.is_held(),
            outbound: settings.outbound.files(),
        })
    }

    /// Refuses on a copy. The client would refuse too, and couldn't say why.
    pub(crate) fn writable(&self) -> Result<(), Fault> {
        if self.held { Err(Fault::Held) } else { Ok(()) }
    }

    async fn send(&self, request: Request) -> Result<crate::Reply, Fault> {
        self.outbound.send(request).await.map_err(|_| Fault::Failed)
    }

    /// Never overwrites.
    pub(crate) async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), Fault> {
        self.writable()?;
        let mut action = self.bucket.put_object(Some(&self.credentials), key);
        // Signed, so that the condition can't be dropped on the way.
        action.headers_mut().insert("if-none-match", "*");
        let mut request = Request::new(Method::PUT, action.sign(SIGNED_FOR).to_string())
            .header("if-none-match", "*");
        request.body = bytes;
        request.timeout = PATIENCE;
        let reply = self.send(request).await?;
        match reply.status {
            412 => Err(Fault::Exists),
            _ if reply.ok() => Ok(()),
            _ => Err(Fault::Failed),
        }
    }

    /// `None` if there is no such object. It asks for one byte more than `max`, so that
    /// a longer object is told from a store that doesn't answer.
    pub(crate) async fn get(&self, key: &str, max: usize) -> Result<Option<Vec<u8>>, Fault> {
        let action = self.bucket.get_object(Some(&self.credentials), key);
        let mut request = Request::get(action.sign(SIGNED_FOR).to_string())
            .header("range", format!("bytes=0-{max}"));
        request.max_reply = max.saturating_add(1);
        request.timeout = PATIENCE;
        let reply = self.send(request).await?;
        match reply.status {
            404 => Ok(None),
            // An empty object has no first byte.
            416 => Ok(Some(Vec::new())),
            _ if reply.ok() && reply.body.len() > max => Err(Fault::TooLarge),
            _ if reply.ok() => Ok(Some(reply.body)),
            _ => Err(Fault::Failed),
        }
    }

    /// At most `length` bytes of an object from `from` on, and fewer only where it ends.
    pub(crate) async fn get_part(
        &self,
        key: &str,
        from: usize,
        length: usize,
    ) -> Result<Option<Vec<u8>>, Fault> {
        let action = self.bucket.get_object(Some(&self.credentials), key);
        let last = (from + length).saturating_sub(1);
        let mut request = Request::get(action.sign(SIGNED_FOR).to_string())
            .header("range", format!("bytes={from}-{last}"));
        request.max_reply = length;
        request.timeout = PATIENCE;
        let reply = self.send(request).await?;
        match reply.status {
            404 => Ok(None),
            // It ends before that.
            416 => Ok(Some(Vec::new())),
            // Anything else would be bytes from another place.
            206 => Ok(Some(reply.body)),
            _ => Err(Fault::Failed),
        }
    }

    /// Deleting what isn't there succeeds.
    pub(crate) async fn delete(&self, key: &str) -> Result<(), Fault> {
        self.writable()?;
        let action = self.bucket.delete_object(Some(&self.credentials), key);
        let mut request = Request::new(Method::DELETE, action.sign(SIGNED_FOR).to_string());
        request.timeout = DELETE_WITHIN;
        let reply = self.send(request).await?;
        if reply.ok() || reply.status == 404 {
            Ok(())
        } else {
            Err(Fault::Failed)
        }
    }

    pub(crate) async fn list(&self, prefix: &str) -> Result<Vec<String>, Fault> {
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        let mut next: Option<String> = None;
        loop {
            let mut action = self.bucket.list_objects_v2(Some(&self.credentials));
            action.with_prefix(prefix.to_owned());
            if let Some(token) = next {
                action.with_continuation_token(token);
            }
            let mut request = Request::get(action.sign(SIGNED_FOR).to_string());
            request.max_reply = 16 * 1024 * 1024;
            let reply = self.send(request).await?;
            if !reply.ok() {
                return Err(Fault::Failed);
            }
            let body = String::from_utf8(reply.body).map_err(|_| Fault::Failed)?;
            let page = ListObjectsV2::parse_response(&body).map_err(|_| Fault::Failed)?;
            keys.extend(page.contents.into_iter().map(|object| object.key));
            match page.next_continuation_token {
                // A store that repeats a cursor would be followed forever.
                Some(token) if !seen.insert(token.clone()) => return Err(Fault::Failed),
                Some(token) => next = Some(token),
                None => return Ok(keys),
            }
        }
    }
}
