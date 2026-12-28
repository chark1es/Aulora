//! Updates for a server that Coolify deploys: a backup, then the images and
//! the commit of a signed release, then a deployment.
use super::{UpdateRow, queue_backup};
use crate::{Ctx, Env, Error, Job, Outbound, Request, Result, Run};
use aulora_api::operations::UpdateAction;
use aulora_operator::release::{self, Release};
use axum::http::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use url::Url;

const POLL_MS: i64 = 10_000;
const PATIENCE_MS: i64 = 60 * 60 * 1000;
const KEY: Option<&str> = Some("coolify");

pub(super) struct Config {
    api: String,
    token: String,
    application: String,
}

fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl Config {
    /// `None` without Coolify. An error says which setting is wrong.
    pub fn from_env(env: &Env) -> Option<Result<Self, String>> {
        let url = env.get("AULORA_COOLIFY_URL");
        let token = env.get("AULORA_COOLIFY_API_TOKEN");
        let application = env.get("AULORA_COOLIFY_APPLICATION_UUID");
        if env.get("AULORA_UPDATE_PROVIDER") != Some("coolify")
            && url.or(token).or(application).is_none()
        {
            return None;
        }
        let (Some(url), Some(token), Some(application)) = (url, token, application) else {
            return Some(Err("Set AULORA_COOLIFY_URL, AULORA_COOLIFY_API_TOKEN and \
                 AULORA_COOLIFY_APPLICATION_UUID to install updates from here."
                .into()));
        };
        let origin = Url::parse(url).ok().filter(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && matches!(url.path(), "/" | "/api/v1" | "/api/v1/")
        });
        let Some(origin) = origin else {
            return Some(Err("AULORA_COOLIFY_URL must be Coolify's address.".into()));
        };
        if !is_token(application) {
            return Some(Err(
                "AULORA_COOLIFY_APPLICATION_UUID must name one application.".into(),
            ));
        }
        Some(Ok(Self {
            api: format!("{}/api/v1", origin.origin().ascii_serialization()),
            token: token.into(),
            application: application.into(),
        }))
    }

    async fn ask(
        &self,
        outbound: &Outbound,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let mut request = Request::new(method, format!("{}{path}", self.api))
            .header("authorization", format!("Bearer {}", self.token))
            .header("accept", "application/json");
        if let Some(body) = body {
            request = request.header("content-type", "application/json");
            request.body = body.to_string().into_bytes();
        }
        request.timeout = Duration::from_secs(15);
        let reply = outbound
            .send(request)
            .await
            .map_err(|_| Error::conflict("Coolify can't be reached."))?;
        // Its answer can hold credentials or logs, so only the status is told.
        if !reply.ok() {
            return Err(Error::conflict(format!(
                "Coolify answered with HTTP {}. Check the token's permissions.",
                reply.status
            )));
        }
        serde_json::from_slice(&reply.body)
            .map_err(|_| Error::conflict("Coolify sent an unreadable answer."))
    }

    /// Points the application at the release and starts a deployment.
    async fn deploy(&self, outbound: &Outbound, release: &Release) -> Result<String> {
        let application = format!("/applications/{}", self.application);
        let variables: Vec<Value> = release
            .variables()
            .into_iter()
            .map(|(key, value)| json!({"key": key, "value": value, "is_preview": false}))
            .collect();
        let body = json!({"git_commit_sha": release.commit});
        self.ask(outbound, Method::PATCH, &application, Some(body))
            .await?;
        let path = format!("{application}/envs/bulk");
        let body = json!({"data": variables});
        self.ask(outbound, Method::PATCH, &path, Some(body)).await?;
        let path = format!("/deploy?uuid={}", self.application);
        let started = self.ask(outbound, Method::POST, &path, None).await?;
        started["deployments"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["resource_uuid"] == self.application.as_str())
            .and_then(|item| item["deployment_uuid"].as_str())
            .filter(|id| is_token(id))
            .map(str::to_owned)
            .ok_or_else(|| Error::conflict("Coolify didn't say which deployment it started."))
    }
}

