//! Google Drive: the engine of `rust/files/sync` with Google's API behind it, its jobs
//! among the server's, and what a person can ask of it.
use super::{
    Bucket, Keys, MAX_FILE,
    act::Act,
    from_log,
    grants::TokenError,
    host::{access, actor},
    log,
    rights::{self, Hold},
};
use crate::{
    Answer, Caller, Ctx, Error, Inner, Job, Result, Run, State, View, access as policy,
    attachments::take,
    jobs, limit,
    notifications::{Entry, wait_for},
    stored_id,
};
use aulora_api::{
    Code, Id,
    access::Addon,
    files::{self as api, FilePlace, LinkStep, Notice, Terms},
    notifications::{Deed, NoticeKind},
};
use aulora_drive_sync::{
    Delivery, DriveError, Ending, Engine, Ids, Inbox, LinkState, Pick, Setup, Time, Unreached,
};
use aulora_google_drive::{AccessToken, Endpoint, GoogleDrive, NoTrace, Quota, TokenReply, Tokens};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::{
    collections::HashSet,
    pin::Pin,
    sync::{Arc, Weak},
    time::Duration,
};

pub(super) type Syncing = Engine<GoogleDrive, Bucket>;

/// Bytes in each chunk of an upload to Drive.
const CHUNK: u64 = 8 * 1024 * 1024;

fn to_state(inner: &Weak<Inner>) -> Option<State> {
    inner.upgrade().map(State)
}

struct Purse(Weak<Inner>);

impl Tokens for Purse {
    fn access<'a>(&'a self, grant: &'a str, rejected: Option<&'a AccessToken>) -> TokenReply<'a> {
        Box::pin(async move {
            use aulora_google_drive::TokenError as Google;
            let state = to_state(&self.0).ok_or(Google::Unavailable)?;
            let grants = state.files().grants.get().ok_or(Google::Unavailable)?;
            let rejected = rejected.map(|token| token.0.as_str());
            let connection = Id::new(grant).ok_or(Google::Revoked)?;
            match grants.token(&state, &connection, rejected).await {
                Ok(token) => Ok(AccessToken(token)),
                Err(TokenError::Revoked) => Err(Google::Revoked),
                Err(TokenError::Unavailable) => Err(Google::Unavailable),
            }
        })
    }
}

struct Waiting(crate::Clock);

impl aulora_files::Clock for Waiting {
    fn now_ms(&self) -> i64 {
        self.0.now()
    }
}

impl Time for Waiting {
    fn sleep(&self, ms: i64) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        let time = Duration::from_millis(ms.max(0).unsigned_abs());
        Box::pin(tokio::time::sleep(time))
    }
}

struct Random;

impl Ids for Random {
    fn next(&self) -> u128 {
        rand::random()
    }
}

/// Where notices go: a row for each person, and word of it on their own stream. The
/// notifications package can send them further from there.
struct Post(Weak<Inner>);

impl Post {
    async fn keep(&self, member: &str, notice: &aulora_drive_sync::Notice) -> Result<()> {
        let state = to_state(&self.0).ok_or_else(|| anyhow::anyhow!("shutting down"))?;
        let user = stored_id(member.to_owned())?;
        let mut ctx = Ctx::begin(&state, None).await?;
        let now = ctx.now;
        let entry = ctx.new_id();
        let entry: String = sqlx::query_scalar(
            "INSERT INTO file_notices AS n (member, id, kind, file_id, lines, at, entry)
             VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (member, id) DO UPDATE SET
                kind = excluded.kind, lines = excluded.lines, at = excluded.at,
                entry = coalesce(n.entry, excluded.entry)
             RETURNING entry",
        )
        .bind(user.as_str())
        .bind(&notice.id)
        .bind(&notice.kind)
        .bind(&notice.file)
        .bind(json!(notice.lines))
        .bind(now)
        .bind(entry.as_str())
        .fetch_one(ctx.db())
        .await?;
        let waits = Entry {
            kind: NoticeKind::File,
            subject: &stored_id(entry)?,
            channel: None,
            deed: Deed::Told,
            by: None,
        };
        wait_for(&mut ctx, &waits, std::slice::from_ref(&user)).await?;
        let news = json!({"id": notice.id, "file": notice.file});
        ctx.emit(format!("user:{user}"), "file_notice", news);
        ctx.commit().await
    }
}

