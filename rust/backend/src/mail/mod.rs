//! Outgoing mail over SMTP or Resend.
//!
//! Another feature calls [`enqueue`] inside its transaction. The queued copy is
//! sealed, because a mail can hold a code or a link that lets someone in.
mod letter;
mod mime;
mod send;
mod settings;

pub(crate) use letter::{Letter, address};
pub(crate) use send::Seen;
pub(crate) use settings::{configured, fingerprint};

use crate::{
    Address, Caller, Ctx, Error, Job, Module, Result, Run, State, access, http::Body, limit,
};
use aulora_api::{
    Id,
    access::InviteMail,
    identity::{ChangeMail, GetMailSettings, TestMail, path},
};
use aulora_crypto::{Context, scope};
use axum::{Json, Router, extract::State as Shared, routing::post};
use serde::{Deserialize, Serialize};
use serde_json::json;

const LETTER: &str = "mail.letter";

fn context(id: &str) -> Context {
    Context::new(LETTER).record(id)
}

/// Sends a letter soon after this transaction commits, and tries again if the
/// relay is down. Refuses if no relay is configured.
pub(crate) async fn enqueue(ctx: &mut Ctx, letter: &Letter) -> Result<()> {
    queue(ctx, letter, None).await
}

/// Like [`enqueue`]. What becomes of it is noted at the invite.
pub(crate) async fn enqueue_invite(ctx: &mut Ctx, letter: &Letter, invite: &Id) -> Result<()> {
    queue(ctx, letter, Some(invite.clone())).await
}

async fn queue(ctx: &mut Ctx, letter: &Letter, invite: Option<Id>) -> Result<()> {
    let state = ctx.state.clone();
    configured(&state, ctx.db()).await?;
    let id = ctx.new_id().to_string();
    let sealed = state
        .keys()
        .seal_string(&context(&id), &serde_json::to_string(letter)?)
        .map_err(anyhow::Error::from)?;
    let now = ctx.now;
    let job = Outgoing { id, sealed, invite };
    ctx.enqueue(&job, None, now).await
}

/// Like [`enqueue`], for news that isn't worth failing over.
pub(crate) async fn notify(ctx: &mut Ctx, letter: &Letter) -> Result<()> {
    let state = ctx.state.clone();
    match configured(&state, ctx.db()).await {
        Ok(_) => enqueue(ctx, letter).await,
        Err(Error::Failure(_)) => Ok(()),
        Err(e) => Err(e),
    }
}

#[derive(Serialize, Deserialize)]
struct Outgoing {
    id: String,
    sealed: String,
    /// The one that this letter brings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    invite: Option<Id>,
}

impl Job for Outgoing {
    const KIND: &'static str = "mail.send";
    const LANE: crate::Lane = crate::Lane::Letters;
    /// Over three to five hours. A relay can be away for that long, and one that doesn't
    /// know the sender yet may ask to come back after half an hour.
    const ATTEMPTS: i32 = 14;

    async fn run(self, run: &Run) -> Result<()> {
        let sent = self.send(&run.state).await;
        let Some(invite) = &self.invite else {
            return sent;
        };
        let failure = sent.err().map(Error::into_failure);
        let mail = match &failure {
            None => InviteMail::Sent,
            Some(failure) => {
                let reason = failure.message.clone();
                if run.attempt >= Self::ATTEMPTS {
                    InviteMail::Failed { reason }
                } else {
                    let reason = Some(reason);
                    InviteMail::Waiting { reason }
                }
            }
        };
        let mut ctx = run.begin().await?;
        access::invite_mailed(&mut ctx, invite, &mail).await?;
        ctx.commit().await?;
        failure.map_or(Ok(()), |failure| Err(Error::Failure(failure)))
    }
}

