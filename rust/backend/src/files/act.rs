//! What reads or writes content. These are routes and not commands, because they talk
//! to the storage or to Drive, which no command may do while it holds its locks. The
//! log applies each at most once for its save ID.
use super::{
    MAX_FILE,
    asked::{Asked, Noted},
    busy, drive,
    edit::{self, Author, Change, Changed, Refusal},
    engines, format_of, from_log,
    host::{access, actor, fork_access, open_name},
    images, log, pages,
    rights::{self, Hold},
    to_format,
};
use crate::{
    Caller, Error, Result, State,
    attachments::{link, serve, take},
    command::in_epoch,
    http, limit,
    seats::tap,
};
use aulora_api::{
    Code, Id,
    documents::TextKind,
    files::{self as api, Action, Decision, Edited, Once, Saved, Side, Viewed},
};
use aulora_files::{Actor, Attach, Choice, Fork, Receipt, detect, settled};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State as Shared},
    http::HeaderMap,
    response::Response,
    routing::{get, post},
};

/// A long list of edits fits. Content comes as an upload.
const MOST_JSON: usize = 4 * 1024 * 1024;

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
    sent: http::Kept<A>,
) -> Result<Json<A::Output>> {
    // Most of them write something, as a command does. Whoever only reads asks far less often.
    state.usage().change(&caller.user)?;
    // A long list of edits can wait for others with all of it in memory.
    let _place = sent.place;
    sent.value.act(&state, &caller).await.map(Json)
}

fn route<A: Act>(router: Router<State>) -> Router<State> {
    router.route(A::PATH, post(run::<A>))
}

pub(super) fn routes() -> Router<State> {
    let mut router = Router::new();
    router = route::<api::Create>(router);
    router = route::<api::New>(router);
    router = route::<api::Save>(router);
    router = route::<api::Edit>(router);
    router = route::<api::View>(router);
    router = route::<api::Restore>(router);
    router = route::<api::Resolve>(router);
    router = route::<api::Link>(router);
    router = route::<api::GetPicked>(router);
    router = route::<api::GetDriveHistory>(router);
    router = route::<api::Import>(router);
    router = route::<api::AddGoogle>(router);
    router = route::<api::OpenGoogle>(router);
    router = route::<api::ViewGoogle>(router);
    router = route::<api::CopyGoogle>(router);
    router = route::<api::ReadGoogle>(router);
    router = route::<api::EditGoogle>(router);
    router = route::<api::RefreshCopy>(router);
    router = route::<api::Decide>(router);
    router = route::<api::GetLink>(router);
    router = route::<api::GetPages>(router);
    router = route::<api::GetImages>(router);
    router = route::<api::GetPageText>(router);
    router = route::<api::GetTells>(router);
    router = route::<api::CopyClean>(router);
    router = route::<api::CopyDrawn>(router);
    router
        .layer(DefaultBodyLimit::max(MOST_JSON))
        .route(&format!("{}/{{token}}", api::CONTENT), get(download))
        .route(
            &format!("{}/{{token}}/image", api::CONTENT),
            get(images::image),
        )
        .route(
            &format!("{}/{{token}}/{{page}}/{{width}}", api::CONTENT),
            get(pages::picture),
        )
}

/// The caller, for something new. An old epoch still gets the answer to what was done.
pub(super) fn author(state: &State, caller: &Caller, once: &Once) -> Result<Actor> {
    let epoch = match in_epoch(once.epoch, state.now()) {
        Ok(()) => once.epoch,
        // With another epoch than the command's, the log only answers for the past.
        Err(e) if e.code() == Code::Expired => once.epoch.wrapping_add(1),
        Err(e) => return Err(e),
    };
    Ok(actor(caller, epoch))
}

pub(super) fn saved(receipt: Receipt) -> Result<Saved> {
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
        let (name, upload) = (&self.name, &self.upload);
        let asked = (
            "create",
            name,
            self.format,
            &self.place,
            &self.people,
            upload,
        );
        let asked = Asked::new(state, caller, (&self.file, &self.once.save), &asked).await?;
        if let Some(done) = asked.done(state, caller).await? {
            return Ok(done);
        }
        let _room = state.files().room(&caller.user).await?;
        let bytes = uploaded(state, caller, &self.upload).await?;
        let format = settled(to_format(self.format), &bytes)
            .await
            .map_err(from_log)?;
        let command = aulora_files::Create {
            file: self.file.to_string(),
            save: self.once.save.to_string(),
            epoch: self.once.epoch,
            name: self.name.trim().to_owned(),
            format,
            access: access(&caller.user, &self.place, &self.people),
        };
        let log = log(state).await?;
        let done = log.create_with(&actor, command, &bytes, &asked).await;
        saved(done.map_err(from_log)?)
    }
}

