//! Sessions: how they start, how they end, and how fresh their proof is.
use super::{Client, MINUTE_MS, Private, factor, limited, password, secret};
use crate::{
    Answer, COOKIE, Caller, Ctx, Error, Handle, Result, Run, SETTLE, State, View,
    http::Body as Wire,
    licensing,
    session::{SESSION_MS, token_hash},
    stored_id,
};
use aulora_api::{
    Id, SessionOver,
    identity::{Confirm, Device, RevokeOthers, RevokeSession, Session, Sessions, SignIn},
};
use axum::{
    Json,
    body::{Body, to_bytes},
    extract::State as Shared,
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use futures_util::stream;

/// How long a proof lasts for sensitive changes.
const FRESH_MS: i64 = 10 * MINUTE_MS;
const MAX_DEVICE: usize = 80;
/// How long a session that is over is remembered, so that its device can hear why. Somebody can
/// leave a phone in a drawer for a season. Whoever comes back later hears nothing, and keeps what
/// they wrote there.
const REMEMBERED_MS: i64 = 90 * 24 * 60 * MINUTE_MS;
/// 400 days, the most that browsers accept.
const COOKIE_SECONDS: i64 = 400 * 24 * 60 * 60;

/// What a session last proved itself with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Proof {
    Password,
    Provider,
    Factor,
}

impl Proof {
    fn name(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Provider => "provider",
            Self::Factor => "factor",
        }
    }
}

fn short(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_DEVICE)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Starts a session. The caller has locked the user's row and checked every
/// factor that the account needs.
pub(super) async fn start(
    ctx: &mut Ctx,
    user: &Id,
    proof: Proof,
    device: &Device,
) -> Result<SignIn> {
    let (now, session, token) = (ctx.now, ctx.new_id(), secret());
    sqlx::query(
        "INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at, device,
            platform, seen_at, proven_at, proven_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $4, $4, $8)",
    )
    .bind(session.as_str())
    .bind(user.as_str())
    .bind(token_hash(&token))
    .bind(now)
    .bind(now + SESSION_MS)
    .bind(short(&device.name))
    .bind(short(&device.platform))
    .bind(proof.name())
    .execute(ctx.db())
    .await?;
    licensing::record(ctx.db(), user, now).await?;
    Ok(SignIn::Session {
        user: user.clone(),
        session,
        token: Some(token),
        removed: None,
    })
}

