//! Asking the licensing server about the key, every half an hour. An answer
//! counts for an hour, so one missed try does no harm.
use super::{
    BILLED, LOST, PUBLIC_KEY, SERVER, Saved, Verdict, hash, is_key, load, month,
    proof::{self, Question},
};
use crate::{Ctx, Env, Job, Request, Result, Run, State, administration, new_id, outbound};
use aulora_api::licensing::LicenseState;
use aulora_crypto::{Context, scope};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

/// Far more than any answer needs.
const MAX_REPLY: usize = 64 * 1024;

const OFFLINE: &str = "Could not verify the license. Check server connectivity and try again.";
const REFUSED: &str =
    "The licensing server didn't accept the question. Try again later, or ask the licensor.";
const UNPROVEN: &str = "The licensing server's answer isn't signed for this key and server, so it \
                        wasn't used. Check that this machine's clock is right.";
const BAD_ADDRESS: &str = "AULORA_LICENSE_SERVER_URL must be an https address.";
const BAD_KEY: &str = "AULORA_LICENSE_PUBLIC_KEY must be an RSA public key in PEM form.";

/// The licensing server's address. Its answers name it as their issuer.
pub(super) fn server(env: &Env) -> Result<String, &'static str> {
    let url = env.get("AULORA_LICENSE_SERVER_URL").unwrap_or(SERVER);
    let url = url.strip_suffix('/').unwrap_or(url);
    match outbound::https_url(url) {
        Some(parsed) if parsed.scheme() == "https" => Ok(url.to_owned()),
        _ => Err(BAD_ADDRESS),
    }
}

/// One question about one key, and what became of it.
pub(super) struct Asked {
    key: String,
    key_hash: String,
    instance: String,
    at: i64,
    pub verdict: Result<Verdict, &'static str>,
}

/// Asks without holding a database connection. `None` without a key that the
/// licensing server could know.
pub(super) async fn ask(state: &State) -> Result<Option<Asked>> {
    let (row, instance, members) = {
        let mut db = state.pool().acquire().await?;
        let row = load(state, &mut db).await?;
        let (instance, members) = sqlx::query_as::<_, (Option<String>, i64)>(
            "SELECT id, (SELECT count(*) FROM members) FROM workspace",
        )
        .fetch_one(&mut *db)
        .await?;
        (row, instance, members)
    };
    let (Some(key_hash), Some(instance)) = (row.hash, instance) else {
        return Ok(None);
    };
    let (key, verdict) = match row.saved {
        Saved::Key(key) if is_key(&key) => {
            let verdict = exchange(state, &key, &instance, members).await;
            (key, verdict)
        }
        Saved::Lost => (String::new(), Err(LOST)),
        _ => return Ok(None),
    };
    Ok(Some(Asked {
        key,
        key_hash,
        instance,
        at: state.now(),
        verdict,
    }))
}

/// The request is that of 1.x.
async fn exchange(
    state: &State,
    key: &str,
    instance: &str,
    members: i64,
) -> Result<Verdict, &'static str> {
    let env = state.env();
    let server = server(env)?;
    let public = env.get("AULORA_LICENSE_PUBLIC_KEY").unwrap_or(PUBLIC_KEY);
    let public = proof::public_key(public).ok_or(BAD_KEY)?;
    let nonce: String = rand::random::<[u8; 24]>()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let body = json!({"instanceId": instance, "nonce": nonce, "members": members});
    let mut request = Request::post(
        format!("{server}/api/v1/licenses/validate"),
        "application/json",
        body.to_string(),
    )
    .header("authorization", format!("Bearer {key}"));
    request.timeout = Duration::from_secs(10);
    request.max_reply = MAX_REPLY;
    let reply = state.outbound().send(request).await.map_err(|_| OFFLINE)?;
    if !reply.ok() {
        return Err(REFUSED);
    }
    let reply: Value = serde_json::from_slice(&reply.body).map_err(|_| UNPROVEN)?;
    let token = reply["token"].as_str().ok_or(UNPROVEN)?;
    let question = Question {
        issuer: &server,
        key_hash: &hash(key),
        instance,
        nonce: &nonce,
    };
    proof::verify(token, &public, &question, state.now()).ok_or(UNPROVEN)
}

