//! What comes over the network: the feed, a package, and which app a server wants.
use crate::Problem;
use aulora_api_client::{Fetch, Gate, Origin, Reply, check};
use reqwest::{Client, Response, StatusCode, redirect::Policy};
use rustls::ClientConfig;
use semver::Version;
use std::{path::Path, time::Duration};
use tokio::{fs::File, io::AsyncWriteExt as _, time::timeout};

const CONNECT: Duration = Duration::from_secs(20);
/// How long an answer may stand still.
const SILENCE: Duration = Duration::from_secs(60);
/// The feed has some notes and five signatures.
const MOST_FEED: u64 = 1024 * 1024;
/// Several times what a package has.
const MOST_PACKAGE: u64 = 1024 * 1024 * 1024;
/// GitHub sends a download on to another address of its own.
const MOST_STEPS: usize = 5;

pub struct Web {
    /// For the feed and the packages.
    releases: Client,
    /// For servers of people, which may send nobody elsewhere.
    servers: Client,
}

fn is_safe(url: &reqwest::Url) -> bool {
    let here = cfg!(feature = "trial") && url.host_str() == Some("127.0.0.1");
    url.scheme() == "https" || here
}

impl Web {
    /// `tls` says whom to trust, and `agent` names the app.
    pub fn new(tls: ClientConfig, agent: &str) -> Option<Self> {
        let client = |redirects| {
            Client::builder()
                .use_preconfigured_tls(tls.clone())
                .redirect(redirects)
                .connect_timeout(CONNECT)
                .user_agent(agent)
                .build()
                .ok()
        };
        let redirects = Policy::custom(|step| {
            if step.previous().len() > MOST_STEPS || !is_safe(step.url()) {
                step.stop()
            } else {
                step.follow()
            }
        });
        Some(Self {
            releases: client(redirects)?,
            servers: client(Policy::none())?,
        })
    }

    async fn get(&self, url: &str) -> Result<Response, Problem> {
        let url = reqwest::Url::parse(url).map_err(|_| Problem::Unreadable)?;
        if !is_safe(&url) {
            return Err(Problem::Unreadable);
        }
        let answer = timeout(SILENCE, self.releases.get(url).send()).await;
        let answer = answer.map_err(|_| Problem::Offline)?;
        let answer = answer.map_err(|_| Problem::Offline)?;
        if answer.status() == StatusCode::OK {
            Ok(answer)
        } else {
            Err(Problem::Offline)
        }
    }

    pub async fn feed(&self, url: &str) -> Result<Vec<u8>, Problem> {
        let mut answer = self.get(url).await?;
        let mut feed = Vec::new();
        while let Some(part) = next(&mut answer).await? {
            if (feed.len() + part.len()) as u64 > MOST_FEED {
                return Err(Problem::Unreadable);
            }
            feed.extend_from_slice(&part);
        }
        Ok(feed)
    }

    /// Writes a package to `file`. `moved` hears how much is there, and of how much.
    pub async fn load(
        &self,
        url: &str,
        file: &Path,
        moved: impl Fn(u64, Option<u64>),
    ) -> Result<(), Problem> {
        let mut answer = self.get(url).await?;
        let total = answer.content_length();
        let mut written = 0;
        let mut out = File::create(file).await?;
        while let Some(part) = next(&mut answer).await? {
            written += part.len() as u64;
            if written > MOST_PACKAGE {
                return Err(Problem::Forged);
            }
            out.write_all(&part).await?;
            moved(written, total);
        }
        out.flush().await?;
        out.sync_all().await?;
        if total.is_some_and(|total| total != written) {
            return Err(Problem::Offline);
        }
        Ok(())
    }

    /// The oldest version that a server wants, if this one is older. `None` if it doesn't say.
    pub async fn wanted_by(&self, server: &Origin, version: &Version) -> Option<Option<String>> {
        let site = Site {
            web: self,
            origin: server,
        };
        match timeout(SILENCE, check(&site, &version.to_string())).await {
            Ok(Gate::OldClient { minimum }) => Some(Some(minimum)),
            Ok(Gate::Open(_)) => Some(None),
            _ => None,
        }
    }
}

async fn next(answer: &mut Response) -> Result<Option<bytes::Bytes>, Problem> {
    let part = timeout(SILENCE, answer.chunk()).await;
    let part = part.map_err(|_| Problem::Offline)?;
    part.map_err(|_| Problem::Offline)
}

struct Site<'a> {
    web: &'a Web,
    origin: &'a Origin,
}

impl Fetch for Site<'_> {
    async fn get(&self, path: &str) -> Option<Reply> {
        let url = format!("{}{path}", self.origin.as_str());
        let mut answer = self.web.servers.get(url).send().await.ok()?;
        let status = answer.status().as_u16();
        let mut body = Vec::new();
        while let Some(part) = answer.chunk().await.ok()? {
            body.extend_from_slice(&part);
            if body.len() as u64 > MOST_FEED {
                return None;
            }
        }
        let body = String::from_utf8(body).ok()?;
        Some(Reply { status, body })
    }
}