impl Inbox for Post {
    fn put<'a>(&'a self, member: &'a str, notice: &'a aulora_drive_sync::Notice) -> Delivery<'a> {
        Box::pin(async move {
            self.keep(member, notice).await.map_err(|e| {
                drop(e.into_failure());
                Unreached
            })
        })
    }
}

/// Google, or a stand-in on this machine for the tests.
fn endpoint(state: &State) -> Endpoint {
    let local = state
        .env()
        .get("AULORA_DRIVE_ENDPOINT")
        .filter(|origin| origin.starts_with("http://127.0.0.1:"));
    match local {
        Some(origin) => Endpoint {
            origin: origin.trim_end_matches('/').to_owned(),
        },
        None => Endpoint::default(),
    }
}

/// Whether the workspace has Drive turned on. While it is off, the engine rests, and
/// its links and journal stay as they are.
pub(super) async fn on(state: &State) -> Result<bool> {
    let mut db = state.pool().acquire().await?;
    policy::addon_on(&mut db, Addon::Drive).await
}

/// The engine, once somebody keeps tokens for it.
pub(super) async fn sync(state: &State) -> Result<&Syncing> {
    if state.files().grants.get().is_none() {
        return Err(Error::invalid("Google Drive isn't set up on this server."));
    }
    // The adapter doesn't use the server's client, which would reach nobody here.
    if state.held().is_some() {
        return Err(Error::conflict(
            "This is a restored copy, so it doesn't reach Google Drive until it goes live.",
        ));
    }
    if !on(state).await? {
        return Err(policy::switched_off());
    }
    state
        .files()
        .sync
        .get_or_try_init(|| async {
            let inner = Arc::downgrade(&state.0);
            // The adapter has connections of its own. An upload to Drive must never be
            // sent twice, and the server's shared client can't promise that.
            let drive = GoogleDrive::new(
                endpoint(state),
                Arc::new(Purse(inner.clone())),
                Quota::default(),
                Arc::new(NoTrace),
            );
            let drive = Arc::new(drive.map_err(anyhow::Error::from)?);
            let _ = state.files().google.set(drive.clone());
            let setup = Setup {
                pool: state.pool().clone(),
                files: log(state).await?.clone(),
                drive: drive.clone(),
                time: Arc::new(Waiting(state.settings().clock.clone())),
                ids: Arc::new(Random),
                keys: Arc::new(Keys::load(state.pool(), state.keys()).await?),
                inbox: Arc::new(Post(inner)),
                chunk: CHUNK,
            };
            Engine::new(setup).map_err(from_sync)
        })
        .await
}

/// Google itself, for what the engine has nothing to do with.
pub(super) async fn google(state: &State) -> Result<&GoogleDrive> {
    sync(state).await?;
    let google = state.files().google.get();
    Ok(google.ok_or_else(|| anyhow::anyhow!("the engine has no adapter"))?)
}

pub(super) fn from_sync(e: aulora_drive_sync::Error) -> Error {
    use aulora_drive_sync::Error as Engine;
    match e {
        Engine::Db(e) => Error::Database(e),
        Engine::Files(e) => from_log(e),
        Engine::Drive(DriveError::Denied | DriveError::NotFound) => Error::invalid(
            "Google Drive doesn't give access to that. Pick the file again, or connect again.",
        ),
        Engine::Drive(_) | Engine::Stale => Error::new(
            Code::Unavailable,
            "Google Drive didn't answer. Try again in a moment.",
        ),
        Engine::Invalid(why) => Error::invalid(format!("That doesn't work: {why}.")),
    }
}

/// Runs what the engine has to do, once a minute.
#[derive(Serialize, Deserialize)]
pub(super) struct Turn {}

/// The same at once, after somebody saved or decided something.
#[derive(Serialize, Deserialize)]
pub(super) struct Now {}

impl Job for Turn {
    const KIND: &'static str = "files.drive";
    const LANE: crate::Lane = crate::Lane::Outside;
    const EVERY: Option<Duration> = Some(Duration::from_secs(60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        turn(&run.state, true).await
    }
}

impl Job for Now {
    const KIND: &'static str = "files.drive.now";
    const LANE: crate::Lane = crate::Lane::Outside;