impl Outgoing {
    async fn send(&self, state: &State) -> Result<()> {
        let text = state
            .keys()
            .open_string(&context(&self.id), &self.sealed)
            .map_err(anyhow::Error::from)?;
        let letter: Letter = serde_json::from_str(&text)?;
        if letter.ends_at.is_some_and(|at| at <= state.now()) {
            // Whoever waited for it has asked for another one, or gave up.
            return match self.invite {
                Some(_) => Err(Error::conflict("It expired before it could be sent.")),
                None => Ok(()),
            };
        }
        let config = {
            let mut db = state.pool().acquire().await?;
            configured(state, &mut db).await?
        };
        // Twice at worst: once more if the server stops right after sending.
        send::deliver(state, &config, &letter, &self.id)
            .await
            .map_err(|e| Error::new(aulora_api::Code::Unavailable, e.message()))
    }
}

/// Sends one letter now, so that the owner sees at once whether it works.
async fn test(
    Shared(state): Shared<State>,
    caller: Caller,
    from: Address,
    Body(wire): Body<TestMail>,
) -> Result<Json<()>> {
    let now = state.now();
    let mut db = state.pool().acquire().await?;
    access::require_owner(&mut db, &caller.user, now).await?;
    limit::take(&mut db, now, &format!("mail.test:{}", from.as_str()), 10, 2).await?;
    drop(db);
    send_test(&state, Some(caller), &wire.to).await.map(Json)
}

/// Sends the test mail. Once a relay has accepted it, setup is complete.
pub(crate) async fn send_test(state: &State, caller: Option<Caller>, to: &str) -> Result<()> {
    let now = state.now();
    let config = {
        let mut db = state.pool().acquire().await?;
        configured(state, &mut db).await?
    };
    let letter = Letter::new(
        &address(to)?,
        "Aulora can send mail",
        "This is a test from your Aulora server. If you can read it, mail works.",
    );
    let id = crate::new_id(now);
    send::deliver(state, &config, &letter, id.as_str())
        .await
        .map_err(|e| Error::conflict(e.message()))?;
    // It proves nothing about settings that changed in the meantime.
    let mut ctx = Ctx::begin(state, caller).await?;
    if settings::tested(ctx.db(), &config, now).await? {
        sqlx::query("UPDATE setup SET mail_accepted_at = $1 WHERE mail_accepted_at IS NULL")
            .bind(now)
            .execute(ctx.db())
            .await?;
        access::audit(&mut ctx, "email.sendTest", None, json!({})).await?;
    }
    ctx.commit().await
}

/// Whether the relay answers and, if asked, takes the sign-in. Otherwise what
/// is wrong, in words for people.
pub(crate) async fn reach(state: &State, sign_in: bool) -> std::result::Result<Seen, String> {
    let config = async {
        let mut db = state.pool().acquire().await?;
        configured(state, &mut db).await
    };
    let config = config.await.map_err(|e| e.into_failure().message)?;
    let reached = send::reach(&config, send::own_name(state), sign_in).await;
    reached.map_err(|e| e.message().into())
}

async fn change(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<ChangeMail>,
) -> Result<Json<()>> {
    let mut ctx = Ctx::begin(&state, Some(caller.clone())).await?;
    let now = ctx.now;
    caller.again(ctx.db(), now, true).await?;
    access::require_owner(ctx.db(), &caller.user, now).await?;
    crate::identity::confirmed(&mut ctx).await?;
    // Not the host, the user or a secret.
    let saved = json!({"provider": wire.provider});
    settings::save(&mut ctx, &caller.user, wire).await?;
    access::audit(&mut ctx, "email.settings.update", None, saved).await?;
    ctx.commit().await?;
    Ok(Json(()))
}

pub fn module() -> Module {
    Module::new()
        .job::<Outgoing>()
        .sealed_field(("jobs", "payload", "sealed"), LETTER, "payload->>'id'")
        .sealed(
            "mail_settings",
            "password_sealed",
            scope::EMAIL_SETTING,
            "'smtp-password'",
        )
        .sealed(
            "mail_settings",
            "resend_key_sealed",
            scope::EMAIL_SETTING,
            "'resend-api-key'",
        )
        .query::<GetMailSettings>()
        .routes(
            Router::new()
                .route(path::MAIL, post(change))
                .route(path::MAIL_TEST, post(test)),
        )
}
