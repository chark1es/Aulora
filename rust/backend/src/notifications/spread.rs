//! From a notice to the devices that it wakes. One leased job does it in small
//! steps: it writes down the next page of devices, wakes the ones that are due,
//! and goes to the back of the queue, so that a call to everyone in a large
//! workspace doesn't hold up anybody else's message.
use super::{
    for_you, hush,
    push::{self, Kind, Outcome, Push, Sent, Wake},
    room::Place,
    silence::{self, Doubt},
    wakes::{self, Candidate, Reached, Reason},
};
use crate::{
    Ctx, Job, Result, Run, State,
    people::{BEHIND_MS, GRACE_MS},
    stored_id,
};
use aulora_api::{Id, notifications::NoticeKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::{task::JoinSet, time::timeout};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long a call rings in 1.x and 2.0.
const RING_MS: i64 = 60_000;
/// People whose devices are written down in one transaction.
const PAGE: i64 = 100;
/// Requests that begin together.
const AT_ONCE: usize = 25;
/// So long a job waits for the answers. Most have arrived by then, and the others are written
/// down whenever they come.
const PATIENCE: Duration = Duration::from_secs(1);
/// When someone with too many wakes under way gets the next one.
const NO_ROOM_MS: i64 = 2_000;
/// Batches of requests before other jobs get their turn.
const ROUNDS: usize = 4;
const MAX_ATTEMPTS: i32 = 12;
/// After so many wakes in a row without an answer, or with a late one, an address gets none for
/// a while.
const UNANSWERED: i32 = 3;
const LEFT_ALONE_MS: i64 = 15 * 60 * 1000;
const FIRST_PAUSE_MS: i64 = 2_000;
const LONGEST_PAUSE_MS: i64 = 60 * 60 * 1000;

/// Whom a notice is for. Everyone named here is checked again just before their
/// devices are woken, so it does no harm to name someone who can't see it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Audience {
    /// Named by hand or through a role, or it is only for them.
    pub people: Vec<Id>,
    /// Those who only follow the card. See [`told_since`].
    pub followers: Vec<Id>,
    /// Everyone who has joined the channel of the notice.
    pub members: bool,
    /// Everyone who has joined one of these, as `#channel` mentions do.
    pub channels: Vec<Id>,
    /// The same for every channel in these categories.
    pub categories: Vec<Id>,
    pub everyone: bool,
    /// Only those who are connected.
    pub here: bool,
    /// The thread that it happened in. A reply that names nobody is only for those who
    /// follow it, and whoever unfollowed it hears only of their own name.
    pub thread: Option<Id>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Notice {
    pub kind: NoticeKind,
    /// The message, call, meeting, card, connection or entry of the GitHub queue.
    pub subject: Id,
    /// Where it happens. Only who sees this is woken, and its preferences apply.
    pub channel: Option<Id>,
    /// Who caused it, and isn't woken by it.
    pub from: Option<Id>,
    pub to: Audience,
}

pub(super) fn kind_name(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::Message => "message",
        NoticeKind::Ring => "ring",
        NoticeKind::MissedCall => "missed_call",
        NoticeKind::Meeting => "meeting",
        NoticeKind::Card => "card",
        NoticeKind::Review => "review",
        NoticeKind::Connection => "connection",
        NoticeKind::File => "file",
    }
}

pub(super) fn parse_kind(name: &str) -> Result<NoticeKind> {
    Ok(match name {
        "message" => NoticeKind::Message,
        "ring" => NoticeKind::Ring,
        "missed_call" => NoticeKind::MissedCall,
        "meeting" => NoticeKind::Meeting,
        "card" => NoticeKind::Card,
        "review" => NoticeKind::Review,
        "connection" => NoticeKind::Connection,
        "file" => NoticeKind::File,
        _ => return Err(anyhow::anyhow!("a stored notice is of an unknown kind").into()),
    })
}