    async fn run(self, run: &Run) -> Result<()> {
        turn(&run.state, false).await
    }
}

/// How long one turn goes on, so that other jobs get theirs.
const TURN: Duration = Duration::from_secs(50);
/// A wait that is worth staying for.
const SHORT_MS: i64 = 3_000;

/// The engine has claims and a journal of its own, so two turns at once, or one that is
/// cut off, do no harm.
async fn turn(state: &State, poll: bool) -> Result<()> {
    if state.files().grants.get().is_none() || state.env().get("S3_ENDPOINT_URL").is_none() {
        return Ok(());
    }
    // A restored copy leaves Drive to the real server.
    if state.held().is_some() || !on(state).await? {
        return Ok(());
    }
    let sync = sync(state).await?;
    let started = tokio::time::Instant::now();
    if poll {
        sync.poll().await.map_err(from_sync)?;
    }
    // Whoever turns it off meanwhile needn't wait for the end of the turn.
    while started.elapsed() < TURN && on(state).await? {
        sync.schedule().await.map_err(from_sync)?;
        if sync.run_next("server").await.map_err(from_sync)?.is_some() {
            continue;
        }
        let next = sync.next_due().await.map_err(from_sync)?;
        let wait = next.map(|at| at - state.now());
        match wait {
            Some(wait) if (1..=SHORT_MS).contains(&wait) => {
                tokio::time::sleep(Duration::from_millis(wait.unsigned_abs())).await;
            }
            // Due, and in another worker's hands.
            _ => return Ok(()),
        }
    }
    Ok(())
}

/// Since when the oldest job of the engine's queue waits, if that is since `before` or longer. The
/// engine has a queue of its own, so the server's doesn't show it.
pub(crate) async fn behind(
    state: &State,
    db: &mut PgConnection,
    before: i64,
) -> Result<Option<i64>> {
    let rests = state.held().is_some() || !state.registry().jobs.contains_key(Turn::KIND);
    if rests || !policy::addon_on(db, Addon::Drive).await? {
        return Ok(None);
    }
    let since = aulora_drive_sync::waiting_since(db, None, before, state.now()).await;
    since.map_err(from_sync)
}

/// Lets the engine look at a linked file soon.
pub(super) async fn wake(state: &State, file: &Id) -> Result<()> {
    let linked: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_links WHERE file_id = $1 AND ended_at IS NULL)",
    )
    .bind(file.as_str())
    .fetch_one(state.pool())
    .await?;
    if linked { soon(state).await } else { Ok(()) }
}

pub(super) async fn soon(state: &State) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    let now = state.now();
    jobs::enqueue(&mut db, now, &Now {}, Some("now"), now).await
}

/// The text of the engine, and a name for it that changes with it.
fn terms() -> Terms {
    let text = aulora_drive_sync::before_linking();
    let digest = Sha256::digest(text.join("\n"));
    Terms {
        id: digest[..16].iter().map(|b| format!("{b:02x}")).collect(),
        text,
    }
}

impl Answer for api::GetTerms {
    async fn run(self, view: &mut View) -> Result<Terms> {
        let (user, now) = (view.caller.user.clone(), view.now);
        policy::member(view.db(), &user, false, now).await?;
        Ok(terms())
    }
}

/// Every request here can make several to Google.
pub(super) async fn throttle(state: &State, caller: &Caller) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    let key = format!("files.drive:{}", caller.user);
    limit::take(&mut db, state.now(), &key, 30, 30).await
}

/// Says no in words. What counts is [`aulora_files::Host::agrees`], which the engine asks in the
/// transaction that lets the file go to Drive: until then it can be moved.
///
/// A file goes into a channel together with Drive only if somebody agrees who manages
/// the workspace: whoever is in the channel then writes to that Drive file, in the name
/// of the account's holder.
async fn agreed_by_manager(state: &State, caller: &Caller, place: &FilePlace) -> Result<()> {
    if *place == FilePlace::Private {
        return Ok(());
    }
    let mut db = state.pool().acquire().await?;
    let (manage, now) = (policy::Permission::ManageWorkspace, state.now());
    let scope = policy::Scope::Workspace;
    let allowed = policy::allowed(&mut db, &caller.user, manage, &scope, now).await;
    allowed.map(drop).map_err(|e| match e {
        Error::Failure(_) => Error::new(
            Code::Denied,
            "Only somebody who manages the workspace can link Drive to a file in a channel.",
        ),
        e => e,
    })
}