impl Act for api::New {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        let actor = author(state, caller, &self.once)?;
        // Nobody's file is read for this, and the same bytes come out every time.
        let bytes = engines::blank(self.format).map_err(refused)?;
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
    (bytes, attach): (&[u8], &dyn Attach),
) -> Result<Saved> {
    let command = aulora_files::Save {
        file: file.to_string(),
        save: once.save.to_string(),
        epoch: once.epoch,
        base,
    };
    let log = log(state).await?;
    let done = log.save_with(actor, command, bytes, attach).await;
    let done = saved(done.map_err(from_log)?)?;
    drive::wake(state, file).await?;
    Ok(done)
}

impl Act for api::Save {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        let actor = author(state, caller, &self.once)?;
        let asked = ("save", self.base, &self.upload);
        let asked = Asked::new(state, caller, (&self.file, &self.once.save), &asked).await?;
        if let Some(done) = asked.done(state, caller).await? {
            drive::wake(state, &self.file).await?;
            return Ok(done);
        }
        let _room = state.files().room(&caller.user).await?;
        let bytes = uploaded(state, caller, &self.upload).await?;
        let new = (&bytes[..], &asked as &dyn Attach);
        save(state, &actor, &self.file, &self.once, self.base, new).await
    }
}

/// All bytes of one version that the actor may read.
pub(super) async fn version(
    state: &State,
    actor: &Actor,
    file: &Id,
    revision: i64,
) -> Result<Vec<u8>> {
    let bytes = log(state)
        .await?
        .bytes(actor, file.as_str(), revision)
        .await;
    Ok(bytes.map_err(from_log)?.into_bytes())
}

impl Act for api::Restore {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        let actor = author(state, caller, &self.once)?;
        let asked = ("restore", self.base, self.revision);
        let asked = Asked::new(state, caller, (&self.file, &self.once.save), &asked).await?;
        if let Some(done) = asked.done(state, caller).await? {
            drive::wake(state, &self.file).await?;
            return Ok(done);
        }
        let _room = state.files().room(&caller.user).await?;
        let bytes = version(state, &actor, &self.file, self.revision).await?;
        let new = (&bytes[..], &asked as &dyn Attach);
        save(state, &actor, &self.file, &self.once, self.base, new).await
    }
}

/// What a file is, and the editor that this server has for it.
pub(super) struct Edits {
    pub(super) format: api::Format,
    kind: TextKind,
    pub(super) editor: std::sync::Arc<dyn edit::Editor>,
}

pub(super) async fn editor(state: &State, file: &Id) -> Result<Edits> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT format, name FROM files WHERE id = $1")
            .bind(file.as_str())
            .fetch_optional(state.pool())
            .await?;
    let (format, name) = row.ok_or_else(Error::not_found)?;
    let format = format_of(&format)?;
    let editor = edit::editor(state, format)
        .ok_or_else(|| Error::invalid("This server can't edit files of this kind."))?;
    let name = open_name(state, file.as_str(), &name);
    Ok(Edits {
        format,
        kind: engines::kind(name.as_deref()),
        editor,
    })
}

pub(super) fn refused(why: Refusal) -> Error {
    match why {
        Refusal::No(why) | Refusal::Moved(why) => {
            Error::invalid(format!("That doesn't work: {why}."))
        }
        Refusal::Busy => busy(),
    }
}

/// Runs an editor away from the requests, since it reads bytes from strangers and may
/// take a while.
pub(super) async fn work<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Refusal> + Send + 'static,
) -> Result<Result<T, Refusal>> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|_| Error::invalid("The file couldn't be read."))
}

