//! From a notice to the devices that it wakes. One leased job does it in small
//! steps: it writes down the next page of devices, wakes the ones that are due,
//! and goes to the back of the queue, so that a call to everyone in a large
//! workspace doesn't hold up anybody else's message.
use super::{
    for_you, hush,
    push::{self, Kind, Outcome, Push, Wake},
    wakes::{self, Candidate, Reached, Reason},
};
use crate::{Ctx, Job, Result, Run, State, stored_id};
use aulora_api::{Id, notifications::NoticeKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::task::JoinSet;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long a call rings in 1.x and 2.0.
const RING_MS: i64 = 60_000;
/// People whose devices are written down in one transaction.
const PAGE: i64 = 100;
/// Requests at the same time, and the most that a crash can lose.
const AT_ONCE: i64 = 25;
/// Batches of requests before other jobs get their turn.
const ROUNDS: usize = 4;
const MAX_ATTEMPTS: i32 = 12;
/// After so many wakes in a row without an answer, a browser's address gets none for a while.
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
/// cheap. Without any push settings it does nothing.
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
    let job = Deliver { notice: id.clone() };
    ctx.enqueue(&job, Some(id.as_str()), now).await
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
    Option<String>,
    bool,
);

/// Locks a notice. `None` if it was taken back or has ended.
async fn open(db: &mut PgConnection, notice: &Id, now: i64) -> Result<Option<Stored>> {
    let row = sqlx::query_as::<_, Row>(
        "SELECT kind, subject, channel_id, sender, audience, withdrawn, expires_at, reached, spread
         FROM notices WHERE id = $1 AND NOT done AND expires_at > $2 FOR UPDATE",
    )
    .bind(notice.as_str())
    .bind(now)
    .fetch_optional(db)
    .await?;
    row.map(
        |(kind, subject, channel, sender, audience, withdrawn, expires_at, reached, spread)| {
            Ok(Stored {
                kind: parse_kind(&kind)?,
                subject: stored_id(subject)?,
                channel: channel.map(stored_id).transpose()?,
                sender,
                audience: serde_json::from_value(audience)?,
                withdrawn,
                expires_at,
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
        write_page(run, &self.notice).await?;
        for _ in 0..ROUNDS {
            let batch = claim(run, &self.notice).await?;
            if batch.found == 0 {
                break;
            }
            send(run, batch).await?;
        }
        self.go_on(run).await
    }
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
    device: String,
    attempts: i32,
    /// How often in a row the address didn't answer before this.
    unanswered: i32,
    wake: Wake,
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
);

/// Takes the wakes that are due, and decides for each person at this moment
/// whether they may see it and want to hear of it.
async fn claim(run: &Run, id: &Id) -> Result<Batch> {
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
        "SELECT w.device_id, d.user_id, d.kind, d.address, w.reason, w.place, w.attempts,
            d.unanswered, d.silent_until
         FROM wakes w JOIN devices d ON d.id = w.device_id AND d.user_id = w.user_id
         WHERE w.notice_id = $1 AND w.state = 'waiting' AND w.next_at <= $2
         ORDER BY w.next_at, w.device_id LIMIT $3 FOR UPDATE OF w",
    )
    .bind(id.as_str())
    .bind(now)
    .bind(AT_ONCE)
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
    let (mut sent, mut dropped, mut wakes) = (Vec::new(), Vec::new(), Vec::new());
    for (device, user, kind, sealed, _, _, attempts, unanswered, silent_until) in due {
        let kind = Kind::parse(&kind).filter(|kind| push.reaches(*kind));
        let address = kind
            .filter(|_| wanted.contains(&user) && silent_until <= now)
            .and_then(|kind| Some((kind, address(&run.state, &device, &sealed)?)));
        let Some((kind, address)) = address else {
            dropped.push(device);
            continue;
        };
        sent.push(device.clone());
        wakes.push(Claimed {
            device,
            attempts: attempts + 1,
            unanswered,
            wake: Wake {
                notice: id.clone(),
                about: notice.kind,
                kind,
                address,
                expires_at: notice.expires_at,
            },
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
    ctx.commit().await?;
    Ok(Batch { found, wakes, push })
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

/// Holds no transaction, because the other side may take its time.
async fn send(run: &Run, batch: Batch) -> Result<()> {
    let mut sending = JoinSet::new();
    for claimed in batch.wakes {
        let (state, push) = (run.state.clone(), batch.push.clone());
        sending.spawn(async move {
            let outcome = push.send(&state, &claimed.wake).await;
            (claimed, outcome)
        });
    }
    let mut refused = 0;
    let mut problem = None;
    while let Some(done) = sending.join_next().await {
        let Ok((claimed, outcome)) = done else {
            continue;
        };
        refused += usize::from(outcome == Outcome::GivenUp);
        // The others have been sent too, so their results still count.
        if let Err(e) = record(&run.state, &claimed, outcome).await {
            problem = Some(e);
        }
    }
    if refused > 0 {
        eprintln!("{refused} wakes were refused. Check the push settings");
    }
    problem.map_or(Ok(()), Err)
}

fn pause(attempts: i32) -> i64 {
    let base = (FIRST_PAUSE_MS << (attempts - 1).clamp(0, 20)).min(LONGEST_PAUSE_MS);
    base + rand::random_range(0..=base / 2)
}

async fn record(state: &State, claimed: &Claimed, outcome: Outcome) -> Result<()> {
    let (notice, device) = (claimed.wake.notice.as_str(), claimed.device.as_str());
    match outcome {
        Outcome::Done if claimed.unanswered > 0 => {
            sqlx::query("UPDATE devices SET unanswered = 0, silent_until = 0 WHERE id = $1")
                .bind(device)
                .execute(state.pool())
                .await?;
        }
        Outcome::Done => {}
        // Each try costs everybody else's wakes some seconds, so such an address is left
        // alone for a while. It isn't forgotten, because its service can have trouble.
        Outcome::Unsure => {
            sqlx::query(
                "UPDATE devices SET unanswered = unanswered + 1,
                    silent_until = CASE WHEN unanswered + 1 >= $2 THEN $3 ELSE silent_until END
                 WHERE id = $1",
            )
            .bind(device)
            .bind(UNANSWERED)
            .bind(state.now() + LEFT_ALONE_MS)
            .execute(state.pool())
            .await?;
        }
        Outcome::Later if claimed.attempts < MAX_ATTEMPTS => {
            sqlx::query(
                "UPDATE wakes SET state = 'waiting', over = false, next_at = $4
                 WHERE notice_id = $1 AND device_id = $2 AND state = 'sent' AND attempts = $3",
            )
            .bind(notice)
            .bind(device)
            .bind(claimed.attempts)
            .bind(state.now() + pause(claimed.attempts))
            .execute(state.pool())
            .await?;
        }
        Outcome::Later | Outcome::GivenUp => {
            sqlx::query(
                "UPDATE wakes SET state = 'dropped' WHERE notice_id = $1 AND device_id = $2",
            )
            .bind(notice)
            .bind(device)
            .execute(state.pool())
            .await?;
        }
        Outcome::Gone => {
            // Not if the device has registered another address since.
            let sealed = sqlx::query_scalar::<_, Option<String>>(
                "SELECT address FROM devices WHERE id = $1",
            )
            .bind(device)
            .fetch_optional(state.pool())
            .await?
            .flatten();
            let Some(sealed) = sealed else {
                return Ok(());
            };
            if address(state, device, &sealed).as_ref() == Some(&claimed.wake.address) {
                sqlx::query("DELETE FROM devices WHERE id = $1 AND address = $2")
                    .bind(device)
                    .bind(sealed)
                    .execute(state.pool())
                    .await?;
            }
        }
    }
    Ok(())
}

impl Deliver {
    /// Comes back for the next page or the next try, or ends the notice.
    async fn go_on(self, run: &Run) -> Result<()> {
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        // Nothing is left to wake for a device that signed out meanwhile.
        sqlx::query(
            "DELETE FROM wakes w WHERE w.notice_id = $1 AND w.state = 'waiting'
             AND NOT EXISTS (SELECT 1 FROM devices d WHERE d.id = w.device_id)",
        )
        .bind(self.notice.as_str())
        .execute(ctx.db())
        .await?;
        let next = match open(ctx.db(), &self.notice, now).await? {
            None => None,
            Some(notice) if !notice.spread => Some(now),
            Some(_) => {
                sqlx::query_scalar::<_, Option<i64>>(
                    "SELECT min(next_at) FROM wakes WHERE notice_id = $1 AND state = 'waiting'",
                )
                .bind(self.notice.as_str())
                .fetch_one(ctx.db())
                .await?
            }
        };
        match next {
            Some(at) => {
                ctx.enqueue(&self, Some(self.notice.as_str()), at.max(now))
                    .await?;
            }
            None => {
                // What was sent stays, for the client that asks about it.
                for sql in [
                    "UPDATE notices SET done = true WHERE id = $1",
                    "DELETE FROM wakes WHERE notice_id = $1 AND state <> 'sent'",
                ] {
                    sqlx::query(sql)
                        .bind(self.notice.as_str())
                        .execute(ctx.db())
                        .await?;
                }
            }
        }
        ctx.commit().await
    }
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
        let stuck: Vec<String> = sqlx::query_scalar(
            "SELECT n.id FROM notices n WHERE NOT n.done AND n.expires_at > $1
             AND n.created_at <= $2 AND NOT EXISTS (SELECT 1 FROM jobs j
                WHERE j.kind = $3 AND j.key = n.id AND j.state <> 'dead')
             ORDER BY n.created_at LIMIT 500",
        )
        .bind(now)
        .bind(now - SWEEP.as_millis() as i64)
        .bind(Deliver::KIND)
        .fetch_all(ctx.db())
        .await?;
        for id in stuck {
            let notice = stored_id(id)?;
            let job = Deliver {
                notice: notice.clone(),
            };
            ctx.enqueue(&job, Some(notice.as_str()), now).await?;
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
