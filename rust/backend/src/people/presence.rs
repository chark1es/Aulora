//! Whether people are there. The database holds one row for each connection and
//! hears of it only when it opens, closes, or someone comes to the device or
//! leaves it. What proves that a connection still exists is the one row of its
//! server, which the process renews for all of them together.
use super::{PEOPLE, open, seal, tell};
use crate::{
    Answer, Caller, Ctx, Error, Handle, Job, Result, Run, State, View,
    access::{self, Scope},
    new_id, notifications, stored_id,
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
    collections::{HashMap, hash_map::Entry},
    sync::{
        Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::Duration,
};

/// Between two writes about the devices of one account, however often people come and go.
pub(super) const APART: Duration = Duration::from_secs(3);
/// [`standings`] can be older than the devices by this: one pause between two writes, and the
/// time that the write itself takes. So whoever seems to be there has perhaps just left.
pub(crate) const BEHIND_MS: i64 = APART.as_millis() as i64 + 2_000;
/// So long at most after writes that failed.
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
/// How often a process says that it is alive.
const RENEW: Duration = Duration::from_secs(20);
/// Without a sign of life for this long, a process and its connections are gone.
pub(super) const LEASE_MS: i64 = 90_000;
/// A device that comes back within this time never went offline.
pub(crate) const GRACE_MS: i64 = 20_000;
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

/// Whoever isn't a member has no presence. They may still have an account and a socket.
async fn is_member(db: &mut PgConnection, user: &Id) -> Result<bool> {
    let found = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM members WHERE user_id = $1)")
        .bind(user.as_str())
        .fetch_one(db)
        .await?;
    Ok(found)
}

/// What the database knows of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Saved {
    /// The socket itself is writing it down for the first time.
    Opening,
    /// Nothing, or nobody is sure.
    Unknown,
    As(bool),
    /// Nothing, and that is right: its owner is no member, or signed out.
    Refused,
}

#[derive(Clone)]
struct Live {
    caller: Caller,
    active: bool,
    /// When someone came to the device, or left it.
    since: i64,
    saved: Saved,
}

/// The open sockets of one account.
#[derive(Default)]
struct Devices {
    live: HashMap<Id, Live>,
    /// Closed, and the database doesn't know it yet.
    closed: Vec<Id>,
    /// Someone writes for this account. Only one does at a time, and looks again before it
    /// stops, so that the last state always arrives.
    writing: bool,
}

impl Devices {
    fn is_behind(&self) -> bool {
        let behind = |live: &Live| match live.saved {
            Saved::Unknown => true,
            Saved::As(active) => active != live.active,
            Saved::Opening | Saved::Refused => false,
        };
        !self.closed.is_empty() || self.live.values().any(behind)
    }
}

/// The open sockets of this process.
#[derive(Default)]
pub(crate) struct Connections {
    server: OnceLock<Id>,
    people: Mutex<HashMap<Id, Devices>>,
    renewing: AtomicBool,
    /// The database missed something. The next renewal tells it everything.
    behind: AtomicBool,
}

impl Connections {
    fn people(&self) -> MutexGuard<'_, HashMap<Id, Devices>> {
        self.people.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn server(&self, now: i64) -> &Id {
        self.server.get_or_init(|| new_id(now))
    }

    fn note(&self, user: &Id, id: &Id, saved: Saved) {
        let mut people = self.people();
        let live = people.get_mut(user).and_then(|all| all.live.get_mut(id));
        if let Some(live) = live {
            live.saved = saved;
        }
    }

    fn is_open(&self, user: &Id, id: &Id) -> bool {
        let people = self.people();
        people
            .get(user)
            .is_some_and(|all| all.live.contains_key(id))
    }

    /// Whether the caller writes for this account now. Then it has to call `release`.
    fn claim(&self, user: &Id) -> bool {
        let mut people = self.people();
        let Some(devices) = people.get_mut(user) else {
            return false;
        };
        let is_free = !devices.writing && devices.is_behind();
        devices.writing |= is_free;
        is_free
    }

    /// Lets somebody else write.
    fn give_up(&self, user: &Id) {
        if let Some(devices) = self.people().get_mut(user) {
            devices.writing = false;
        }
    }

    /// Returns false, and keeps the claim, if there is something new to write.
    fn release(&self, user: &Id) -> bool {
        let mut people = self.people();
        let Entry::Occupied(mut entry) = people.entry(user.clone()) else {
            return true;
        };
        let devices = entry.get_mut();
        if devices.is_behind() {
            return false;
        }
        devices.writing = false;
        if devices.live.is_empty() {
            entry.remove();
        }
        true
    }
}

/// One socket, as presence sees it. Dropping it is what closes it, so that it
/// can't be forgotten, not even by a panic.
pub(crate) struct Connection {
    state: State,
    caller: Caller,
    id: Id,
    /// The last sign of life, by the server's clock.
    heard: AtomicI64,
}