/// Follows the redirects of a release page. What arrives is signed, so the
/// addresses need no trust beyond TLS.
async fn download(outbound: &Outbound, url: &str) -> Result<Vec<u8>> {
    let mut url = Url::parse(url)
        .ok()
        .filter(|url| url.scheme() == "https")
        .ok_or_else(|| Error::conflict("AULORA_UPDATE_MANIFEST_URL must be an https address."))?;
    for _ in 0..4 {
        let reply = outbound
            .send(Request::get(url.as_str()))
            .await
            .map_err(|_| Error::conflict("The release page can't be reached."))?;
        if reply.ok() {
            return Ok(reply.body);
        }
        let next = reply
            .location
            .filter(|_| (300..400).contains(&reply.status))
            .and_then(|to| url.join(&to).ok())
            .filter(|url| url.scheme() == "https");
        url = next.ok_or_else(|| {
            Error::conflict(format!(
                "The release page answered with HTTP {}.",
                reply.status
            ))
        })?;
    }
    Err(Error::conflict("The release page redirects too often."))
}

async fn newest(env: &Env, outbound: &Outbound) -> Result<Release> {
    let own = env.get("AULORA_UPDATE_MANIFEST_URL");
    let url = release::address(own, env.get("AULORA_UPDATE_CHANNEL"));
    let manifest = download(outbound, url).await?;
    let signature = download(outbound, &format!("{url}.sig")).await?;
    let keys = release::keys(env.get("AULORA_RELEASE_PUBLIC_KEY"));
    release::verify(&manifest, &signature, &keys).map_err(|e| Error::conflict(e.to_string()))
}

/// One step at a time, each a run of this job.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "camelCase")]
pub(super) enum Step {
    Check,
    /// Waits for the backup, then deploys.
    Install {
        backup: String,
        version: String,
    },
    /// Waits for the deployment. The new server finishes this.
    Watch {
        version: String,
    },
}

pub(super) async fn begin(ctx: &mut Ctx, action: UpdateAction, row: &UpdateRow) -> Result<()> {
    let now = ctx.now;
    let (step, phase, words) = match action {
        UpdateAction::Check => (Step::Check, "checking", "Looking for a release"),
        UpdateAction::Download => {
            return Err(Error::conflict(
                "Coolify downloads an update when it installs it.",
            ));
        }
        UpdateAction::Install => {
            let version = row.latest_version.clone();
            let version = version.filter(|_| row.phase == "ready");
            let version = version.ok_or_else(|| Error::conflict("No update needs installing."))?;
            let backup = queue_backup(ctx.db(), now, "update", None)
                .await?
                .to_string();
            (
                Step::Install { backup, version },
                "installing",
                "Making a backup",
            )
        }
    };
    set(ctx, phase, Some(words), None).await?;
    sqlx::query("UPDATE host_updates SET started_at = $1, deployment = NULL")
        .bind(now)
        .execute(ctx.db())
        .await?;
    ctx.enqueue(&step, KEY, now).await
}

async fn set(ctx: &mut Ctx, phase: &str, step: Option<&str>, error: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE host_updates SET phase = $1, step = $2, error = $3")
        .bind(phase)
        .bind(step)
        .bind(error)
        .execute(ctx.db())
        .await?;
    Ok(())
}

/// What a step came to.
enum Next {
    /// Look again later.
    Wait(Step),
    Found(Release),
    Deployed {
        id: String,
        version: String,
    },
    Installed,
}