/// Whose Google account a link uses.
async fn holder_of(db: &mut PgConnection, link: &Id) -> Result<Option<String>> {
    let holder = sqlx::query_scalar(
        "SELECT g.member FROM drive_links l JOIN drive_grants g ON g.id = l.grant_id
         WHERE l.id = $1",
    );
    Ok(holder.bind(link.as_str()).fetch_optional(db).await?)
}

/// Whoever may use the file writes to Drive in the name of one person. So only they can agree to
/// others, and not somebody who has moved the file.
async fn agreed_by_holder(state: &State, caller: &Caller, link: &Id) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    let holder = holder_of(&mut db, link).await?;
    if holder.as_deref() == Some(caller.user.as_str()) {
        return Ok(());
    }
    Err(Error::new(
        Code::Denied,
        "Only the person whose Google account is used can agree to this.",
    ))
}

impl Act for api::Link {
    async fn act(self, state: &State, caller: &Caller) -> Result<Id> {
        throttle(state, caller).await?;
        if self.agreed != terms().id {
            return Err(Error::invalid(
                "Read what linking a file does and agree to it first.",
            ));
        }
        agreed_by_manager(state, caller, &self.place).await?;
        let sync = sync(state).await?;
        let grants = state.files().grants.get().ok_or_else(Error::not_found)?;
        grants.owns(state, &caller.user, &self.connection).await?;
        super::picked::may_link(state, caller, &self).await?;
        let person = actor(caller, 0);
        let grant = sync.connect(&person, self.connection.as_str()).await;
        let grant = grant.map_err(from_sync)?;
        let _room = state.files().room(&caller.user).await?;
        let pick = Pick {
            grant,
            drive_file: self.drive_file,
            file: self.file.to_string(),
            access: access(&caller.user, &self.place, &self.people),
        };
        // The same file and the same pick give the link that is there already.
        let link = sync.pick(&actor(caller, state.now()), pick).await;
        let link = stored_id(link.map_err(from_sync)?)?;
        soon(state).await?;
        Ok(link)
    }
}

/// The Aulora file of a link that the caller may read, and where it is.
async fn file_of(state: &State, caller: &Caller, link: &Id) -> Result<(Id, FilePlace)> {
    let mut db = state.pool().acquire().await?;
    let file: Option<String> = sqlx::query_scalar("SELECT file_id FROM drive_links WHERE id = $1")
        .bind(link.as_str())
        .fetch_optional(&mut *db)
        .await?;
    let file = file.ok_or_else(Error::not_found)?;
    rights::reads(&mut db, &caller.user, &file, Hold::No, state.now()).await?;
    let found = rights::details(&mut db, &file, Hold::No).await?;
    Ok((stored_id(file)?, found.ok_or_else(Error::not_found)?.place))
}

impl Act for api::Decide {
    async fn act(self, state: &State, caller: &Caller) -> Result<()> {
        throttle(state, caller).await?;
        let sync = sync(state).await?;
        let (file, place) = file_of(state, caller, &self.link).await?;
        let ends = matches!(self.step, LinkStep::End { .. });
        let (actor, link) = (actor(caller, 0), self.link.as_str());
        let done = match self.step {
            LinkStep::Retry => sync.retry(&actor, link).await,
            LinkStep::Resume => sync.resume(&actor, link).await,
            LinkStep::Approve { audience } => {
                agreed_by_holder(state, caller, &self.link).await?;
                agreed_by_manager(state, caller, &place).await?;
                sync.approve_audience(&actor, link, &audience).await
            }
            LinkStep::Review { gap } => sync.review(&actor, link, gap).await,
            LinkStep::Acknowledge { gap } => sync.acknowledge(&actor, link, gap).await,
            LinkStep::Supply { gap, upload } => {
                let _room = state.files().room(&caller.user).await?;
                let bytes = take(state, &caller.user, &upload, MAX_FILE as u64).await?;
                sync.supply(&actor, link, gap, &bytes).await.map(drop)
            }
            // The engine knows who may.
            LinkStep::End { seen } => {
                let seen = Ending {
                    unsent: seen.unsent,
                    uncertain: seen.uncertain,
                    missing: seen.missing,
                    conflict: seen.conflict,
                    copy: seen.copy,
                };
                sync.end_link(&actor, link, seen).await
            }
        };
        done.map_err(from_sync)?;
        if ends {
            // Whoever has the file open sees that it isn't linked any more.
            let mut ctx = Ctx::begin(state, None).await?;
            super::change::announce(&mut ctx, &file, "details", Vec::new(), &place).await?;
            ctx.commit().await?;
        }
        soon(state).await
    }
}

