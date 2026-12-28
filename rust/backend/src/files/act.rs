//! What reads or writes content. These are routes and not commands, because they talk
//! to the storage or to Drive, which no command may do while it holds its locks. The
//! log applies each at most once for its save ID.
use super::{
    MAX_FILE, drive, edit, format_of, from_log,
    host::{access, actor},
    log, to_format,
};
use crate::{
    Caller, Error, Result, State,
    attachments::{link, serve, take},
    command::in_epoch,
    http,
};
use aulora_api::{
    Code, Id,
    files::{self as api, Action, Decision, Once, Saved, Side},
};
use aulora_files::{Actor, Choice, Fork, Receipt};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, State as Shared},
    http::HeaderMap,
    response::Response,
    routing::{get, post},
};
use futures_util::stream;
use serde_json::Value;

/// A long list of edits fits. Content comes as an upload.
const MOST_JSON: usize = 4 * 1024 * 1024;
/// Access is checked again after this much of a download.
const STEP: usize = 1024 * 1024;

pub(super) trait Act: Action {
    fn act(
        self,
        state: &State,
        caller: &Caller,
    ) -> impl Future<Output = Result<Self::Output>> + Send;
}

async fn run<A: Act>(
    Shared(state): Shared<State>,
    caller: Caller,
    http::Body(args): http::Body<Value>,
) -> Result<Json<A::Output>> {
    // Serde's message can quote the input, which may be private.
    let action: A = serde_json::from_value(args)
        .map_err(|_| Error::invalid("The request has missing or malformed fields."))?;
    action.act(&state, &caller).await.map(Json)
}

fn route<A: Act>(router: Router<State>) -> Router<State> {
    router.route(A::PATH, post(run::<A>))
}

pub(super) fn routes() -> Router<State> {
    let mut router = Router::new();
    router = route::<api::Create>(router);
    router = route::<api::Save>(router);
    router = route::<api::Edit>(router);
    router = route::<api::Outline>(router);
    router = route::<api::Restore>(router);
    router = route::<api::Resolve>(router);
    router = route::<api::Link>(router);
    router = route::<api::Decide>(router);
    router = route::<api::GetLink>(router);
    router
        .layer(DefaultBodyLimit::max(MOST_JSON))
        .route(&format!("{}/{{token}}", api::CONTENT), get(download))
}

/// The caller, for something new. An old epoch still gets the answer to what was done.
fn author(state: &State, caller: &Caller, once: &Once) -> Result<Actor> {
    let epoch = match in_epoch(once.epoch, state.now()) {
        Ok(()) => once.epoch,
        // With another epoch than the command's, the log only answers for the past.
        Err(e) if e.code() == Code::Expired => once.epoch.wrapping_add(1),
        Err(e) => return Err(e),
    };
    Ok(actor(caller, epoch))
}

fn saved(receipt: Receipt) -> Result<Saved> {
    let fork = receipt.fork.map(|(file, _)| crate::stored_id(file));
    Ok(Saved {
        revision: receipt.revision,
        head: receipt.head,
        conflict: receipt.conflict,
        fork: fork.transpose()?,
    })
}

async fn uploaded(state: &State, caller: &Caller, upload: &Id) -> Result<Vec<u8>> {
    take(state, &caller.user, upload, MAX_FILE as u64).await
}

impl Act for api::Create {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        let actor = author(state, caller, &self.once)?;
        let _room = state.files().room().await?;
        let bytes = uploaded(state, caller, &self.upload).await?;
        let command = aulora_files::Create {
            file: self.file.to_string(),
            save: self.once.save.to_string(),
            epoch: self.once.epoch,
            name: self.name.trim().to_owned(),
            format: to_format(self.format),
            access: access(&caller.user, &self.place, &self.people),
        };
        let done = log(state).await?.create(&actor, command, &bytes).await;
        saved(done.map_err(from_log)?)
    }
}

async fn save(
    state: &State,
    actor: &Actor,
    file: &Id,
    once: &Once,
    base: i64,
    bytes: &[u8],
) -> Result<Saved> {
    let command = aulora_files::Save {
        file: file.to_string(),
        save: once.save.to_string(),
        epoch: once.epoch,
        base,
    };
    let done = log(state).await?.save(actor, command, bytes).await;
    let done = saved(done.map_err(from_log)?)?;
    drive::wake(state, file).await?;
    Ok(done)
}

impl Act for api::Save {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        let actor = author(state, caller, &self.once)?;
        let _room = state.files().room().await?;
        let bytes = uploaded(state, caller, &self.upload).await?;
        save(state, &actor, &self.file, &self.once, self.base, &bytes).await
    }
}

/// All bytes of one version that the actor may read.
async fn version(state: &State, actor: &Actor, file: &Id, revision: i64) -> Result<Vec<u8>> {
    let bytes = log(state)
        .await?
        .bytes(actor, file.as_str(), revision)
        .await;
    Ok(bytes.map_err(from_log)?.into_bytes())
}

impl Act for api::Restore {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        let actor = author(state, caller, &self.once)?;
        let _room = state.files().room().await?;
        let bytes = version(state, &actor, &self.file, self.revision).await?;
        save(state, &actor, &self.file, &self.once, self.base, &bytes).await
    }
}

