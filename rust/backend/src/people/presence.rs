//! Whether people are there. The database holds one row for each connection and
//! hears of it only when it opens, closes, or someone comes to the device or
//! leaves it. What proves that a connection still exists is the one row of its
//! server, which the process renews for all of them together.
use super::{PEOPLE, open, seal, tell};
use crate::{
    Answer, Caller, Ctx, Error, Handle, Job, Result, Run, State, View,
    access::{self, Scope},
    new_id, stored_id,
};
use aulora_api::{
    Code, Id,
    people::{
        Choice, GetPresence, GetStatus, MAX_LOOKUP, MAX_STATUS_TEXT, OwnPresence, Presence,
        SetStatus, SetStatusText, Status, StatusText,
    },
};
use aulora_crypto::{Context, scope};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use std::{
    collections::HashMap,
    sync::{
        Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// How often a process says that it is alive.
const RENEW: Duration = Duration::from_secs(20);
/// Without a sign of life for this long, a process and its connections are gone.
pub(super) const LEASE_MS: i64 = 90_000;
/// A device that comes back within this time never went offline.
pub(super) const GRACE_MS: i64 = 20_000;
/// Clients that were away for longer than this start over from now, instead of
/// going through everyone's comings and goings.
const KEEP_EVENTS_MS: i64 = 60 * 60 * 1000;
const PAGE: i64 = 100;

pub(super) fn choice_name(choice: Choice) -> &'static str {
    match choice {
        Choice::Automatic => "automatic",
        Choice::Idle => "idle",
        Choice::Dnd => "dnd",
        Choice::Invisible => "invisible",
    }
}

fn parse_choice(name: &str) -> Result<Choice> {
    Ok(match name {
        "automatic" => Choice::Automatic,
        "idle" => Choice::Idle,
        "dnd" => Choice::Dnd,
        "invisible" => Choice::Invisible,
        _ => return Err(anyhow::anyhow!("a stored choice of status is unknown").into()),
    })
}

pub(super) fn status_name(status: Status) -> &'static str {
    match status {
        Status::Online => "online",
        Status::Idle => "idle",
        Status::Dnd => "dnd",
        Status::Offline => "offline",
    }
}

fn parse_status(name: &str) -> Result<Status> {
    Ok(match name {
        "online" => Status::Online,
        "idle" => Status::Idle,
        "dnd" => Status::Dnd,
        "offline" => Status::Offline,
        _ => return Err(anyhow::anyhow!("a stored status is unknown").into()),
    })
}

/// What others see of someone who chose this.
pub(super) fn shown(choice: Choice, connected: bool, active: bool) -> Status {
    match choice {
        Choice::Automatic if !connected => Status::Offline,
        Choice::Automatic if active => Status::Online,
        Choice::Automatic | Choice::Idle => Status::Idle,
        Choice::Dnd => Status::Dnd,
        Choice::Invisible => Status::Offline,
    }
}

struct Stored {
    user: Id,
    choice: Choice,
    status: Status,
}

/// Locks someone's presence, so that two devices can't both decide about it.
/// `None` if they have none.
async fn lock(db: &mut PgConnection, user: &Id) -> Result<Option<Stored>> {
    let row = sqlx::query_as::<_, (String, String)>(
        "SELECT choice, status FROM presence WHERE user_id = $1 FOR UPDATE",
    )
    .bind(user.as_str())
    .fetch_optional(db)
    .await?;
    row.map(|(choice, status)| {
        Ok(Stored {
            user: user.clone(),
            choice: parse_choice(&choice)?,
            status: parse_status(&status)?,
        })
    })
    .transpose()
}

