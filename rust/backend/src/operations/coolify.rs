//! Updates for a server that Coolify deploys: a backup, then the images and
//! the commit of a signed release, then a deployment.
use super::{UpdateRow, queue_backup};
use crate::{Ctx, Env, Error, Job, Outbound, Request, Result, Run, installation};
use aulora_api::operations::UpdateAction;
use aulora_operator::release::{self, Release};
use axum::http::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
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

/// In `host_updates.deployment` before Coolify was asked, so that after an interruption nobody
/// forgets that it may have been. It is no ID.
const ASKED: &str = "?";

impl Config {
    /// A deployment of this release that waits, runs or is done. The form is that of Coolify
    /// 4.7.13: `get_application_deployments` in `DeployController.php` and the model
    /// `ApplicationDeploymentQueue`. The newest comes first, and its commit is the one that the
    /// application had when somebody asked. Few, because each can bring its whole log.
    async fn under_way(&self, outbound: &Outbound, release: &Release) -> Result<Option<String>> {
        let path = format!("/deployments/applications/{}?take=5", self.application);
        let answer = self.ask(outbound, Method::GET, &path, None).await?;
        let list = answer["deployments"].as_array();
        let list = list.ok_or_else(|| Error::conflict("Coolify sent an unreadable answer."))?;
        Ok(list
            .iter()
            .filter(|item| item["commit"] == release.commit.as_str())
            // Not a preview of a pull request.
            .filter(|item| item["pull_request_id"].as_i64().unwrap_or(0) == 0)
            .filter(|item| {
                matches!(
                    item["status"].as_str(),
                    Some("queued" | "in_progress" | "finished")
                )
            })
            .find_map(|item| item["deployment_uuid"].as_str())
            .filter(|id| is_token(id))
            .map(str::to_owned))
    }