/// Wakes the devices of these people soon after the transaction commits, and
/// never if it doesn't. It takes no lock and works out nobody yet, so it is
/// cheap. If this server can wake nothing, it does nothing.
pub(crate) async fn notify(ctx: &mut Ctx, notice: &Notice) -> Result<()> {
    let state = ctx.state.clone();
    if Push::load(&state, ctx.db()).await?.is_off() {
        return Ok(());
    }
    let (now, id) = (ctx.now, ctx.new_id());
    let lasts = match notice.kind {
        NoticeKind::Ring => RING_MS,
        _ => DAY_MS,
    };
    sqlx::query(
        "INSERT INTO notices (id, kind, subject, channel_id, sender, audience, created_at,
            expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id.as_str())
    .bind(kind_name(notice.kind))
    .bind(notice.subject.as_str())
    .bind(notice.channel.as_ref().map(Id::as_str))
    .bind(notice.from.as_ref().map(Id::as_str))
    .bind(serde_json::to_value(&notice.to)?)
    .bind(now)
    .bind(now + lasts)
    .execute(ctx.db())
    .await?;
    come_back(ctx, &id, notice.kind, now).await
}

/// Queues the job of this notice. Rings have one of their own, so that they wait for nothing else.
async fn come_back(ctx: &mut Ctx, id: &Id, kind: NoticeKind, at: i64) -> Result<()> {
    let (notice, key) = (id.clone(), Some(id.as_str()));
    match kind {
        NoticeKind::Ring => ctx.enqueue(&Ring { notice }, key, at).await,
        _ => ctx.enqueue(&Deliver { notice }, key, at).await,
    }
}

/// The followers whom a notice about this subject named since then. Leave them
/// out of the next one, so that a lively card doesn't wake them every minute.
pub(crate) async fn told_since(
    db: &mut PgConnection,
    subject: &Id,
    since: i64,
) -> Result<HashSet<Id>> {
    let told: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT f FROM notices n, jsonb_array_elements_text(n.audience->'followers') f
         WHERE n.subject = $1 AND n.created_at > $2",
    )
    .bind(subject.as_str())
    .bind(since)
    .fetch_all(db)
    .await?;
    told.into_iter().map(stored_id).collect()
}

/// Takes back what these messages, calls, meetings or cards announced, for
/// everyone or only for some. Wakes that haven't left aren't sent, and a device
/// that was woken learns from `GetWake` that there is nothing to show.
pub(crate) async fn withdraw(ctx: &mut Ctx, subjects: &[Id], people: Option<&[Id]>) -> Result<()> {
    let subjects: Vec<&str> = subjects.iter().map(Id::as_str).collect();
    match people {
        None => {
            for_you::forget(ctx, &subjects).await?;
            hush::withdrawn(ctx, &subjects, None).await?;
            sqlx::query("DELETE FROM notices WHERE subject = ANY($1)")
                .bind(subjects)
                .execute(ctx.db())
                .await?
        }
        Some(people) => {
            let people: Vec<&str> = people.iter().map(Id::as_str).collect();
            hush::withdrawn(ctx, &subjects, Some(&people)).await?;
            sqlx::query(
                "UPDATE notices SET withdrawn = withdrawn || $2::text[] WHERE subject = ANY($1)",
            )
            .bind(subjects)
            .bind(people)
            .execute(ctx.db())
            .await?
        }
    };
    Ok(())
}

/// A stored notice.
pub(super) struct Stored {
    pub kind: NoticeKind,
    pub subject: Id,
    pub channel: Option<Id>,
    pub sender: Option<String>,
    pub audience: Audience,
    pub withdrawn: Vec<String>,
    pub created_at: i64,
    pub expires_at: i64,
    pub reached: Option<String>,
    pub spread: bool,
}

type Row = (
    String,
    String,
    Option<String>,
    Option<String>,
    Value,
    Vec<String>,
    i64,
    i64,
    Option<String>,
    bool,
);

/// Locks a notice. `None` if it was taken back or has ended.
async fn open(db: &mut PgConnection, notice: &Id, now: i64) -> Result<Option<Stored>> {
    let row = sqlx::query_as::<_, Row>(
        "SELECT kind, subject, channel_id, sender, audience, withdrawn, created_at, expires_at,
            reached, spread
         FROM notices WHERE id = $1 AND NOT done AND expires_at > $2 FOR UPDATE",
    )
    .bind(notice.as_str())
    .bind(now)
    .fetch_optional(db)
    .await?;
    row.map(
        |(
            kind,
            subject,
            channel,
            sender,
            audience,
            withdrawn,
            created,
            expires,
            reached,
            spread,
        )| {
            Ok(Stored {
                kind: parse_kind(&kind)?,
                subject: stored_id(subject)?,
                channel: channel.map(stored_id).transpose()?,
                sender,
                audience: serde_json::from_value(audience)?,
                withdrawn,
                created_at: created,
                expires_at: expires,
                reached,
                spread,
            })
        },
    )
    .transpose()
}