impl Connection {
    pub(crate) fn new(state: &State, caller: &Caller) -> Self {
        Self {
            state: state.clone(),
            caller: caller.clone(),
            id: new_id(state.now()),
            heard: AtomicI64::new(state.now()),
        }
    }

    /// The device has said something, or answered a ping. Costs nothing.
    pub(crate) fn heard(&self) {
        self.heard.store(self.state.now(), Ordering::Relaxed);
    }

    /// Never fails: a socket is worth more than its owner's presence.
    pub(crate) async fn open(&self) {
        // Tests start servers without this feature.
        if !self.state.registry().streams.contains_key(PEOPLE) {
            return;
        }
        let live = Live {
            caller: self.caller.clone(),
            active: true,
            since: self.state.now(),
            saved: Saved::Opening,
        };
        let (user, connections) = (&self.caller.user, self.state.connections());
        connections
            .people()
            .entry(user.clone())
            .or_default()
            .live
            .insert(self.id.clone(), live.clone());
        keep_renewing(&self.state);
        let saved = register(&self.state, &self.id, &live, true).await;
        let saved = saved.unwrap_or_else(|e| {
            drop(e.into_failure());
            Saved::Unknown
        });
        connections.note(user, &self.id, saved);
        write_soon(&self.state, user);
    }

    /// Someone came to the device or left it. Only notes it, so it costs the same however
    /// often a client says so.
    pub(crate) fn active(&self, active: bool) {
        let (user, now) = (&self.caller.user, self.state.now());
        let since = {
            let mut people = self.state.connections().people();
            let live = people
                .get_mut(user)
                .and_then(|all| all.live.get_mut(&self.id));
            let Some(live) = live.filter(|live| live.active != active) else {
                return;
            };
            live.active = active;
            std::mem::replace(&mut live.since, now)
        };
        if !active {
            self.state.doubts().was_there(user, since, now);
        }
        write_soon(&self.state, user);
    }

    /// What this account may do has changed, so it may have become a member.
    pub(crate) fn look_again(&self) {
        let user = &self.caller.user;
        {
            let mut people = self.state.connections().people();
            let live = people
                .get_mut(user)
                .and_then(|all| all.live.get_mut(&self.id));
            let Some(live) = live.filter(|live| live.saved == Saved::Refused) else {
                return;
            };
            live.saved = Saved::Unknown;
        }
        write_soon(&self.state, user);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let user = &self.caller.user;
        let live = {
            let mut people = self.state.connections().people();
            let Some(devices) = people.get_mut(user) else {
                return;
            };
            let Some(live) = devices.live.remove(&self.id) else {
                return;
            };
            devices.closed.push(self.id.clone());
            live
        };
        if live.active {
            let heard = self.heard.load(Ordering::Relaxed);
            notifications::ended(&self.state, user, (live.since, heard));
        }
        // Without a runtime the process is ending, and its lease ends too.
        if tokio::runtime::Handle::try_current().is_ok() {
            write_soon(&self.state, user);
        }
    }
}

/// Writes down what is new about this account's devices: now, or once the last write is
/// [`APART`] ago. Then it tells the state of that moment, and not what was in between.
fn write_soon(state: &State, user: &Id) {
    if !state.connections().claim(user) {
        return;
    }
    let (state, user) = (state.clone(), user.clone());
    tokio::spawn(async move {
        let mut pause = APART;
        loop {
            pause = match write(&state, &user, true).await {
                Ok(()) => APART,
                Err(e) => {
                    if state.pool().is_closed() {
                        return;
                    }
                    // At a limit nothing was asked of the database, so it needs no rest.
                    let is_limit = matches!(e, Error::Failure(_));
                    drop(e.into_failure());
                    match is_limit {
                        true => APART,
                        false => (pause * 2).min(LONGEST_PAUSE),
                    }
                }
            };
            tokio::time::sleep(pause).await;
            if state.connections().release(&user) {
                return;
            }
        }
    });
}

/// Only for whoever has claimed this account. What fails stays to be written. `limited` is for
/// everything that a client can cause by itself.
async fn write(state: &State, user: &Id, limited: bool) -> Result<()> {
    let connections = state.connections();
    let (closed, live) = {
        let mut people = connections.people();
        let Some(devices) = people.get_mut(user) else {
            return Ok(());
        };
        (std::mem::take(&mut devices.closed), devices.live.clone())
    };
    // Without a limit, because whoever is gone has to go offline. It is one write for all of them.
    if !closed.is_empty()
        && let Err(e) = leave(state, user, &closed).await
    {
        let mut people = connections.people();
        people
            .entry(user.clone())
            .or_default()
            .closed
            .extend(closed);
        return Err(e);
    }
    let mut moved = Vec::new();
    for (id, live) in live {
        match live.saved {
            Saved::Unknown => {
                let saved = register(state, &id, &live, limited).await?;
                connections.note(user, &id, saved);
            }
            Saved::As(active) if active != live.active => moved.push((id, live)),
            _ => {}
        }
    }
    let Some((_, first)) = moved.first() else {
        return Ok(());
    };
    let is_there = tell_moves(state, &first.caller, &moved, limited).await?;
    for (id, live) in &moved {
        let saved = match is_there {
            true => Saved::As(live.active),
            false => Saved::Refused,
        };
        connections.note(user, id, saved);
    }
    Ok(())
}