/// What an edit came to before, if this is a repeat of one. The caller may read the file.
async fn edited(state: &State, file: &Id, save: &Id, digest: &[u8]) -> Result<Option<Edited>> {
    type Row = (Vec<u8>, bool, bool, Option<i64>, Option<i64>, Option<i64>);
    let row: Option<Row> = sqlx::query_as(
        "SELECT e.digest, e.merged, e.stale_charts, r.revision_id, r.head_id, r.conflict_id
         FROM file_edits e LEFT JOIN file_receipts r USING (file_id, save_id)
         WHERE e.file_id = $1 AND e.save_id = $2",
    )
    .bind(file.as_str())
    .bind(save.as_str())
    .fetch_optional(state.pool())
    .await?;
    let Some((known, merged, stale_charts, revision, head, conflict)) = row else {
        return Ok(None);
    };
    if known != digest {
        return Err(from_log(aulora_files::Error::Reused));
    }
    Ok(revision.zip(head).map(|(revision, head)| Edited::Saved {
        saved: Saved {
            revision,
            head,
            conflict,
            fork: None,
        },
        merged,
        stale_charts,
    }))
}

/// The conflict in which this version waits beside the current one.
async fn waiting(state: &State, file: &Id, tip: i64) -> Result<Option<i64>> {
    let conflict: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM file_conflicts
         WHERE file_id = $1 AND tip = $2 AND resolved_by IS NULL ORDER BY id LIMIT 1",
    )
    .bind(file.as_str())
    .bind(tip)
    .fetch_optional(state.pool())
    .await?;
    Ok(conflict)
}

/// Says whose edit it is and what is asked, whatever the epoch.
fn digest(edit: &api::Edit, log: &super::Log, caller: &Caller) -> Result<Vec<u8>> {
    let asked = (&caller.user, edit.base, &edit.edits, edit.beside);
    Ok(log.digests().tag("edit", &serde_json::to_vec(&asked)?))
}

/// The bytes that the edits were made to, and what came of them.
type Made = (Vec<u8>, Result<Changed, Refusal>);

/// A version beside the one that edits were written for.
#[derive(Clone, Copy)]
enum Beside {
    /// The current one. The edits go into this one if they still fit.
    Head(i64),
    /// The other one of a conflict, from which they take over something.
    Other(i64),
}

/// Makes the edits to the version they were written for, or to a newer one.
async fn make(
    state: &State,
    actor: &Actor,
    caller: &Caller,
    edit: &api::Edit,
    beside: Option<Beside>,
) -> Result<Made> {
    let base = version(state, actor, &edit.file, edit.base).await?;
    let Edits {
        format,
        kind,
        editor,
    } = editor(state, &edit.file).await?;
    let (mut current, mut other) = (None, None);
    match beside {
        Some(Beside::Head(head)) => {
            current = Some(version(state, actor, &edit.file, head).await?);
        }
        Some(Beside::Other(tip)) => {
            other = Some(version(state, actor, &edit.file, tip).await?);
        }
        None => {}
    }
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM accounts WHERE user_id = $1")
        .bind(caller.user.as_str())
        .fetch_optional(state.pool())
        .await?;
    let change = Change {
        format,
        kind,
        base,
        head: current,
        other,
        edits: edit.edits.clone(),
        by: Author {
            name: name.unwrap_or_else(|| caller.user.to_string()),
            at: state.now(),
        },
    };
    let made = work(move || {
        let done = editor.apply(&change);
        Ok((change.head.unwrap_or(change.base), done))
    });
    made.await?.map_err(refused)
}