#[derive(Serialize, Deserialize)]
pub(super) struct Deliver {
    notice: Id,
}

impl Job for Deliver {
    const KIND: &'static str = "notifications.deliver";
    const LANE: crate::Lane = crate::Lane::Push;

    async fn run(self, run: &Run) -> Result<()> {
        deliver(run, &self.notice, false).await
    }
}

/// The same for a call.
#[derive(Serialize, Deserialize)]
pub(super) struct Ring {
    notice: Id,
}

impl Job for Ring {
    const KIND: &'static str = "notifications.ring";
    const LANE: crate::Lane = crate::Lane::Rings;

    async fn run(self, run: &Run) -> Result<()> {
        deliver(run, &self.notice, true).await
    }
}

async fn deliver(run: &Run, id: &Id, is_ring: bool) -> Result<()> {
    write_page(run, id).await?;
    for _ in 0..ROUNDS {
        let places = run.state.room().wait(is_ring).await;
        let batch = claim(run, id, is_ring, places.min(AT_ONCE)).await?;
        if batch.found == 0 {
            break;
        }
        send(run, batch).await;
    }
    go_on(run, id).await
}

/// Writes down the next devices. The page and its end are committed together,
/// so a second try goes on behind it.
async fn write_page(run: &Run, id: &Id) -> Result<()> {
    let mut ctx = run.begin().await?;
    let now = ctx.now;
    let Some(notice) = open(ctx.db(), id, now).await? else {
        return Ok(());
    };
    if notice.spread {
        return Ok(());
    }
    let candidates = wakes::page(ctx.db(), &notice, PAGE).await?;
    let last = candidates.last().map(|person| person.user.clone());
    let spread = (candidates.len() as i64) < PAGE;
    let mut users = Vec::with_capacity(candidates.len());
    let mut reasons = Vec::with_capacity(candidates.len());
    let mut places = Vec::with_capacity(candidates.len());
    for Candidate {
        user,
        reason,
        place,
    } in candidates
    {
        users.push(user);
        reasons.push(reason.name());
        places.push(place.map(String::from));
    }
    sqlx::query(
        "INSERT INTO wakes (notice_id, device_id, user_id, reason, place, next_at)
         SELECT $1, d.id, d.user_id, w.reason, w.place, $5
         FROM unnest($2::text[], $3::text[], $4::text[]) AS w(user_id, reason, place)
         JOIN devices d ON d.user_id = w.user_id AND d.kind IS NOT NULL
            AND d.session_id IS NOT NULL
         ON CONFLICT DO NOTHING",
    )
    .bind(id.as_str())
    .bind(users)
    .bind(reasons)
    .bind(places)
    .bind(now)
    .execute(ctx.db())
    .await?;
    sqlx::query("UPDATE notices SET reached = coalesce($2, reached), spread = $3 WHERE id = $1")
        .bind(id.as_str())
        .bind(last)
        .bind(spread)
        .execute(ctx.db())
        .await?;
    ctx.commit().await
}

/// A wake that this worker alone may send now.
struct Claimed {
    /// Several accounts can be signed in on one phone. It is woken once for all of them, and
    /// asks for each what it was about.
    devices: Vec<String>,
    /// Of the first of them.
    attempts: i32,
    /// How often in a row the address didn't answer before this.
    unanswered: i32,
    /// Of the address.
    hash: Vec<u8>,
    wake: Wake,
    _place: Place,
}

struct Batch {
    /// How many were due, also those that turned out to be unwanted.
    found: usize,
    wakes: Vec<Claimed>,
    /// The settings of this moment. They can change while the server runs, so
    /// every batch reads them again.
    push: Arc<Push>,
}

type Due = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    i32,
    i32,
    i64,
    Vec<u8>,
    bool,
);