/// The same, and creates it. The caller has proven a session of this account in
/// this transaction, so the account can't be deleted meanwhile.
async fn lock_own(db: &mut PgConnection, user: &Id) -> Result<Stored> {
    sqlx::query("INSERT INTO presence (user_id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(user.as_str())
        .execute(&mut *db)
        .await?;
    lock(db, user)
        .await?
        .ok_or_else(|| Error::Internal(anyhow::anyhow!("a presence disappeared")))
}

/// Works out again what others see. Returns whether that is something else now.
async fn settle(db: &mut PgConnection, person: &Stored) -> Result<bool> {
    let (connected, active) = sqlx::query_as::<_, (bool, bool)>(
        "SELECT count(*) > 0, coalesce(bool_or(active), false) FROM presence_connections
         WHERE user_id = $1",
    )
    .bind(person.user.as_str())
    .fetch_one(&mut *db)
    .await?;
    let status = shown(person.choice, connected, active);
    if status == person.status {
        return Ok(false);
    }
    sqlx::query("UPDATE presence SET status = $2, version = version + 1 WHERE user_id = $1")
        .bind(person.user.as_str())
        .bind(status_name(status))
        .execute(db)
        .await?;
    Ok(true)
}

fn announce(ctx: &mut Ctx, users: &[Id]) {
    if !users.is_empty() {
        ctx.emit(PEOPLE, "presence", json!({"ids": users}));
    }
}

/// Nobody learns when an invisible person was there.
async fn was_online(db: &mut PgConnection, users: &[String], at: i64) -> Result<()> {
    sqlx::query(
        "UPDATE presence SET last_online_at = greatest(last_online_at, $2)
         WHERE user_id = ANY($1) AND choice <> 'invisible'",
    )
    .bind(users)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Clone)]
struct Live {
    caller: Caller,
    active: bool,
}

/// The open sockets of this process.
#[derive(Default)]
pub(crate) struct Connections {
    server: OnceLock<Id>,
    live: Mutex<HashMap<Id, Live>>,
    renewing: AtomicBool,
    /// The database missed something. The next renewal tells it everything.
    behind: AtomicBool,
}

impl Connections {
    fn live(&self) -> MutexGuard<'_, HashMap<Id, Live>> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn server(&self, now: i64) -> &Id {
        self.server.get_or_init(|| new_id(now))
    }
}

/// One socket, as presence sees it. Dropping it is what closes it, so that it
/// can't be forgotten, not even by a panic.
pub(crate) struct Connection {
    state: State,
    caller: Caller,
    id: Id,
}

impl Connection {
    pub(crate) fn new(state: &State, caller: &Caller) -> Self {
        Self {
            state: state.clone(),
            caller: caller.clone(),
            id: new_id(state.now()),
        }
    }

    /// Never fails: a socket is worth more than its owner's presence.
    pub(crate) async fn open(&self) {
        // Tests start servers without this feature.
        if !self.state.registry().streams.contains_key(PEOPLE) {
            return;
        }
        self.save(true).await;
        keep_renewing(&self.state);
    }

    /// Someone came to the device or left it.
    pub(crate) async fn active(&self, active: bool) {
        let known = self
            .state
            .connections()
            .live()
            .get(&self.id)
            .map(|live| live.active);
        if known.is_some_and(|known| known != active) {
            self.save(active).await;
        }
    }

    async fn save(&self, active: bool) {
        let live = Live {
            caller: self.caller.clone(),
            active,
        };
        let connections = self.state.connections();
        connections.live().insert(self.id.clone(), live.clone());
        if let Err(e) = register(&self.state, &self.id, &live).await {
            missed(&self.state, e);
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let was_open = self.state.connections().live().remove(&self.id).is_some();
        // Without a runtime the process is ending, and its lease ends too.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if !was_open {
            return;
        }
        let (state, id) = (self.state.clone(), self.id.clone());
        runtime.spawn(async move {
            if let Err(e) = leave(&state, &id).await {
                missed(&state, e);
            }
        });
    }
}

fn missed(state: &State, error: Error) {
    // The session ended in this moment, and its socket ends too.
    if error.code() == Code::SignInRequired || state.pool().is_closed() {
        return;
    }
    state.connections().behind.store(true, Ordering::SeqCst);
    drop(error.into_failure());
}

async fn register(state: &State, id: &Id, live: &Live) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let (now, user) = (ctx.now, &live.caller.user);
    live.caller.again(ctx.db(), now, true).await?;
    let person = lock_own(ctx.db(), user).await?;
    let server = state.connections().server(now);
    sqlx::query("INSERT INTO presence_servers VALUES ($1, $2) ON CONFLICT DO NOTHING")
        .bind(server.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
    sqlx::query(
        "INSERT INTO presence_connections (id, server_id, user_id, active) VALUES ($1, $2, $3, $4)
         ON CONFLICT (id) DO UPDATE SET active = $4",
    )
    .bind(id.as_str())
    .bind(server.as_str())
    .bind(user.as_str())
    .bind(live.active)
    .execute(ctx.db())
    .await?;
    if settle(ctx.db(), &person).await? {
        announce(&mut ctx, std::slice::from_ref(user));
    }
    ctx.commit().await
}