    /// Deploys, unless an earlier attempt did. `again` if one was interrupted.
    async fn deploy_once(
        &self,
        outbound: &Outbound,
        release: &Release,
        again: bool,
    ) -> Result<String> {
        if again {
            let found = self.under_way(outbound, release).await.map_err(|_| {
                Error::conflict(
                    "The update was interrupted while Coolify was asked to deploy, and Coolify \
                     doesn't say whether it does. Look there before you try again.",
                )
            })?;
            if let Some(id) = found {
                return Ok(id);
            }
        }
        self.deploy(outbound, release).await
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
            // The update before this one may have ended without a word, such as after hours or
            // while nobody could ask Coolify. The version that runs says how. Without this, the
            // backup below would take the place of the only way back from it.
            let running = ctx.state.settings().version.clone();
            proved(ctx.db(), &running, now).await?;
            let backup = queue_backup(ctx.db(), now, "update", None)
                .await?
                .to_string();
            sqlx::query("UPDATE backup_runs SET update_to = $2 WHERE id = $1")
                .bind(&backup)
                .bind(&version)
                .execute(ctx.db())
                .await?;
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

/// This version runs, so the backup from before it was installed is the way back from it. The
/// one from the update before may go. After several attempts it is the newest whose dump has other
/// migrations than this version: a later one can be from after an earlier attempt had landed. If
/// the version brought no migration, nobody needs a dump to go back.
pub(super) async fn proved(db: &mut PgConnection, version: &str, now: i64) -> sqlx::Result<()> {
    let shape = installation::fingerprint(&mut *db).await?;
    sqlx::query(
        "UPDATE backup_runs SET accepted_at = $2 WHERE accepted_at IS NULL AND id = (
            SELECT id FROM backup_runs WHERE update_to = $1
                AND state IN ('succeeded', 'incomplete')
            ORDER BY coalesce(dump_shape <> $3, false) DESC, requested_at DESC LIMIT 1)",
    )
    .bind(version)
    .bind(now)
    .bind(shape)
    .execute(db)
    .await?;
    Ok(())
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

/// The state of the backup before the update. One that has lost only what the one before it had
/// lost too counts as whole, because somebody has been told. The runner compared the files by
/// their names, because one can come back while another goes.
pub(super) async fn backed_up(pool: &PgPool, id: &str) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT CASE WHEN state = 'incomplete' AND newly_lost = 0 THEN 'succeeded' ELSE state END
         FROM backup_runs WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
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
        // However long it took, and whatever Coolify says by now.
        if late
            && let Self::Install { version, .. } | Self::Watch { version } = self
            && state.settings().version == *version
        {
            return Ok(Next::Installed);
        }
        if late && !matches!(self, Self::Check) {
            return Err(Error::conflict(
                "The update isn't done after an hour. Look at Coolify before you try again.",
            ));
        }
        match self {
            Self::Check => Ok(Next::Found(newest(env, outbound).await?)),
            // This is the new server already, and the old one couldn't say that it asked.
            Self::Install { version, .. } if state.settings().version == *version => {
                Ok(Next::Installed)
            }
            Self::Install { backup, version } => {
                match backed_up(state.pool(), backup).await?.as_deref() {
                    Some("requested" | "running") => {
                        return Ok(Next::Wait(Self::Install {
                            backup: backup.clone(),
                            version: version.clone(),
                        }));
                    }
                    Some("succeeded") => {}
                    Some("incomplete") => {
                        return Err(Error::conflict(
                            "Stored files are missing that were still whole at the backup before, \
                             so nothing was changed. If they can't be had back, start the update \
                             again, and it goes on without them.",
                        ));
                    }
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
                let again = row.deployment.as_deref() == Some(ASKED);
                sqlx::query("UPDATE host_updates SET deployment = $1")
                    .bind(ASKED)
                    .execute(state.pool())
                    .await?;
                let id = config.deploy_once(outbound, &release, again).await?;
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
            Ok(Next::Installed) => {
                proved(ctx.db(), &current, now).await?;
                set(&mut ctx, "idle", None, None).await?;
            }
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
    struct Coolify(Log, Value);
    impl HttpClient for Coolify {
        fn send(&self, request: Request) -> Sending<'_> {
            let deploy = request.url.contains("/deploy?");
            let request_is_list = request.url.contains("/deployments/applications/");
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
            } else if request_is_list {
                self.1.clone()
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
        let outbound = Outbound::new(Arc::new(Coolify(log.clone(), Value::Null)));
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

    #[tokio::test]
    async fn an_interrupted_attempt_deploys_only_once() {
        let release = release::example("2.1.0");
        // As Coolify 4.7.13 answers, with made-up values.
        let of = |status: &str, commit: &str, pull: i64| {
            json!({"count": 12, "deployments": [{
                "id": 4711, "application_id": "17", "deployment_uuid": "dep-1",
                "pull_request_id": pull, "docker_registry_image_tag": null,
                "configuration_hash": null, "configuration_snapshot": null,
                "configuration_diff": null, "force_rebuild": false, "commit": commit,
                "status": status, "is_webhook": false, "is_api": true, "is_mcp": false,
                "created_at": "2026-12-28T03:00:00.000000Z",
                "updated_at": "2026-12-28T03:00:05.000000Z", "finished_at": null,
                "current_process_id": null, "restart_only": false, "git_type": null,
                "server_id": 3, "application_name": "aulora", "server_name": "synthetic",
                "deployment_url": "/project/a/environment/b/application/app-1/deployment/dep-1",
                "destination_id": "2", "only_this_server": false,
                "parent_deployment_uuid": null, "rollback": false, "commit_message": null,
            }]})
        };
        let run = |status: &str, commit: &str| of(status, commit, 0);
        let commit = release.commit.as_str();
        for (again, list, id, deploys) in [
            (false, Value::Null, Some("dep-9"), 1),
            (true, run("in_progress", commit), Some("dep-1"), 0),
            (true, run("finished", commit), Some("dep-1"), 0),
            (true, run("queued", commit), Some("dep-1"), 0),
            (true, run("failed", commit), Some("dep-9"), 1),
            (true, run("cancelled-by-user", commit), Some("dep-9"), 1),
            (true, run("skipped", commit), Some("dep-9"), 1),
            (true, of("in_progress", commit, 7), Some("dep-9"), 1),
            (true, run("in_progress", "another"), Some("dep-9"), 1),
            (
                true,
                json!({"count": 0, "deployments": []}),
                Some("dep-9"),
                1,
            ),
            // Nobody knows, so an owner has to look.
            (true, json!({"message": "Unauthenticated."}), None, 0),
        ] {
            let log = Log::default();
            let shown = format!("{again} {list}");
            let outbound = Outbound::new(Arc::new(Coolify(log.clone(), list)));
            let config = Config::from_env(&env("https://c.example"));
            let config = config.unwrap().ok().unwrap();
            let done = config.deploy_once(&outbound, &release, again).await;
            assert_eq!(done.ok().as_deref(), id, "{shown}");
            let log = log.lock().unwrap();
            let asked = log.iter().filter(|call| call.1.contains("/deploy?"));
            assert_eq!(asked.count(), deploys, "{shown}");
        }
    }
}