/// Takes the wakes that are due, and decides for each person at this moment
/// whether they may see it and want to hear of it.
async fn claim(run: &Run, id: &Id, is_ring: bool, most: usize) -> Result<Batch> {
    let mut ctx = run.begin().await?;
    let now = ctx.now;
    let push = Arc::new(Push::load(&run.state, ctx.db()).await?);
    let nothing = Batch {
        found: 0,
        wakes: Vec::new(),
        push: push.clone(),
    };
    let Some(notice) = open(ctx.db(), id, now).await? else {
        return Ok(nothing);
    };
    let due = sqlx::query_as::<_, Due>(
        // All accounts of a phone together, also those that would be due a moment later. If one
        // of them can still come with the next page of people, the phone waits for that.
        "WITH due AS (SELECT d.address_hash
            FROM wakes w JOIN devices d ON d.id = w.device_id AND d.user_id = w.user_id
            WHERE w.notice_id = $1 AND w.state = 'waiting' AND w.next_at <= $2
            ORDER BY w.next_at, w.device_id LIMIT $3)
         SELECT w.device_id, d.user_id, d.kind, d.address, w.reason, w.place, w.attempts,
            d.unanswered, d.silent_until, d.address_hash,
            NOT $4::boolean AND EXISTS (SELECT 1 FROM devices o
                WHERE o.address_hash = d.address_hash AND o.user_id > $5::text)
         FROM wakes w JOIN devices d ON d.id = w.device_id AND d.user_id = w.user_id
         WHERE w.notice_id = $1 AND w.state = 'waiting'
            AND d.address_hash IN (SELECT address_hash FROM due)
         ORDER BY w.next_at, w.device_id FOR UPDATE OF w",
    )
    .bind(id.as_str())
    .bind(now)
    .bind(most as i64)
    .bind(notice.spread)
    .bind(&notice.reached)
    .fetch_all(ctx.db())
    .await?;
    if due.is_empty() {
        return Ok(nothing);
    }
    let mut reached = HashMap::new();
    for (_, user, _, _, reason, place, ..) in &due {
        reached.insert(
            user.clone(),
            Reached {
                reason: Reason::parse(reason)?,
                place: place.clone().map(stored_id).transpose()?,
            },
        );
    }
    let wanted = wakes::wanted(ctx.db(), &notice, &reached, now).await?;
    let found = due.len();
    let (mut sent, mut dropped) = (Vec::new(), Vec::new());
    let mut wakes: Vec<Claimed> = Vec::new();
    // Where in `wakes` the one of an address is.
    let mut woken: HashMap<Vec<u8>, usize> = HashMap::new();
    let (mut later, mut there) = (Vec::new(), Vec::new());
    // Whoever is at a device sees it there. But who seems to be there can have closed it just
    // before this came, and nobody has written that down yet. So it is looked at once more when
    // that is certain. By then they have read it, are still there, or are woken.
    let certain_at = notice.created_at + BEHIND_MS;
    for one in due {
        let (device, user, kind, sealed, _, _, attempts, unanswered, silent_until, hash, more) =
            one;
        if now < certain_at && wanted.there.contains_key(&user) {
            there.push(device);
            continue;
        }
        let kind = Kind::parse(&kind).filter(|kind| push.reaches(*kind));
        let address = kind
            .filter(|_| wanted.now.contains(&user) && silent_until <= now)
            .and_then(|kind| Some((kind, address(&run.state, &device, &sealed)?)));
        let Some((kind, address)) = address else {
            dropped.push(device);
            continue;
        };
        if let Some(first) = woken.get(&hash).and_then(|at| wakes.get_mut(*at)) {
            sent.push(device.clone());
            first.devices.push(device);
            first.unanswered = first.unanswered.max(unanswered);
            continue;
        }
        if more {
            later.push(device);
            continue;
        }
        let Some(place) = run.state.room().take(is_ring, &user) else {
            later.push(device);
            continue;
        };
        sent.push(device.clone());
        woken.insert(hash.clone(), wakes.len());
        wakes.push(Claimed {
            devices: vec![device],
            attempts: attempts + 1,
            unanswered,
            hash,
            wake: Wake {
                notice: id.clone(),
                about: notice.kind,
                kind,
                address,
                expires_at: notice.expires_at,
            },
            _place: place,
        });
    }
    sqlx::query(
        "UPDATE wakes SET state = CASE WHEN device_id = ANY($2) THEN 'sent' ELSE 'dropped' END,
            attempts = attempts + 1
         WHERE notice_id = $1 AND (device_id = ANY($2) OR device_id = ANY($3))",
    )
    .bind(id.as_str())
    .bind(sent)
    .bind(dropped)
    .execute(ctx.db())
    .await?;
    for (devices, at) in [(later, now + NO_ROOM_MS), (there, certain_at)] {
        if devices.is_empty() {
            continue;
        }
        sqlx::query("UPDATE wakes SET next_at = $3 WHERE notice_id = $1 AND device_id = ANY($2)")
            .bind(id.as_str())
            .bind(devices)
            .bind(at)
            .execute(ctx.db())
            .await?;
    }
    ctx.commit().await?;
    if now >= certain_at {
        doubt(&run.state, id, &notice, &reached, &wanted.there, now).await;
    }
    Ok(Batch { found, wakes, push })
}