impl Step {
    async fn take(&self, run: &Run) -> Result<Next> {
        let state = &run.state;
        let (env, outbound) = (state.env(), state.outbound());
        let config = Config::from_env(env)
            .ok_or_else(|| Error::conflict("Coolify isn't set up any more."))?
            .map_err(Error::conflict)?;
        let row = {
            let mut db = state.pool().acquire().await?;
            UpdateRow::read(&mut db, false).await?
        };
        let late = row
            .started_at
            .is_some_and(|at| state.now() - at > PATIENCE_MS);
        if late && !matches!(self, Self::Check) {
            return Err(Error::conflict(
                "The update isn't done after an hour. Look at Coolify before you try again.",
            ));
        }
        match self {
            Self::Check => Ok(Next::Found(newest(env, outbound).await?)),
            Self::Install { backup, version } => {
                let done: Option<String> =
                    sqlx::query_scalar("SELECT state FROM backup_runs WHERE id = $1")
                        .bind(backup)
                        .fetch_optional(state.pool())
                        .await?;
                match done.as_deref() {
                    Some("requested" | "running") => {
                        return Ok(Next::Wait(Self::Install {
                            backup: backup.clone(),
                            version: version.clone(),
                        }));
                    }
                    Some("succeeded" | "incomplete") => {}
                    _ => {
                        return Err(Error::conflict(
                            "The backup before the update failed, so nothing was changed.",
                        ));
                    }
                }
                let release = newest(env, outbound).await?;
                if release.version != *version {
                    return Err(Error::conflict(
                        "Another version was published in the meantime. Check again.",
                    ));
                }
                let id = config.deploy(outbound, &release).await?;
                Ok(Next::Deployed {
                    id,
                    version: version.clone(),
                })
            }
            Self::Watch { version } => {
                let id = row.deployment.filter(|id| is_token(id));
                let id = id.ok_or_else(|| Error::conflict("The deployment is unknown."))?;
                let path = format!("/deployments/{id}");
                // A short outage of Coolify must not allow a second deployment.
                let answer = config.ask(outbound, Method::GET, &path, None).await;
                let status = answer.as_ref().ok().and_then(|a| a["status"].as_str());
                match status.unwrap_or("unknown") {
                    "finished" if state.settings().version == *version => Ok(Next::Installed),
                    "failed" => Err(Error::conflict(
                        "The deployment failed. Its log in Coolify says why.",
                    )),
                    status if status.starts_with("cancelled") => {
                        Err(Error::conflict("The deployment was cancelled."))
                    }
                    _ => Ok(Next::Wait(Self::Watch {
                        version: version.clone(),
                    })),
                }
            }
        }
    }
}

impl Job for Step {
    const KIND: &'static str = "operations.coolify";
    const LANE: crate::Lane = crate::Lane::Outside;

    async fn run(self, run: &Run) -> Result<()> {
        let next = self.take(run).await;
        let current = run.state.settings().version.clone();
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        match next {
            Ok(Next::Wait(step)) => ctx.enqueue(&step, KEY, now + POLL_MS).await?,
            Ok(Next::Found(release)) => {
                let newer = release.is_newer_than(&current);
                set(&mut ctx, if newer { "ready" } else { "idle" }, None, None).await?;
                sqlx::query(
                    "UPDATE host_updates SET latest_version = $1, notes = $2, checked_at = $3",
                )
                .bind(&release.version)
                .bind(&release.notes)
                .bind(now)
                .execute(ctx.db())
                .await?;
            }
            Ok(Next::Deployed { id, version }) => {
                sqlx::query("UPDATE host_updates SET deployment = $1, step = 'Deploying'")
                    .bind(id)
                    .execute(ctx.db())
                    .await?;
                ctx.enqueue(&Self::Watch { version }, KEY, now + POLL_MS)
                    .await?;
            }
            Ok(Next::Installed) => set(&mut ctx, "idle", None, None).await?,
            // An owner decides whether to try again, so the job itself is done.
            Err(e) => {
                let message = e.into_failure().message;
                set(&mut ctx, "idle", None, Some(&message)).await?;
            }
        }
        ctx.commit().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HttpClient, Reply, Sending};
    use std::sync::{Arc, Mutex};