/// The device may be back in a moment, so [`Settle`] decides later.
async fn leave(state: &State, id: &Id) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    let user: Option<String> = sqlx::query_scalar(
        "UPDATE presence_connections SET gone_at = $2 WHERE id = $1 AND gone_at IS NULL
         RETURNING user_id",
    )
    .bind(id.as_str())
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    if let Some(user) = user {
        let user = stored_id(user)?;
        let job = Settle { user: user.clone() };
        ctx.enqueue(&job, Some(user.as_str()), now + GRACE_MS)
            .await?;
    }
    ctx.commit().await
}

fn keep_renewing(state: &State) {
    if state.connections().renewing.swap(true, Ordering::SeqCst) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(RENEW).await;
            if state.pool().is_closed() {
                return;
            }
            if let Err(e) = renew(&state).await {
                missed(&state, e);
            }
        }
    });
}

/// One write for all connections of this process together.
pub(super) async fn renew(state: &State) -> Result<()> {
    let connections = state.connections();
    let now = state.now();
    let renewed = sqlx::query("UPDATE presence_servers SET renewed_at = $2 WHERE id = $1")
        .bind(connections.server(now).as_str())
        .bind(now)
        .execute(state.pool())
        .await?;
    // Another process may have taken this one for dead, after a long pause.
    if renewed.rows_affected() == 1 && !connections.behind.swap(false, Ordering::SeqCst) {
        return Ok(());
    }
    // What the database knows is read first. A socket is in `live` before it is
    // in the database, so whatever is missing in `live` afterwards has closed.
    let known: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM presence_connections WHERE server_id = $1 AND gone_at IS NULL",
    )
    .bind(connections.server(now).as_str())
    .fetch_all(state.pool())
    .await?;
    let live = connections.live().clone();
    for id in known {
        let id = stored_id(id)?;
        if !live.contains_key(&id) {
            leave(state, &id).await?;
        }
    }
    for (id, entry) in &live {
        // It may have closed since. Then its row must not come back.
        if !connections.live().contains_key(id) {
            continue;
        }
        match register(state, id, entry).await {
            Err(e) if e.code() != Code::SignInRequired => return Err(e),
            _ => {}
        }
        if !connections.live().contains_key(id) {
            leave(state, id).await?;
        }
    }
    Ok(())
}

/// Removes the connections of one person that closed and didn't come back.
#[derive(Serialize, Deserialize)]
pub(super) struct Settle {
    user: Id,
}

impl Job for Settle {
    const KIND: &'static str = "people.settle";

    async fn run(self, run: &Run) -> Result<()> {
        let mut ctx = run.begin().await?;
        let (now, user) = (ctx.now, &self.user);
        let Some(person) = lock(ctx.db(), user).await? else {
            return Ok(());
        };
        let gone: Option<i64> = sqlx::query_scalar(
            "WITH gone AS (DELETE FROM presence_connections WHERE user_id = $1 AND gone_at <= $2
                RETURNING gone_at) SELECT max(gone_at) FROM gone",
        )
        .bind(user.as_str())
        .bind(now - GRACE_MS)
        .fetch_one(ctx.db())
        .await?;
        if let Some(at) = gone {
            was_online(ctx.db(), &[user.to_string()], at).await?;
        }
        if settle(ctx.db(), &person).await? {
            announce(&mut ctx, std::slice::from_ref(user));
        }
        let next: Option<i64> =
            sqlx::query_scalar("SELECT min(gone_at) FROM presence_connections WHERE user_id = $1")
                .bind(user.as_str())
                .fetch_one(ctx.db())
                .await?;
        if let Some(at) = next {
            ctx.enqueue(&self, Some(user.as_str()), at + GRACE_MS)
                .await?;
        }
        ctx.commit().await
    }
}