/// These people were left alone, because they are at a device. Whether that is true shows only
/// once the device is heard again, or isn't.
async fn doubt(
    state: &State,
    id: &Id,
    notice: &Stored,
    reached: &HashMap<String, Reached>,
    there: &HashMap<String, bool>,
    now: i64,
) {
    let mut lost = Vec::new();
    for (name, is_meant) in there {
        let (Some(reached), Some(user)) = (reached.get(name), Id::new(name.clone())) else {
            continue;
        };
        let doubt = Doubt {
            user,
            notice: id.clone(),
            kind: notice.kind,
            reason: reached.reason,
            place: reached.place.clone(),
            channel: notice.channel.clone(),
            is_meant: *is_meant,
            created_at: notice.created_at,
        };
        lost.extend(state.doubts().keep(doubt, now));
    }
    silence::look_again(state, lost).await;
}

/// Brings back the wakes of one person that were dropped, so that the job decides once more.
/// Not at once: whoever only lost the connection is back by then.
pub(super) async fn again(state: &State, doubt: &Doubt) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let (id, now) = (&doubt.notice, ctx.now);
    let at = now + GRACE_MS;
    // In the order of the job: its own row, the notice, the wakes.
    come_back(&mut ctx, id, doubt.kind, at).await?;
    let open = sqlx::query("UPDATE notices SET done = false WHERE id = $1 AND expires_at > $2")
        .bind(id.as_str())
        .bind(at)
        .execute(ctx.db())
        .await?;
    // It was taken back, or is over.
    if open.rows_affected() == 0 {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO wakes AS w (notice_id, device_id, user_id, reason, place, next_at)
         SELECT $1, d.id, d.user_id, $3, $4, $5 FROM devices d
         WHERE d.user_id = $2 AND d.kind IS NOT NULL AND d.session_id IS NOT NULL
         ON CONFLICT (notice_id, device_id) DO UPDATE SET state = 'waiting', next_at = $5
         WHERE w.state = 'dropped'",
    )
    .bind(id.as_str())
    .bind(doubt.user.as_str())
    .bind(doubt.reason.name())
    .bind(doubt.place.as_ref().map(Id::as_str))
    .bind(at)
    .execute(ctx.db())
    .await?;
    ctx.commit().await
}

pub(super) fn address(state: &State, device: &str, sealed: &str) -> Option<String> {
    let context = super::devices::context(device);
    match state.keys().open_string(&context, sealed) {
        Ok(address) => Some(address),
        Err(e) => {
            eprintln!("a stored push address can't be opened: {e}");
            None
        }
    }
}

/// What has ended soon. The others go on by themselves.
pub(super) async fn soon<T: Send + 'static>(mut sending: JoinSet<T>) -> Vec<T> {
    let mut ended = Vec::new();
    let all = async {
        while let Some(one) = sending.join_next().await {
            ended.extend(one);
        }
    };
    if timeout(PATIENCE, all).await.is_err() {
        sending.detach_all();
    }
    ended
}