/// Hands a finished sign-in to the client. A browser gets the token only as a
/// cookie that its scripts can't read.
pub(super) fn respond(client: Client, mut sign_in: SignIn) -> Response {
    let mut cookie = None;
    if client == Client::Browser
        && let SignIn::Session { token, .. } = &mut sign_in
        && let Some(token) = token.take()
    {
        cookie = Some(set_cookie(&token));
    }
    let mut response = Private(Json(sign_in)).into_response();
    if let Some(cookie) = cookie {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    response
}

/// [`respond`] for a sign-in that also ended older sessions. The headers go out
/// at once and the body only after [`SETTLE`], when nothing more reaches those
/// sessions. A cookie that waited as long could replace the one of somebody who
/// has signed in in the same browser meanwhile.
pub(super) fn respond_settled(client: Client, sign_in: SignIn) -> Response {
    let (mut parts, body) = respond(client, sign_in).into_parts();
    // nginx would keep the headers until the body comes.
    parts
        .headers
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    let body = stream::once(async move {
        tokio::time::sleep(SETTLE).await;
        to_bytes(body, usize::MAX).await
    });
    Response::from_parts(parts, Body::from_stream(body))
}

/// `Lax` still sends it when someone follows a link to Aulora. What changes
/// anything also checks the page's origin.
///
/// It says nothing about how long the session lasts. Only the server decides that, with
/// each use. So it lives longer than any session, and a session in daily use doesn't
/// end because the browser has dropped the cookie.
///
/// Nothing ever deletes it, because an answer can't know whose cookie it meets
/// when it arrives. What is left of an ended session opens nothing, and the next
/// sign-in replaces it.
fn set_cookie(token: &str) -> HeaderValue {
    let cookie = format!(
        "{COOKIE}={token}; Path=/; Max-Age={COOKIE_SECONDS}; Secure; HttpOnly; SameSite=Lax"
    );
    HeaderValue::from_str(&cookie).expect("a token is URL-safe")
}

pub(super) enum Which<'a> {
    One(&'a Id),
    AllBut(&'a Id),
    All,
}

/// Ends sessions and lets other features clean up, such as push devices.
/// Returns how many ended. `over` is for their devices: see [`SessionOver`]. Of the rest, only
/// what is needed to know the session again stays.
///
/// Unless it is about one session, the sign-ins that wait for a second factor end too, and
/// they end first. One in its last step holds its row until it has started its session. So
/// this waits for it, and then sees that session. The other way round it would stay.
///
/// Don't hold a lock before that such a sign-in still needs: on the user or on the factor.
pub(super) async fn end(
    ctx: &mut Ctx,
    user: &Id,
    which: Which<'_>,
    over: Option<SessionOver>,
) -> Result<usize> {
    let (one, but) = match which {
        Which::One(session) => (Some(session.as_str()), None),
        Which::AllBut(session) => (None, Some(session.as_str())),
        Which::All => (None, None),
    };
    if one.is_none() {
        sqlx::query("DELETE FROM factor_challenges WHERE user_id = $1")
            .bind(user.as_str())
            .execute(ctx.db())
            .await?;
    }
    let ended: Vec<String> = sqlx::query_scalar(
        "UPDATE sessions SET revoked_at = $2, reason = $5, device = NULL, platform = NULL
         WHERE user_id = $1 AND revoked_at IS NULL
            AND ($3::text IS NULL OR id = $3) AND ($4::text IS NULL OR id <> $4)
         RETURNING id",
    )
    .bind(user.as_str())
    .bind(ctx.now)
    .bind(one)
    .bind(but)
    .bind(over.map(SessionOver::name))
    .fetch_all(ctx.db())
    .await?;
    let ended = ended
        .into_iter()
        .map(stored_id)
        .collect::<Result<Vec<_>>>()?;
    ctx.sessions_ended(user, &ended).await?;
    ctx.access_changed(Some(user));
    Ok(ended.len())
}

/// [`end`] for whoever replaces or removes a way in. Links that reset the password were
/// asked for with what is now gone, so they go too.
pub(super) async fn end_replaced(
    ctx: &mut Ctx,
    user: &Id,
    which: Which<'_>,
    over: Option<SessionOver>,
) -> Result<usize> {
    let ended = end(ctx, user, which, over).await?;
    sqlx::query("DELETE FROM password_resets WHERE user_id = $1")
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
    Ok(ended)
}

/// A session for a bot that has shown its token. The caller has locked the bot's
/// row in `users` and checked that it may act. No person proved anything, so it
/// isn't extended and never counts as confirmed.
pub(crate) async fn start_for_bot(ctx: &mut Ctx, bot: &Id, life: i64) -> Result<(String, i64)> {
    let (now, session, token) = (ctx.now, ctx.new_id(), secret());
    sqlx::query(
        "INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(session.as_str())
    .bind(bot.as_str())
    .bind(token_hash(&token))
    .bind(now)
    .bind(now + life)
    .execute(ctx.db())
    .await?;
    Ok((token, now + life))
}

/// Ends every session of a bot. The command has to set `REVOKES`.
pub(crate) async fn end_for_bot(ctx: &mut Ctx, bot: &Id) -> Result<()> {
    end(ctx, bot, Which::All, Some(SessionOver::Ended)).await?;
    Ok(())
}

/// Sessions that nobody used for a month end like any other.
pub(super) async fn end_expired(run: &Run) -> Result<()> {
    loop {
        let mut ctx = run.begin().await?;
        let expired: Option<(String, String)> = sqlx::query_as(
            "SELECT user_id, id FROM sessions WHERE revoked_at IS NULL AND expires_at <= $1
             ORDER BY expires_at LIMIT 1 FOR UPDATE SKIP LOCKED",
        )
        .bind(ctx.now)
        .fetch_optional(ctx.db())
        .await?;
        let Some((user, session)) = expired else {
            // A bot begins many, and never asks why one is over.
            sqlx::query(
                "DELETE FROM sessions WHERE revoked_at <= $1
                 OR (revoked_at <= $2 AND proven_at IS NULL)",
            )
            .bind(ctx.now - REMEMBERED_MS)
            .bind(ctx.now - SESSION_MS)
            .execute(ctx.db())
            .await?;
            return ctx.commit().await;
        };
        end(
            &mut ctx,
            &stored_id(user)?,
            Which::One(&stored_id(session)?),
            Some(SessionOver::RanOut),
        )
        .await?;
        ctx.commit().await?;
    }
}

/// Passes if the caller's session proved itself in the last ten minutes, and
/// with the second factor if the account has one. For sensitive commands.
pub(crate) async fn confirmed(ctx: &mut Ctx) -> Result<()> {
    let (session, since) = (ctx.caller()?.session.clone(), ctx.now - FRESH_MS);
    sqlx::query(
        "SELECT 1 FROM sessions s WHERE s.id = $1 AND s.proven_at > $2
            AND (s.proven_by = 'factor' OR NOT EXISTS (
                SELECT 1 FROM factors f WHERE f.account = s.user_id AND f.state <> 'pending'))",
    )
    .bind(session.as_str())
    .bind(since)
    .fetch_optional(ctx.db())
    .await?
    .map(|_| ())
    .ok_or_else(Error::confirm)
}

pub(super) async fn prove(ctx: &mut Ctx, session: &Id, proof: Proof) -> Result<()> {
    let now = ctx.now;
    sqlx::query("UPDATE sessions SET proven_at = $2, proven_by = $3 WHERE id = $1")
        .bind(session.as_str())
        .bind(now)
        .bind(proof.name())
        .execute(ctx.db())
        .await?;
    Ok(())
}

/// Checks the password or second factor of someone who is signed in.
pub(super) async fn confirm(
    Shared(state): Shared<State>,
    caller: Caller,
    Wire(wire): Wire<Confirm>,
) -> Result<Private<Json<()>>> {
    let user = &caller.user;
    limited(&state, &format!("confirm:{user}"), 10, 2).await?;
    let has_factor = {
        let mut db = state.pool().acquire().await?;
        factor::state(&mut db, user).await?.protects()
    };
    let proof = match wire {
        Confirm::Code(code) => {
            let mut ctx = Ctx::begin(&state, Some(caller.clone())).await?;
            let right = factor::check(&mut ctx, user, &code).await?;
            if right {
                let now = ctx.now;
                caller.again(ctx.db(), now, false).await?;
                prove(&mut ctx, &caller.session, Proof::Factor).await?;
            }
            // A wrong code is counted, so this commits either way.
            ctx.commit().await?;
            if !right {
                return Err(factor::wrong());
            }
            return Ok(Private(Json(())));
        }
        Confirm::Password(_) if has_factor => {
            return Err(Error::invalid("Enter a code from your authenticator app."));
        }
        Confirm::Password(password) => password,
    };
    let stored = {
        let mut db = state.pool().acquire().await?;
        password::stored(&mut db, user).await?
    };
    if stored.is_none() {
        return Err(Error::conflict(
            "This account has no password. Sign out and in again to confirm that it's you.",
        ));
    }
    if !password::matches(stored.clone(), proof).await? {
        return Err(Error::invalid("The password is wrong."));
    }
    let mut ctx = Ctx::begin(&state, Some(caller.clone())).await?;
    let now = ctx.now;
    caller.again(ctx.db(), now, false).await?;
    password::unchanged(&mut ctx, user, stored.as_deref()).await?;
    prove(&mut ctx, &caller.session, Proof::Password).await?;
    ctx.commit().await?;
    Ok(Private(Json(())))
}

/// Ends this session. A second try finds it gone, which is what it wanted.
///
/// It answers right after the commit, unlike what ends someone else's access:
/// only the device that asks relies on this answer. It leaves the cookie alone,
/// see [`set_cookie`].
pub(super) async fn sign_out(
    Shared(state): Shared<State>,
    caller: Caller,
) -> Result<Private<Json<()>>> {
    let mut ctx = Ctx::begin(&state, None).await?;
    let own = Which::One(&caller.session);
    end(&mut ctx, &caller.user, own, Some(SessionOver::Ended)).await?;
    ctx.commit().await?;
    Ok(Private(Json(())))
}

impl Handle for RevokeSession {
    const REVOKES: bool = true;
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let user = ctx.user()?;
        let one = Which::One(&self.session);
        match end(ctx, &user, one, Some(SessionOver::Ended)).await? {
            0 => Err(Error::not_found()),
            _ => Ok(()),
        }
    }
}

impl Handle for RevokeOthers {
    const REVOKES: bool = true;
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let caller = ctx.caller()?.clone();
        let others = Which::AllBut(&caller.session);
        end(ctx, &caller.user, others, Some(SessionOver::Ended)).await?;
        Ok(())
    }
}

type Row = (String, Option<String>, Option<String>, i64, Option<i64>);

impl Answer for Sessions {
    async fn run(self, view: &mut View) -> Result<Vec<Session>> {
        let (caller, now) = (view.caller.clone(), view.now);
        let rows = sqlx::query_as::<_, Row>(
            "SELECT id, device, platform, created_at, seen_at FROM sessions
             WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > $2
             ORDER BY coalesce(seen_at, created_at) DESC, id LIMIT 200",
        )
        .bind(caller.user.as_str())
        .bind(now)
        .fetch_all(view.db())
        .await?;
        rows.into_iter()
            .map(|(id, name, platform, created_at, seen_at)| {
                let id = stored_id(id)?;
                Ok(Session {
                    current: id == caller.session,
                    id,
                    device: Device {
                        name: name.unwrap_or_default(),
                        platform: platform.unwrap_or_default(),
                    },
                    created_at,
                    seen_at: seen_at.unwrap_or(created_at),
                })
            })
            .collect()
    }
}