/// Finds processes that died, and forgets what has expired.
#[derive(Serialize, Deserialize)]
pub(super) struct Sweep {}

impl Job for Sweep {
    const KIND: &'static str = "people.sweep";
    const EVERY: Option<Duration> = Some(Duration::from_secs(30));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        while bury(run).await? {}
        let now = run.state.now();
        sqlx::query("UPDATE presence SET text = NULL, text_until = NULL WHERE text_until <= $1")
            .bind(now)
            .execute(run.state.pool())
            .await?;
        sqlx::query("DELETE FROM stream_events WHERE stream = $1 AND created_at < $2")
            .bind(PEOPLE)
            .bind(now - KEEP_EVENTS_MS)
            .execute(run.state.pool())
            .await?;
        Ok(())
    }
}

/// Ends some connections of one dead process. Returns whether to go on.
async fn bury(run: &Run) -> Result<bool> {
    let mut ctx = run.begin().await?;
    let dead = sqlx::query_as::<_, (String, i64)>(
        "SELECT id, renewed_at FROM presence_servers WHERE renewed_at <= $1
         ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED",
    )
    .bind(ctx.now - LEASE_MS)
    .fetch_optional(ctx.db())
    .await?;
    let Some((server, renewed_at)) = dead else {
        return Ok(false);
    };
    let users: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT user_id FROM presence_connections WHERE server_id = $1
         ORDER BY user_id LIMIT $2",
    )
    .bind(&server)
    .bind(PAGE)
    .fetch_all(ctx.db())
    .await?;
    if users.is_empty() {
        sqlx::query("DELETE FROM presence_servers WHERE id = $1")
            .bind(&server)
            .execute(ctx.db())
            .await?;
        ctx.commit().await?;
        return Ok(true);
    }
    let mut people = Vec::with_capacity(users.len());
    for user in &users {
        people.extend(lock(ctx.db(), &stored_id(user.clone())?).await?);
    }
    sqlx::query("DELETE FROM presence_connections WHERE server_id = $1 AND user_id = ANY($2)")
        .bind(&server)
        .bind(&users)
        .execute(ctx.db())
        .await?;
    was_online(ctx.db(), &users, renewed_at).await?;
    let mut changed = Vec::new();
    for person in people {
        if settle(ctx.db(), &person).await? {
            changed.push(person.user);
        }
    }
    announce(&mut ctx, &changed);
    ctx.commit().await?;
    Ok(true)
}

/// What matters for waking someone's devices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Standing {
    /// Someone is at one of the devices and sees what happens there.
    pub at_device: bool,
    /// Connected, and not hiding it.
    pub present: bool,
    pub dnd: bool,
}

/// Leaves out whoever has never been here.
pub(crate) async fn standings(
    db: &mut PgConnection,
    users: &[String],
    now: i64,
) -> Result<HashMap<Id, Standing>> {
    sqlx::query_as::<_, (String, String, bool, bool)>(
        "SELECT p.user_id, p.choice, count(c.id) > 0, coalesce(bool_or(c.active), false)
         FROM presence p LEFT JOIN (presence_connections c
            JOIN presence_servers s ON s.id = c.server_id AND s.renewed_at > $2)
            ON c.user_id = p.user_id AND c.gone_at IS NULL
         WHERE p.user_id = ANY($1) GROUP BY p.user_id",
    )
    .bind(users)
    .bind(now - LEASE_MS)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(user, choice, connected, active)| {
        let choice = parse_choice(&choice)?;
        let standing = Standing {
            at_device: active,
            present: connected && choice != Choice::Invisible,
            dnd: choice == Choice::Dnd,
        };
        Ok((stored_id(user)?, standing))
    })
    .collect()
}

pub(super) fn text_context() -> Context {
    Context::new(scope::PRESENCE_STATUS)
}

/// As stored: status, sealed text, its end and the version.
pub(super) type Columns = (String, Option<String>, Option<i64>, i64);

pub(super) fn presence(state: &State, user: Id, columns: Columns, now: i64) -> Result<Presence> {
    let (status, text, until, version) = columns;
    let text = text
        .filter(|_| until.is_none_or(|until| until > now))
        .and_then(|sealed| open(state, &text_context(), "status text", &sealed));
    Ok(Presence {
        user,
        status: parse_status(&status)?,
        text: text.map(|text| StatusText { text, until }),
        version,
    })
}