/// Holds no transaction, because the other side may take its time.
async fn send(run: &Run, batch: Batch) {
    let mut sending = JoinSet::new();
    for claimed in batch.wakes {
        let (state, push) = (run.state.clone(), batch.push.clone());
        sending.spawn(async move {
            let sent = push.send(&state, &claimed.wake).await;
            if let Err(e) = record(&state, &claimed, &sent).await {
                drop(e.into_failure());
            }
            sent.outcome
        });
    }
    let ended = soon(sending).await;
    let refused = ended.iter().filter(|one| **one == Outcome::GivenUp).count();
    if refused > 0 {
        eprintln!("{refused} wakes were refused. Check the push settings");
    }
}

fn pause(attempts: i32) -> i64 {
    let base = (FIRST_PAUSE_MS << (attempts - 1).clamp(0, 20)).min(LONGEST_PAUSE_MS);
    base + rand::random_range(0..=base / 2)
}

/// The job may have ended meanwhile, so this brings it back if there is more to do.
async fn try_again(state: &State, claimed: &Claimed) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let id = &claimed.wake.notice;
    let at = ctx.now + pause(claimed.attempts);
    // In the order of the job: its own row, the notice, the wake.
    come_back(&mut ctx, id, claimed.wake.about, at).await?;
    sqlx::query("UPDATE notices SET done = false WHERE id = $1 AND done")
        .bind(id.as_str())
        .execute(ctx.db())
        .await?;
    // All of them, because the first one can sign out until then.
    let waits = sqlx::query(
        "UPDATE wakes SET state = 'waiting', over = false, next_at = $4
         WHERE notice_id = $1 AND device_id = ANY($2) AND state = 'sent'
         AND EXISTS (SELECT 1 FROM wakes f WHERE f.notice_id = $1 AND f.device_id = ($2::text[])[1]
            AND f.state = 'sent' AND f.attempts = $3)",
    )
    .bind(id.as_str())
    .bind(&claimed.devices)
    .bind(claimed.attempts)
    .bind(at)
    .execute(ctx.db())
    .await?;
    if waits.rows_affected() == 0 {
        return Ok(());
    }
    ctx.commit().await
}

async fn record(state: &State, claimed: &Claimed, sent: &Sent) -> Result<()> {
    if sent.is_late {
        // Such an address takes places from everybody else, so it is left alone for a while. It
        // isn't forgotten, because its service can have trouble. Wakes that were under way
        // together count once, so that one bad moment isn't three.
        sqlx::query(
            "UPDATE devices SET unanswered = $4 + 1,
                silent_until = CASE WHEN $4 + 1 >= $2 THEN $3 ELSE silent_until END
             WHERE address_hash = $1 AND unanswered <= $4",
        )
        .bind(&claimed.hash)
        .bind(UNANSWERED)
        .bind(state.now() + LEFT_ALONE_MS)
        .bind(claimed.unanswered)
        .execute(state.pool())
        .await?;
    } else if sent.outcome == Outcome::Done && claimed.unanswered > 0 {
        sqlx::query("UPDATE devices SET unanswered = 0, silent_until = 0 WHERE address_hash = $1")
            .bind(&claimed.hash)
            .execute(state.pool())
            .await?;
    }
    match sent.outcome {
        Outcome::Done | Outcome::Unsure => {}
        Outcome::Later if claimed.attempts < MAX_ATTEMPTS => try_again(state, claimed).await?,
        Outcome::Later | Outcome::GivenUp => {
            sqlx::query(
                "UPDATE wakes SET state = 'dropped' WHERE notice_id = $1 AND device_id = ANY($2)",
            )
            .bind(claimed.wake.notice.as_str())
            .bind(&claimed.devices)
            .execute(state.pool())
            .await?;
        }
        Outcome::Gone => {
            // For every account on that phone. A device that has registered another address since
            // isn't found by this one.
            sqlx::query("DELETE FROM devices WHERE address_hash = $1")
                .bind(&claimed.hash)
                .execute(state.pool())
                .await?;
        }
    }
    Ok(())
}