/// Takes one of the account's changes and its turn at the database, if it is limited.
async fn begin(state: &State, caller: &Caller, limited: bool) -> Result<Ctx> {
    if limited {
        state.usage().change(&caller.user)?;
    }
    Ctx::begin(state, limited.then(|| caller.clone())).await
}

async fn register(state: &State, id: &Id, live: &Live, limited: bool) -> Result<Saved> {
    let mut ctx = begin(state, &live.caller, limited).await?;
    let (now, user) = (ctx.now, &live.caller.user);
    match live.caller.again(ctx.db(), now, true).await {
        // The session ended in this moment, and its socket ends too.
        Err(e) if e.code() == Code::SignInRequired => return Ok(Saved::Refused),
        proven => proven?,
    }
    if !is_member(ctx.db(), user).await? {
        return Ok(Saved::Refused);
    }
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
    ctx.commit().await?;
    Ok(Saved::As(live.active))
}

/// On which of their devices someone is now. False if they aren't a member any more.
async fn tell_moves(
    state: &State,
    caller: &Caller,
    moved: &[(Id, Live)],
    limited: bool,
) -> Result<bool> {
    let mut ctx = begin(state, caller, limited).await?;
    let (now, user) = (ctx.now, &caller.user);
    let Some(person) = lock(ctx.db(), user).await? else {
        return Ok(false);
    };
    if !is_member(ctx.db(), user).await? {
        return Ok(false);
    }
    let ids: Vec<&str> = moved.iter().map(|(id, _)| id.as_str()).collect();
    let active: Vec<bool> = moved.iter().map(|(_, live)| live.active).collect();
    let sessions = moved.iter().map(|(_, live)| live.caller.session.as_str());
    // A session that has ended says nothing any more.
    sqlx::query(
        "UPDATE presence_connections c SET active = w.active
         FROM unnest($1::text[], $2::boolean[], $3::text[]) AS w(id, active, session)
         JOIN sessions s ON s.id = w.session AND s.revoked_at IS NULL AND s.expires_at > $5
         WHERE c.id = w.id AND c.user_id = $4 AND s.user_id = $4",
    )
    .bind(ids)
    .bind(active)
    .bind(sessions.collect::<Vec<&str>>())
    .bind(user.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    if settle(ctx.db(), &person).await? {
        announce(&mut ctx, std::slice::from_ref(user));
    }
    ctx.commit().await?;
    Ok(true)
}

/// The device may be back in a moment, so [`Settle`] decides later.
async fn leave(state: &State, user: &Id, ids: &[Id]) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    // In the order in which the job locks its own row and the person.
    let job = Settle { user: user.clone() };
    ctx.enqueue(&job, Some(user.as_str()), now + GRACE_MS)
        .await?;
    // This also waits for a socket that closed while it was still being written down.
    if lock(ctx.db(), user).await?.is_none() {
        return Ok(());
    }
    let ids: Vec<&str> = ids.iter().map(Id::as_str).collect();
    sqlx::query(
        "UPDATE presence_connections SET gone_at = $2
         WHERE id = ANY($1) AND user_id = $3 AND gone_at IS NULL",
    )
    .bind(ids)
    .bind(now)
    .bind(user.as_str())
    .execute(ctx.db())
    .await?;
    ctx.commit().await
}

fn missed(state: &State, error: Error) {
    if state.pool().is_closed() {
        return;
    }
    state.connections().behind.store(true, Ordering::SeqCst);
    drop(error.into_failure());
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
    // What the database knows is read first. A socket is in `people` before it is
    // in the database, so whatever is missing there afterwards has closed.
    let known: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, user_id FROM presence_connections WHERE server_id = $1 AND gone_at IS NULL",
    )
    .bind(connections.server(now).as_str())
    .fetch_all(state.pool())
    .await?;
    for (id, user) in known {
        let (id, user) = (stored_id(id)?, stored_id(user)?);
        if !connections.is_open(&user, &id) {
            leave(state, &user, &[id]).await?;
        }
    }
    let users: Vec<Id> = {
        let mut people = connections.people();
        for live in people.values_mut().flat_map(|all| all.live.values_mut()) {
            if live.saved != Saved::Opening {
                live.saved = Saved::Unknown;
            }
        }
        people.keys().cloned().collect()
    };
    for user in users {
        // Otherwise someone writes for them already, and sees that there is more.
        if connections.claim(&user) {
            let written = write(state, &user, false).await;
            if !connections.release(&user) {
                connections.give_up(&user);
                write_soon(state, &user);
            }
            written?;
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

/// Leaves out whoever has never been here. It tells how things were up to [`BEHIND_MS`] ago.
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
        access::enter(ctx.db(), &user, &Scope::Workspace, now).await?;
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