/// The format of a file, and the editor that this server has for it.
async fn editor(
    state: &State,
    file: &Id,
) -> Result<(api::Format, std::sync::Arc<dyn edit::Editor>)> {
    let format: Option<String> = sqlx::query_scalar("SELECT format FROM files WHERE id = $1")
        .bind(file.as_str())
        .fetch_optional(state.pool())
        .await?;
    let format = format_of(&format.ok_or_else(Error::not_found)?)?;
    let editor = edit::editor(state, format)
        .ok_or_else(|| Error::invalid("This server can't edit files of this kind."))?;
    Ok((format, editor))
}

/// Runs an editor away from the requests, since it reads bytes from strangers and may
/// take a while.
async fn work<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, edit::Refusal> + Send + 'static,
) -> Result<T> {
    let done = tokio::task::spawn_blocking(work).await;
    let done = done.map_err(|_| Error::invalid("The file couldn't be read."))?;
    done.map_err(|refusal| Error::invalid(format!("That can't be edited: {}.", refusal.0)))
}

impl Act for api::Edit {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        let actor = author(state, caller, &self.once)?;
        let _room = state.files().room().await?;
        // First, so that nobody learns of a file that they may not read.
        let bytes = version(state, &actor, &self.file, self.base).await?;
        let (format, editor) = editor(state, &self.file).await?;
        let edits = self.edits;
        let bytes = work(move || editor.apply(format, &bytes, &edits)).await?;
        save(state, &actor, &self.file, &self.once, self.base, &bytes).await
    }
}

impl Act for api::Outline {
    async fn act(self, state: &State, caller: &Caller) -> Result<Value> {
        let _room = state.files().room().await?;
        let bytes = version(state, &actor(caller, 0), &self.file, self.revision).await?;
        let (format, editor) = editor(state, &self.file).await?;
        work(move || editor.outline(format, &bytes)).await
    }
}

impl Act for api::Resolve {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        let actor = author(state, caller, &self.once)?;
        let _room = state.files().room().await?;
        let mut merged = None;
        let choice = match self.decision {
            Decision::Keep {
                side: Side::Current,
            } => Choice::Head,
            Decision::Keep { side: Side::Other } => Choice::Branch,
            Decision::Merged { upload } => {
                merged = Some(uploaded(state, caller, &upload).await?);
                Choice::Merged
            }
            Decision::KeepBoth {
                side,
                file,
                name,
                place,
                people,
            } => Choice::KeepBoth(Fork {
                keep: match side {
                    Side::Current => aulora_files::Side::Head,
                    Side::Other => aulora_files::Side::Branch,
                },
                file: file.to_string(),
                name: name.trim().to_owned(),
                access: access(&caller.user, &place, &people),
            }),
        };
        let command = aulora_files::Resolve {
            file: self.file.to_string(),
            save: self.once.save.to_string(),
            epoch: self.once.epoch,
            conflict: self.conflict,
            head: self.head,
            tip: self.tip,
            choice,
        };
        let log = log(state).await?;
        let done = log.resolve(&actor, command, merged.as_deref()).await;
        let done = saved(done.map_err(from_log)?)?;
        // For a linked file the decision goes to Drive.
        drive::wake(state, &self.file).await?;
        Ok(done)
    }
}

/// What a content token opens.
pub(super) fn token(state: &State, caller: &Caller, file: &Id, revision: i64) -> Result<String> {
    let what = format!("version:{file}:{revision}");
    let token = link::issue(state, caller, what, state.now())?;
    Ok(format!("{}/{token}", api::CONTENT))
}

async fn download(
    Shared(state): Shared<State>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    let ticket = link::redeem(&state, &token)?;
    let mut parts = ticket.what.split(':');
    let (Some("version"), Some(file), Some(revision)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err(Error::not_found());
    };
    let revision: i64 = revision.parse().map_err(|_| Error::not_found())?;
    // The log proves the session, and asks for access again as the bytes go out.
    let session = ticket.session().as_str().as_bytes().to_vec();
    let actor = Actor::new(ticket.user.as_str(), session, 0);
    let room = state.files().download().await?;
    let bytes = log(&state).await?.bytes(&actor, file, revision).await;
    let bytes = bytes.map_err(from_log)?.chunk(STEP);
    let size = bytes.len() as u64;
    let Ok(range) = serve::range(&headers, size) else {
        return serve::unsatisfiable(size);
    };
    let (name, format): (String, String) =
        sqlx::query_as("SELECT name, format FROM files WHERE id = $1")
            .bind(file)
            .fetch_one(state.pool())
            .await?;
    let name = super::host::open_name(&state, file, &name);
    let format = to_format(format_of(&format)?);
    let sending = serve::Sending {
        name: name.as_deref(),
        mime: format.mime(),
        size,
        range: range.clone(),
        inline: true,
    };
    let bytes = match range {
        Some(range) => bytes.range(range.start as usize, range.end as usize),
        None => bytes,
    };
    // The place in memory is given back when the last byte is out.
    let body = stream::try_unfold((bytes, room), |(mut bytes, room)| async move {
        let step = match bytes.next().await {
            Ok(step) => step.map(Bytes::copy_from_slice),
            Err(e) => {
                let failure = from_log(e).into_failure();
                return Err(std::io::Error::other(failure.message));
            }
        };
        Ok(step.map(|step| (step, (bytes, room))))
    });
    sending.response(Body::from_stream(body))
}