/// Comes back for the next page or the next try, or ends the notice.
async fn go_on(run: &Run, id: &Id) -> Result<()> {
    let mut ctx = run.begin().await?;
    let now = ctx.now;
    // Nothing is left to wake for a device that signed out meanwhile.
    sqlx::query(
        "DELETE FROM wakes w WHERE w.notice_id = $1 AND w.state = 'waiting'
         AND NOT EXISTS (SELECT 1 FROM devices d WHERE d.id = w.device_id)",
    )
    .bind(id.as_str())
    .execute(ctx.db())
    .await?;
    let next = match open(ctx.db(), id, now).await? {
        None => None,
        Some(notice) if !notice.spread => Some((notice.kind, now)),
        Some(notice) => sqlx::query_scalar::<_, Option<i64>>(
            "SELECT min(next_at) FROM wakes WHERE notice_id = $1 AND state = 'waiting'",
        )
        .bind(id.as_str())
        .fetch_one(ctx.db())
        .await?
        .map(|at| (notice.kind, at)),
    };
    match next {
        Some((kind, at)) => come_back(&mut ctx, id, kind, at.max(now)).await?,
        None => {
            // What was sent stays, for the client that asks about it.
            for sql in [
                "UPDATE notices SET done = true WHERE id = $1",
                "DELETE FROM wakes WHERE notice_id = $1 AND state <> 'sent'",
            ] {
                sqlx::query(sql).bind(id.as_str()).execute(ctx.db()).await?;
            }
        }
    }
    ctx.commit().await
}

/// Finds notices whose job gave up, and forgets what is over.
#[derive(Serialize, Deserialize)]
pub(super) struct Sweep {}

const SWEEP: Duration = Duration::from_secs(5 * 60);
const OLD_DEVICE_DAYS: i64 = 180;

impl Job for Sweep {
    const KIND: &'static str = "notifications.sweep";
    const EVERY: Option<Duration> = Some(SWEEP);

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let mut ctx = run.begin().await?;
        let env = push::environment(&run.state, ctx.db()).await?;
        push::complain(&env);
        let now = ctx.now;
        let stuck: Vec<(String, String)> = sqlx::query_as(
            "SELECT n.id, n.kind FROM notices n WHERE NOT n.done AND n.expires_at > $1
             AND n.created_at <= $2 AND NOT EXISTS (SELECT 1 FROM jobs j
                WHERE j.kind IN ($3, $4) AND j.key = n.id AND j.state <> 'dead')
             ORDER BY n.created_at LIMIT 500",
        )
        .bind(now)
        .bind(now - SWEEP.as_millis() as i64)
        .bind(Deliver::KIND)
        .bind(Ring::KIND)
        .fetch_all(ctx.db())
        .await?;
        for (id, kind) in stuck {
            come_back(&mut ctx, &stored_id(id)?, parse_kind(&kind)?, now).await?;
        }
        ctx.commit().await?;
        // A device can get the wake as late as this, and then asks about it.
        let over = now - DAY_MS - push::KEEP_MS;
        while forget(
            &run.state,
            "DELETE FROM notices WHERE ctid = ANY(ARRAY(
                SELECT ctid FROM notices WHERE created_at <= $1 LIMIT $2))",
            over,
        )
        .await?
        {}
        while forget(
            &run.state,
            "DELETE FROM gone_notices WHERE ctid = ANY(ARRAY(
                SELECT ctid FROM gone_notices WHERE at < $1 LIMIT $2))",
            now - hush::KEEP_MS,
        )
        .await?
        {}
        let days = match env.get("DEVICE_RETENTION_DAYS") {
            Some(days) => days.parse().unwrap_or(OLD_DEVICE_DAYS),
            None => OLD_DEVICE_DAYS,
        };
        if days > 0 {
            let old = now.saturating_sub(days.saturating_mul(DAY_MS));
            while forget(
                &run.state,
                "DELETE FROM devices WHERE ctid = ANY(ARRAY(
                    SELECT ctid FROM devices WHERE seen_at < $1 LIMIT $2))",
                old,
            )
            .await?
            {}
        }
        Ok(())
    }
}

/// Deletes one batch. Returns whether there may be more.
async fn forget(state: &State, sql: &'static str, before: i64) -> Result<bool> {
    const BATCH: i64 = 500;
    let done = sqlx::query(sql)
        .bind(before)
        .bind(BATCH)
        .execute(state.pool())
        .await?;
    Ok(done.rows_affected() == BATCH as u64)
}