impl Act for api::GetLink {
    async fn act(self, state: &State, caller: &Caller) -> Result<api::DriveLink> {
        let status = sync(state)
            .await?
            .status(&actor(caller, 0), self.link.as_str())
            .await
            .map_err(from_sync)?;
        // Only they can approve it, so nobody else gets what that takes.
        let holder = {
            let mut db = state.pool().acquire().await?;
            holder_of(&mut db, &self.link).await?
        };
        let is_holder = holder.as_deref() == Some(caller.user.as_str());
        // Only editors get an audience from the engine.
        let holder = holder.filter(|_| status.audience.is_some());
        // Once its conflict is decided, the copy is only a file that is left in Drive.
        let copy = status.copy.filter(|copy| !copy.over).map(|copy| {
            Ok::<_, Error>(api::ConflictCopy {
                drive_file: copy.drive_file,
                name: copy.name,
                link: copy.link.map(stored_id).transpose()?,
                delivered: copy.delivered,
                withheld: copy.withheld,
            })
        });
        Ok(api::DriveLink {
            state: match status.state {
                LinkState::Active => api::LinkState::Active,
                LinkState::Blocked => api::LinkState::Blocked,
                LinkState::Stopped => api::LinkState::Stopped,
            },
            reasons: status.reasons,
            notices: status.notices,
            waiting_since: status.waiting_since,
            audience: status.audience.filter(|_| is_holder),
            holder: holder.map(stored_id).transpose()?,
            revision: status.revision,
            gaps: status
                .gaps
                .into_iter()
                .map(|gap| api::Gap {
                    id: gap.id,
                    reason: gap.reason,
                    detail: gap.detail,
                    reviewed: gap.reviewed,
                })
                .collect(),
            history: super::picked::history(&status.pins),
            copy: copy.transpose()?,
            is_copy: status.is_copy,
            ending: status.ending.map(|open| api::Ending {
                unsent: open.unsent,
                uncertain: open.uncertain,
                missing: open.missing,
                conflict: open.conflict,
                copy: open.copy,
            }),
        })
    }
}

/// Those of these entries of "For you" that are about a file which this person can still read.
pub(crate) async fn told(
    db: &mut PgConnection,
    user: &Id,
    entries: &[Id],
    now: i64,
) -> Result<HashSet<Id>> {
    let entries: Vec<&str> = entries.iter().map(Id::as_str).collect();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT file_id, entry FROM file_notices WHERE member = $1 AND entry = ANY($2)
         ORDER BY file_id",
    )
    .bind(user.as_str())
    .bind(entries)
    .fetch_all(&mut *db)
    .await?;
    let mut found = HashSet::new();
    let mut last: Option<(String, bool)> = None;
    for (file, entry) in rows {
        let known = last.as_ref().filter(|(own, _)| *own == file);
        let reads = match known {
            Some((_, reads)) => *reads,
            None => match rights::reads(db, user, &file, Hold::No, now).await {
                Ok(_) => true,
                Err(Error::Failure(_)) => false,
                Err(e) => return Err(e),
            },
        };
        if reads {
            found.insert(stored_id(entry)?);
        }
        last = Some((file, reads));
    }
    Ok(found)
}

type NoticeRow = (
    String,
    String,
    String,
    serde_json::Value,
    i64,
    Option<String>,
);

impl Answer for api::GetNotices {
    async fn run(self, view: &mut View) -> Result<Vec<Notice>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let rows: Vec<NoticeRow> = sqlx::query_as(
            "SELECT id, kind, file_id, lines, at, entry FROM file_notices WHERE member = $1
             ORDER BY at DESC, id LIMIT 100",
        )
        .bind(user.as_str())
        .fetch_all(view.db())
        .await?;
        let mut notices = Vec::new();
        for (id, kind, file, lines, at, entry) in rows {
            // Whoever lost the file hears no more about it.
            match rights::reads(view.db(), &user, &file, Hold::No, now).await {
                Ok(_) => notices.push(Notice {
                    id,
                    entry: entry.map(stored_id).transpose()?,
                    kind,
                    file: stored_id(file)?,
                    lines: serde_json::from_value(lines)?,
                    at,
                }),
                Err(Error::Failure(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(notices)
    }
}