/// The members among these people, in the order asked.
pub(super) async fn present(
    state: &State,
    db: &mut PgConnection,
    users: &[String],
    now: i64,
) -> Result<Vec<Presence>> {
    sqlx::query_as::<_, (String, String, Option<String>, Option<i64>, i64)>(
        "SELECT m.user_id, coalesce(p.status, 'offline'), p.text, p.text_until,
            coalesce(p.version, 0)
         FROM unnest($1::text[]) WITH ORDINALITY AS w(id, place)
         JOIN members m ON m.user_id = w.id LEFT JOIN presence p ON p.user_id = m.user_id
         ORDER BY w.place",
    )
    .bind(users)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(user, status, text, until, version)| {
        presence(state, stored_id(user)?, (status, text, until, version), now)
    })
    .collect()
}

pub(super) async fn own(
    state: &State,
    db: &mut PgConnection,
    user: &Id,
    now: i64,
) -> Result<OwnPresence> {
    let row = sqlx::query_as::<_, (String, String, Option<String>, Option<i64>, i64)>(
        "SELECT choice, status, text, text_until, version FROM presence WHERE user_id = $1",
    )
    .bind(user.as_str())
    .fetch_optional(db)
    .await?;
    let (choice, columns) = match row {
        Some((choice, status, text, until, version)) => {
            (parse_choice(&choice)?, (status, text, until, version))
        }
        None => (Choice::default(), ("offline".into(), None, None, 0)),
    };
    Ok(OwnPresence {
        choice,
        presence: presence(state, user.clone(), columns, now)?,
    })
}

impl Handle for SetStatus {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let before = lock_own(ctx.db(), &user).await?;
        if before.choice == self.choice {
            return Ok(());
        }
        if self.choice == Choice::Invisible {
            let connected: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM presence_connections WHERE user_id = $1)",
            )
            .bind(user.as_str())
            .fetch_one(ctx.db())
            .await?;
            if connected {
                was_online(ctx.db(), &[user.to_string()], now).await?;
            }
        }
        sqlx::query("UPDATE presence SET choice = $2 WHERE user_id = $1")
            .bind(user.as_str())
            .bind(choice_name(self.choice))
            .execute(ctx.db())
            .await?;
        let person = Stored {
            choice: self.choice,
            ..before
        };
        if settle(ctx.db(), &person).await? {
            announce(ctx, std::slice::from_ref(&user));
        }
        tell(ctx, &user, "status", json!({}));
        Ok(())
    }
}

impl Handle for SetStatusText {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let member = access::enter(ctx.db(), &user, &Scope::Workspace, now).await?;
        access::participates(&member, now)?;
        let text = access::maybe(self.text.as_deref(), "The status", MAX_STATUS_TEXT, false)?;
        let until = self.until.filter(|_| text.is_some());
        if until.is_some_and(|until| until <= now) {
            return Err(Error::invalid("Choose a time that is still to come."));
        }
        let sealed = text
            .map(|text| seal(&ctx.state, &text_context(), &text))
            .transpose()?;
        lock_own(ctx.db(), &user).await?;
        sqlx::query(
            "UPDATE presence SET text = $2, text_until = $3, version = version + 1
             WHERE user_id = $1",
        )
        .bind(user.as_str())
        .bind(sealed)
        .bind(until)
        .execute(ctx.db())
        .await?;
        announce(ctx, std::slice::from_ref(&user));
        tell(ctx, &user, "status", json!({}));
        Ok(())
    }
}

impl Answer for GetStatus {
    async fn run(self, view: &mut View) -> Result<OwnPresence> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        own(&state, view.db(), &user, now).await
    }
}

impl Answer for GetPresence {
    async fn run(self, view: &mut View) -> Result<Vec<Presence>> {
        access::browse(view).await?;
        if self.users.len() > MAX_LOOKUP {
            return Err(Error::invalid("Ask for fewer people at once."));
        }
        let users: Vec<String> = self.users.iter().map(Id::to_string).collect();
        let (state, now) = (view.state.clone(), view.now);
        present(&state, view.db(), &users, now).await
    }
}
