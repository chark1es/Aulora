//! The seam for the connections package, which keeps the Google tokens: whose
//! connection it is, what happens when files are picked again, and its end.
use super::{
    drive::{Now, from_sync, on, soon, sync},
    from_log,
};
use crate::{Answer, Ctx, Error, Job, Result, Run, State, View, stored_id};
use aulora_api::{Code, Id, files as api};
use aulora_drive_sync::{Repicked, end_grants, grants_stop};
use aulora_files::Actor;
use serde::{Deserialize, Serialize};
use std::{pin::Pin, sync::Arc};

pub(crate) type Asked<'a, T, E = Error> = Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'a>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TokenError {
    /// The person or Google ended it. Every link of the grant stops.
    Revoked,
    /// Google didn't answer. The engine tries again.
    Unavailable,
}

/// What the file side needs of the connections package, which keeps the tokens.
///
/// A connection for Drive has the scope `drive.file` and an OAuth client of its own.
/// The file side never sees a refresh token. The engine's grants refer to a connection
/// by its ID and ask for an access token whenever they call Google.
pub(crate) trait Grants: Send + Sync + 'static {
    /// `not_found` unless this is the user's own connection to Drive, and usable.
    fn owns<'a>(&'a self, state: &'a State, user: &'a Id, connection: &'a Id) -> Asked<'a, ()>;

    /// An access token that is still good for a minute. `rejected` is one that Google
    /// has just refused, so make a new one.
    fn token<'a>(
        &'a self,
        state: &'a State,
        connection: &'a Id,
        rejected: Option<&'a str>,
    ) -> Asked<'a, String, TokenError>;
}

/// Connects the package that keeps the tokens, once, before the first request. Without
/// it nothing can be linked, and the rest of the files works.
pub(crate) fn use_grants(state: &State, grants: Arc<dyn Grants>) {
    let _ = state.files().grants.set(grants);
}

/// The user picked these files in Drive, perhaps again. Those whose link has stopped
/// go on. New ones wait for [`api::Link`].
pub(crate) async fn picked(
    ctx: &mut Ctx,
    user: &Id,
    connection: &Id,
    files: &[String],
) -> Result<()> {
    let job = Picked {
        user: user.clone(),
        connection: connection.clone(),
        files: files.to_vec(),
    };
    let now = ctx.now;
    ctx.enqueue(&job, None, now).await
}

/// The addon is on again. The engine goes on where it was, and picks that waited
/// are looked at.
pub(crate) async fn switched_on(ctx: &mut Ctx) -> Result<()> {
    let now = ctx.now;
    sqlx::query("UPDATE jobs SET run_at = least(run_at, $2) WHERE kind = $1 AND state = 'queued'")
        .bind(Picked::KIND)
        .bind(now)
        .execute(ctx.db())
        .await?;
    ctx.enqueue(&Now {}, Some("now"), now).await
}

/// The user disconnects, and was shown the links in `reviewed`. Refused if there are
/// others by now. The links stop with the caller's commit.
pub(crate) async fn disconnecting(ctx: &mut Ctx, user: &Id, reviewed: &[String]) -> Result<()> {
    let now = ctx.now;
    aulora_files::tx::gate(ctx.db()).await.map_err(from_log)?;
    let ended = end_grants(ctx.db(), user.as_str(), Some(reviewed), now).await;
    ended.map_err(from_sync)
}

/// The account is being deleted. Its Drive account is free for somebody else.
pub(super) async fn ended(ctx: &mut Ctx, user: &Id) -> Result<()> {
    let now = ctx.now;
    let ended = end_grants(ctx.db(), user.as_str(), None, now).await;
    ended.map_err(from_sync)?;
    sqlx::query("DELETE FROM drive_accounts WHERE member = $1")
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
    Ok(())
}

/// How often a pick looks whether the addon is on again.
const LATER_MS: i64 = 60 * 60 * 1000;

/// Files that somebody picked again.
#[derive(Serialize, Deserialize)]
pub(super) struct Picked {
    user: Id,
    connection: Id,
    files: Vec<String>,
}

impl Job for Picked {
    const KIND: &'static str = "files.drive.picked";
    const LANE: crate::Lane = crate::Lane::Outside;

    async fn run(self, run: &Run) -> Result<()> {
        if !on(&run.state).await? {
            // `switched_on` brings it forward.
            let mut ctx = run.begin().await?;
            let later = ctx.now + LATER_MS;
            ctx.enqueue(&self, None, later).await?;
            return ctx.commit().await;
        }
        match self.go_on(&run.state).await {
            // Drive may answer the next time. After that they pick the file again.
            Ok(false) if run.attempt < 4 => Err(Error::new(
                Code::Unavailable,
                "Google Drive didn't give access to a file that was picked.",
            )),
            // They left, or the connection has ended again.
            Err(Error::Failure(f)) if f.code != Code::Unavailable => Ok(()),
            done => done.map(drop),
        }
    }
}

impl Picked {
    /// Whether every link that waited for one of the files goes on.
    async fn go_on(&self, state: &State) -> Result<bool> {
        let user = self.user.as_str();
        let stopped: Vec<(String, String)> = sqlx::query_as(
            "SELECT l.id, l.drive_file_id FROM drive_links l JOIN drive_grants g ON g.id = l.grant_id
             WHERE g.member = $1 AND l.drive_file_id = ANY($2) AND drive_state(l.id) = 'stopped'
             AND l.ended_at IS NULL",
        )
        .bind(user)
        .bind(&self.files)
        .fetch_all(state.pool())
        .await?;
        if stopped.is_empty() {
            return Ok(true);
        }
        let sync = sync(state).await?;
        // The person was there when they picked. By now their session may have ended.
        let actor = Actor::new(user, Vec::new(), 0);
        let grant = sync.connect(&actor, self.connection.as_str()).await;
        let grant = grant.map_err(from_sync)?;
        let files: Vec<String> = stopped.iter().map(|(_, file)| file.clone()).collect();
        let answers = sync.repick(&actor, &grant, &files).await;
        let mut all = true;
        for (file, answer) in answers.map_err(from_sync)? {
            match answer {
                Repicked::Resumed { .. } => {}
                Repicked::Refused(_) => all = false,
                // It stopped because access was lost at Google, and may have it again.
                Repicked::Unexpected => {
                    for (link, _) in stopped.iter().filter(|(_, of)| *of == file) {
                        match sync.resume(&actor, link).await {
                            Ok(()) | Err(aulora_drive_sync::Error::Invalid(_)) => {}
                            Err(e) => return Err(from_sync(e)),
                        }
                    }
                }
            }
        }
        soon(state).await?;
        Ok(all)
    }
}

impl Answer for api::PreviewDisconnect {
    async fn run(self, view: &mut View) -> Result<Vec<api::AffectedLink>> {
        let user = view.caller.user.clone();
        let found = grants_stop(view.db(), user.as_str()).await;
        let affected = |link: aulora_drive_sync::Affected| {
            Ok(api::AffectedLink {
                link: stored_id(link.link)?,
                file: stored_id(link.file)?,
                unsent: link.unsent,
                uncertain: link.uncertain,
                copy: link.shared_copy,
            })
        };
        found
            .map_err(from_sync)?
            .into_iter()
            .map(affected)
            .collect()
    }
}