/// Stores what became of the question, unless the key was changed meanwhile or
/// a newer answer has come. A failed try leaves the last answer as it is.
pub(super) async fn save(ctx: &mut Ctx, asked: &Asked) -> Result<()> {
    let verdict = match &asked.verdict {
        Ok(verdict) => verdict,
        Err(problem) => {
            sqlx::query(
                "UPDATE license SET attempted_at = $2, problem = $3
                 WHERE key_hash = $1 AND coalesce(attempted_at, 0) <= $2",
            )
            .bind(&asked.key_hash)
            .bind(asked.at)
            .bind(problem)
            .execute(ctx.db())
            .await?;
            administration::changed(ctx, "license");
            return Ok(());
        }
    };
    let saved = sqlx::query(
        "UPDATE license SET verdict = $3, attempted_at = $2, problem = NULL
         WHERE key_hash = $1 AND coalesce((verdict->>'checkedAt')::bigint, 0) <= $2",
    )
    .bind(&asked.key_hash)
    .bind(asked.at)
    .bind(serde_json::to_value(verdict)?)
    .execute(ctx.db())
    .await?;
    if saved.rows_affected() == 0 {
        return Ok(());
    }
    administration::changed(ctx, "license");
    if verdict.state == LicenseState::Active
        && verdict.billing_model.as_deref() == Some(BILLED)
        && let Some(license) = &verdict.license_id
    {
        activate(ctx, asked, license).await?;
    }
    Ok(())
}

pub(super) fn report_context(license: &str) -> Context {
    Context::new(scope::LICENSE_REPORT_KEY).record(license)
}

/// Keeps a copy of the key for the reports, and opens this month, so that a
/// month without any activity is reported too.
async fn activate(ctx: &mut Ctx, asked: &Asked, license: &str) -> Result<()> {
    let (now, id) = (ctx.now, ctx.new_id());
    let known: Option<String> =
        sqlx::query_scalar("SELECT key_hash FROM license_report_keys WHERE license_id = $1")
            .bind(license)
            .fetch_optional(ctx.db())
            .await?;
    if known.as_ref() != Some(&asked.key_hash) {
        let sealed = ctx
            .state
            .keys()
            .seal_string(&report_context(license), &asked.key)
            .map_err(anyhow::Error::from)?;
        sqlx::query(
            "INSERT INTO license_report_keys (id, license_id, key_hash, sealed, instance_id,
                created_at) VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (license_id) DO UPDATE SET key_hash = excluded.key_hash,
                sealed = excluded.sealed",
        )
        .bind(id.as_str())
        .bind(license)
        .bind(&asked.key_hash)
        .bind(sealed)
        .bind(&asked.instance)
        .bind(now)
        .execute(ctx.db())
        .await?;
    }
    sqlx::query(
        "INSERT INTO license_months (id, license_id, month, created_at) VALUES ($1, $2, $3, $4)
         ON CONFLICT DO NOTHING",
    )
    .bind(new_id(now).as_str())
    .bind(license)
    .bind(month(now))
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(())
}

/// An outage is noted for the owner and is no failure of the job, which would
/// otherwise give up after a few tries.
async fn refresh(run: &Run) -> Result<()> {
    let Some(asked) = ask(&run.state).await? else {
        return Ok(());
    };
    let mut ctx = run.begin().await?;
    save(&mut ctx, &asked).await?;
    ctx.commit().await
}

#[derive(Serialize, Deserialize)]
pub(super) struct Refresh {}
impl Job for Refresh {
    const KIND: &'static str = "licensing.refresh";
    const LANE: crate::Lane = crate::Lane::Outside;
    const EVERY: Option<Duration> = Some(Duration::from_secs(30 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        refresh(run).await
    }
}

/// Once, right after a key was saved.
#[derive(Serialize, Deserialize)]
pub(super) struct Now {}
impl Job for Now {
    const KIND: &'static str = "licensing.refresh_now";
    const LANE: crate::Lane = crate::Lane::Outside;

    async fn run(self, run: &Run) -> Result<()> {
        refresh(run).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_gets_the_key() {
        let of = |url: &str| server(&Env::new([("AULORA_LICENSE_SERVER_URL", url)]));
        assert_eq!(server(&Env::default()).as_deref(), Ok(SERVER));
        assert_eq!(of("https://a.example/").as_deref(), Ok("https://a.example"));
        for bad in [
            "http://a.example",
            "http://localhost:1",
            "a.example",
            "https://169.254.1.1",
        ] {
            assert_eq!(of(bad), Err(BAD_ADDRESS), "{bad}");
        }
    }
}