    fn env(url: &str) -> Env {
        Env::new([
            ("AULORA_COOLIFY_URL", url),
            ("AULORA_COOLIFY_API_TOKEN", "token"),
            ("AULORA_COOLIFY_APPLICATION_UUID", "app-1"),
        ])
    }

    #[test]
    fn only_a_complete_setup_counts() {
        assert!(Config::from_env(&Env::default()).is_none());
        let half = Env::default().with("AULORA_UPDATE_PROVIDER", "coolify");
        assert!(Config::from_env(&half).unwrap().is_err());
        for bad in [
            "ftp://c.example",
            "https://user:pw@c.example",
            "https://c.example/other",
            "https://c.example/?a=b",
        ] {
            assert!(Config::from_env(&env(bad)).unwrap().is_err(), "{bad}");
        }
        for good in ["https://c.example", "https://c.example/api/v1/"] {
            let config = Config::from_env(&env(good)).unwrap().ok().unwrap();
            assert_eq!(config.api, "https://c.example/api/v1");
        }
        let odd = env("https://c.example").with("AULORA_COOLIFY_APPLICATION_UUID", "../x");
        assert!(Config::from_env(&odd).unwrap().is_err());
    }

    type Log = Arc<Mutex<Vec<(String, String, String)>>>;
    struct Coolify(Log);
    impl HttpClient for Coolify {
        fn send(&self, request: Request) -> Sending<'_> {
            let deploy = request.url.contains("/deploy?");
            self.0.lock().unwrap().push((
                request.method.to_string(),
                request.url,
                String::from_utf8(request.body).unwrap(),
            ));
            let body = if deploy {
                json!({"deployments": [
                    {"resource_uuid": "other", "deployment_uuid": "no"},
                    {"resource_uuid": "app-1", "deployment_uuid": "dep-9"},
                ]})
            } else {
                json!({})
            };
            Box::pin(async move {
                Ok(Reply {
                    status: 200,
                    location: None,
                    body: body.to_string().into_bytes(),
                })
            })
        }
    }

    /// Remembers where it was asked, and has nothing.
    struct Empty(Mutex<Vec<String>>);
    impl HttpClient for Empty {
        fn send(&self, request: Request) -> Sending<'_> {
            self.0.lock().unwrap().push(request.url);
            Box::pin(async {
                Ok(Reply {
                    status: 404,
                    location: None,
                    body: Vec::new(),
                })
            })
        }
    }

    #[tokio::test]
    async fn the_channel_decides_where_it_looks() {
        let pages = Arc::new(Empty(Mutex::default()));
        let outbound = Outbound::new(pages.clone());
        let beta = Env::default().with("AULORA_UPDATE_CHANNEL", "beta");
        assert!(newest(&Env::default(), &outbound).await.is_err());
        assert!(newest(&beta, &outbound).await.is_err());
        let asked = pages.0.lock().unwrap().clone();
        assert_eq!(asked, [release::MANIFEST_URL, release::BETA_URL]);
    }

    #[tokio::test]
    async fn a_deployment_pins_the_commit_and_every_image() {
        let log = Log::default();
        let outbound = Outbound::new(Arc::new(Coolify(log.clone())));
        let config = Config::from_env(&env("https://c.example"));
        let config = config.unwrap().ok().unwrap();
        let release = release::example("2.1.0");
        let id = config.deploy(&outbound, &release).await.unwrap();
        assert_eq!(id, "dep-9");
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 3);
        assert_eq!(log[0].0, "PATCH");
        assert!(log[0].2.contains(&release.commit));
        assert!(log[1].1.ends_with("/applications/app-1/envs/bulk"));
        assert!(log[1].2.contains("AULORA_SERVER_IMAGE"));
        assert!(log[1].2.contains("@sha256:"));
        assert_eq!(log[2].0, "POST");
    }
}