impl Act for api::Edit {
    async fn act(self, state: &State, caller: &Caller) -> Result<Edited> {
        let actor = author(state, caller, &self.once)?;
        let log = log(state).await?;
        // First, so that nobody learns of a file that they may not read, or has the server
        // work on one that they may not change. The save asks again.
        let right = {
            let mut db = state.pool().acquire().await?;
            let file = self.file.as_str();
            rights::reads(&mut db, &caller.user, file, Hold::No, state.now()).await?
        };
        if !right.edit {
            // They can read it, so this tells them nothing new. After "not found" their app would
            // forget what they typed.
            let why = "You can read this file, but not change it.";
            return Err(Error::new(Code::Denied, why));
        }
        let digest = digest(&self, log, caller)?;
        // One after another, so that each goes into what the one before it saved.
        let _turn = state.files().turn(format!("edit:{}", self.file)).await?;
        if let Some(done) = edited(state, &self.file, &self.once.save, &digest).await? {
            return Ok(done);
        }
        if actor.epoch != self.once.epoch {
            return Err(from_log(aulora_files::Error::Expired));
        }
        engine_turn(state, caller).await?;
        let _room = state.files().room(&caller.user).await?;
        let head = log.head(&actor, self.file.as_str()).await;
        let head = head.map_err(from_log)?.id;
        // More of a version that waits for a decision goes into that one. In the current version it
        // would be apart from the rest, and lost with the decision for the other.
        let waits = if self.beside {
            waiting(state, &self.file, self.base).await?
        } else {
            None
        };
        let newer = (head != self.base && waits.is_none()).then_some(head);
        let (mut on, mut merged) = (head, newer.is_some());
        let (mut before, mut done) =
            make(state, &actor, caller, &self, newer.map(Beside::Head)).await?;
        if let Err(Refusal::Moved(why)) = &done {
            if !self.beside {
                return Ok(Edited::Moved {
                    head,
                    why: format!("That doesn't fit any more: {why}."),
                });
            }
            (on, merged) = (self.base, false);
            (before, done) = make(state, &actor, caller, &self, None).await?;
        }
        if waits.is_some() {
            on = self.base;
        }
        let done = done.map_err(refused)?;
        let stale_charts = done.stale_charts;
        if done.bytes == before {
            // It is that way already, so there is no new version.
            let saved = Saved {
                revision: on,
                head,
                conflict: waits,
                fork: None,
            };
            return Ok(Edited::Saved {
                saved,
                merged,
                stale_charts,
            });
        }
        drop(before);
        let noted = Noted {
            file: self.file.clone(),
            save: self.once.save.clone(),
            digest,
            merged,
            stale_charts,
        };
        let new = (&done.bytes[..], &noted as &dyn Attach);
        let saved = save(state, &actor, &self.file, &self.once, on, new).await?;
        Ok(Edited::Saved {
            saved,
            merged,
            stale_charts,
        })
    }
}

/// Each of these has an engine read a whole file, which can take half a minute. Somebody who types
/// needs about one a second.
async fn engine_turn(state: &State, caller: &Caller) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    let key = format!("files.engine:{}", caller.user);
    limit::take(&mut db, state.now(), &key, 60, 240).await
}

impl Act for api::View {
    async fn act(self, state: &State, caller: &Caller) -> Result<Viewed> {
        let actor = actor(caller, 0);
        // Asked for every part: access can end between two.
        let log = log(state).await?;
        let known = log.revision(&actor, self.file.as_str(), self.revision);
        known.await.map_err(from_log)?;
        let Edits {
            format,
            kind,
            editor,
        } = editor(state, &self.file).await?;
        let key = (self.file.clone(), self.revision, kind);
        let files = state.files();
        let parts = match files.viewed(&key, state.now())? {
            Some(parts) => parts,
            None => {
                let turn = format!("view:{}:{}", self.file, self.revision);
                let _turn = files.turn(turn).await?;
                // Somebody may have opened it while this waited.
                match files.viewed(&key, state.now())? {
                    Some(parts) => parts,
                    None => {
                        engine_turn(state, caller).await?;
                        let _room = files.room(&caller.user).await?;
                        let bytes = version(state, &actor, &self.file, self.revision).await?;
                        let made = work(move || editor.view(format, kind, &bytes)).await?;
                        match made.map_err(refused) {
                            Ok(parts) => files.view(key, state.now(), parts),
                            Err(why) => return Err(files.unviewed(key, state.now(), why)),
                        }
                    }
                }
            }
        };
        let part = parts
            .get(self.part)
            .ok_or_else(|| Error::invalid("There is no such part."))?;
        Ok(Viewed {
            revision: self.revision,
            parts: parts.len(),
            content: serde_json::from_slice(part)?,
        })
    }
}

/// One version made of both: the bytes of one side with these steps. Or what came of the same
/// request before.
async fn made_of_both(
    state: &State,
    actor: &Actor,
    caller: &Caller,
    resolve: &api::Resolve,
    (side, edits): (Side, &aulora_api::documents::Edits),
) -> Result<std::result::Result<(Vec<u8>, Noted), Saved>> {
    let (log, save) = (log(state).await?, &resolve.once.save);
    let sides = (resolve.conflict, resolve.head, resolve.tip, side);
    let asked = serde_json::to_vec(&(&caller.user, sides, edits))?;
    let digest = log.digests().tag("resolve", &asked);
    if let Some(Edited::Saved { saved, .. }) = edited(state, &resolve.file, save, &digest).await? {
        return Ok(Err(saved));
    }
    if actor.epoch != resolve.once.epoch {
        return Err(from_log(aulora_files::Error::Expired));
    }
    engine_turn(state, caller).await?;
    let edit = api::Edit {
        file: resolve.file.clone(),
        once: resolve.once.clone(),
        base: match side {
            Side::Current => resolve.head,
            Side::Other => resolve.tip,
        },
        edits: edits.clone(),
        beside: false,
    };
    let _room = state.files().room(&caller.user).await?;
    let other = Beside::Other(match side {
        Side::Current => resolve.tip,
        Side::Other => resolve.head,
    });
    let (_, made) = make(state, actor, caller, &edit, Some(other)).await?;
    let made = made.map_err(refused)?;
    let noted = Noted {
        file: resolve.file.clone(),
        save: save.clone(),
        digest,
        merged: true,
        stale_charts: made.stale_charts,
    };
    Ok(Ok((made.bytes, noted)))
}

impl Act for api::Resolve {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        let actor = author(state, caller, &self.once)?;
        // One after another, as for edits: a repeat waits for the first and gets its answer.
        let mut turn = None;
        let mut merged = None;
        let mut attach: Option<Box<dyn Attach>> = None;
        if let Decision::Edited { side, edits } = &self.decision {
            // Nobody has the server work on a file that they may not change.
            let right = {
                let mut db = state.pool().acquire().await?;
                let file = self.file.as_str();
                rights::reads(&mut db, &caller.user, file, Hold::No, state.now()).await?
            };
            if !right.edit {
                return Err(Error::denied());
            }
            turn = Some(state.files().turn(format!("edit:{}", self.file)).await?);
            match made_of_both(state, &actor, caller, &self, (*side, edits)).await? {
                Ok((bytes, noted)) => {
                    merged = Some(bytes);
                    attach = Some(Box::new(noted));
                }
                Err(done) => {
                    return Ok(Saved {
                        conflict: None,
                        ..done
                    });
                }
            }
        }
        let _room = state.files().room(&caller.user).await?;
        let choice = match self.decision {
            Decision::Edited { .. } => Choice::Merged,
            Decision::Keep {
                side: Side::Current,
            } => Choice::Head,
            Decision::Keep { side: Side::Other } => Choice::Branch,
            Decision::Merged { upload } => {
                let sides = (self.conflict, self.head, self.tip);
                let asked = ("merge", sides, &upload);
                let request = (&self.file, &self.once.save);
                let asked = Asked::new(state, caller, request, &asked).await?;
                if let Some(done) = asked.done(state, caller).await? {
                    drive::wake(state, &self.file).await?;
                    return Ok(Saved {
                        conflict: None,
                        ..done
                    });
                }
                merged = Some(uploaded(state, caller, &upload).await?);
                attach = Some(Box::new(asked));
                Choice::Merged
            }
            Decision::KeepBoth {
                side,
                file,
                name,
                place,
                seen,
                people,
            } => Choice::KeepBoth(Fork {
                keep: match side {
                    Side::Current => aulora_files::Side::Head,
                    Side::Other => aulora_files::Side::Branch,
                },
                file: file.to_string(),
                name: name.trim().to_owned(),
                access: fork_access(&caller.user, &place, (&seen, &people), &self.file),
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
        let done = log.resolve_with(&actor, command, merged.as_deref(), attach.as_deref());
        let done = done.await;
        let done = Saved {
            // The log names the one that has ended. Nobody has to decide about it any more.
            conflict: None,
            ..saved(done.map_err(from_log)?)?
        };
        drop(turn);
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
    let room = state.files().download(&ticket.user).await?;
    let bytes = log(&state).await?.parts(&actor, file, revision).await;
    let bytes = bytes.map_err(from_log)?;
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
    // Never what somebody says that a film is. Anything else has just the one.
    let found = detect(bytes.start()).filter(|_| format.is_media());
    let sending = serve::Sending {
        name: name.as_deref(),
        mime: found.unwrap_or(format.mime()),
        size,
        range: range.clone(),
        inline: true,
    };
    let bytes = match range {
        Some(range) => bytes.range(range.start as usize, range.end as usize),
        None => bytes,
    };
    // The place is given back when the last byte is out, or as soon as nobody takes them.
    let (tap, body) = tap();
    tokio::spawn(async move {
        let (_room, mut bytes) = (room, bytes);
        loop {
            let part = match bytes.next().await {
                Ok(Some(part)) => part,
                Ok(None) => return,
                Err(e) => return tap.fail(from_log(e).into_failure().message),
            };
            if !tap.pour(&part).await {
                return;
            }
        }
    });
    sending.response(body)
}
