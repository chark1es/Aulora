//! Tells phones that a notice they show is over: it was read on another device, or taken back.
//! The app asks what is over, and takes those notices away. The push itself is silent and says
//! nothing, not even how many.
//!
//! It is never worth much, so it is bundled, never sent twice, and never sent to a phone that
//! wants to be quiet. A call that stopped ringing is the one that doesn't wait.
use super::{
    push::{Kind, Push},
    room::Place,
    spread::{self, parse_kind},
};
use crate::{
    Answer, Ctx, Error, Handle, Job, Result, Run, State, View, people::standings, stored_id,
};
use aulora_api::{
    Id,
    notifications::{DeviceQuiet, GoneNotice, Quiet, SeenNotices},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tokio::task::JoinSet;

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 24 * 60 * MINUTE_MS;
/// A phone that was off for longer looks at its notices itself when the app opens.
pub(super) const KEEP_MS: i64 = 7 * DAY_MS;
/// Whoever reads one message usually reads the next ones too.
const WAIT_MS: i64 = 10_000;
/// Between two silent pushes for one phone.
const APART_MS: i64 = 5 * MINUTE_MS;
/// Do Not Disturb has no end that the server knows.
const LOOK_AGAIN_MS: i64 = 30 * MINUTE_MS;
const AT_ONCE: usize = 25;
const ROUNDS: usize = 4;
const MOST: i64 = 200;

/// Ends a statement that begins with `gone`: the wakes that are over now, with their phone. It
/// writes them down, and says when the first phone has to hear of it. `$1` is now, `$2` is until
/// when it can wait, and the phone of the session `$3` knows by itself.
macro_rules! told {
    ($gone:literal) => {
        concat!(
            "WITH gone AS (",
            $gone,
            " RETURNING w.device_id, d.session_id, n.kind, n.subject),
             -- In one order, so that two of these don't wait for each other, and without a
             -- device that is just signing out.
             held AS MATERIALIZED (SELECT id FROM devices
                WHERE id IN (SELECT device_id FROM gone) ORDER BY id FOR NO KEY UPDATE),
             kept AS (INSERT INTO gone_notices (device_id, kind, subject, at)
                SELECT DISTINCT device_id, kind, subject, $1::bigint
                FROM gone JOIN held ON held.id = gone.device_id
                ON CONFLICT (device_id, kind, subject) DO UPDATE SET at = excluded.at),
             due AS (SELECT device_id, bool_or(kind = 'ring') AS ended FROM gone
                WHERE session_id IS DISTINCT FROM $3::text GROUP BY device_id),
             told AS (UPDATE devices d SET hush_ended = d.hush_ended OR due.ended,
                    hush_at = least(d.hush_at, CASE WHEN due.ended THEN $1::bigint
                        ELSE $2::bigint END)
                FROM due, held WHERE d.id = due.device_id AND held.id = d.id
                RETURNING d.hush_at)
             SELECT min(hush_at) FROM told"
        )
    };
}

async fn soon(ctx: &mut Ctx, at: Option<i64>) -> Result<()> {
    match at {
        Some(at) => ctx.enqueue(&Hush {}, Some(EVERYONE), at).await,
        None => Ok(()),
    }
}

/// These notices are taken back, for everyone or only for some. Call it before they are deleted.
pub(super) async fn withdrawn(
    ctx: &mut Ctx,
    subjects: &[&str],
    people: Option<&[&str]>,
) -> Result<()> {
    let now = ctx.now;
    // The job that delivers a notice also locks it before its wakes.
    sqlx::query("SELECT 1 FROM notices WHERE subject = ANY($1) ORDER BY id FOR UPDATE")
        .bind(subjects)
        .execute(ctx.db())
        .await?;
    let at: Option<i64> = sqlx::query_scalar(told!(
        "UPDATE wakes w SET over = true FROM notices n, devices d
         WHERE n.id = w.notice_id AND n.subject = ANY($4) AND w.state = 'sent' AND NOT w.over
         AND ($5::text[] IS NULL OR w.user_id = ANY($5))
         AND d.id = w.device_id AND d.user_id = w.user_id AND d.kind <> 'web'
         AND d.session_id IS NOT NULL"
    ))
    .bind(now)
    .bind(now + WAIT_MS)
    .bind(None::<&str>)
    .bind(subjects)
    .bind(people)
    .fetch_one(ctx.db())
    .await?;
    soon(ctx, at).await
}

/// The caller has read something. Cheap, because this happens all the time: what is over is
/// worked out later, and only if a phone of theirs shows anything.
pub(crate) async fn read(ctx: &mut Ctx) -> Result<()> {
    let (user, session) = {
        let caller = ctx.caller()?;
        (caller.user.clone(), caller.session.clone())
    };
    let shows: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM wakes w JOIN devices d ON d.id = w.device_id
            AND d.user_id = w.user_id
         WHERE w.user_id = $1 AND w.state = 'sent' AND NOT w.over AND d.kind <> 'web'
         AND d.session_id IS NOT NULL)",
    )
    .bind(user.as_str())
    .fetch_one(ctx.db())
    .await?;
    if !shows {
        return Ok(());
    }
    let (key, at) = (user.to_string(), ctx.now + WAIT_MS);
    ctx.enqueue(&Look { user, session }, Some(&key), at).await
}

/// Works out which notices of someone are over because they have read what they are about.
#[derive(Serialize, Deserialize)]
pub(super) struct Look {
    user: Id,
    /// Where they read it last. That device has taken its notices away already.
    session: Id,
}

impl Job for Look {
    const KIND: &'static str = "notifications.look";

    async fn run(self, run: &Run) -> Result<()> {
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        let at: Option<i64> = sqlx::query_scalar(told!(
            "UPDATE wakes w SET over = true FROM notices n, devices d, messages m
             WHERE w.user_id = $4 AND w.state = 'sent' AND NOT w.over AND n.id = w.notice_id
             AND n.kind = 'message' AND m.id = n.subject
             AND d.id = w.device_id AND d.user_id = w.user_id AND d.kind <> 'web'
             AND d.session_id IS NOT NULL
             AND CASE WHEN m.thread_id IS NULL
                THEN EXISTS (SELECT 1 FROM read_states r WHERE r.user_id = $4
                    AND r.channel_id = m.channel_id AND r.seq >= m.seq)
                ELSE EXISTS (SELECT 1 FROM thread_participants p WHERE p.user_id = $4
                    AND p.thread_id = m.thread_id AND p.seen_seq >= m.seq) END"
        ))
        .bind(now)
        // It has waited already.
        .bind(now)
        .bind(self.session.as_str())
        .bind(self.user.as_str())
        .fetch_one(ctx.db())
        .await?;
        soon(&mut ctx, at).await?;
        ctx.commit().await
    }
}

/// There is one of these for all phones, so that nothing is counted twice.
const EVERYONE: &str = "all";

#[derive(Serialize, Deserialize)]
pub(super) struct Hush {}

struct Phone {
    kind: Kind,
    address: String,
    /// A call stopped ringing.
    ended: bool,
    place: Place,
}

type Due = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<Value>,
    Option<i64>,
    bool,
);

impl Job for Hush {
    const KIND: &'static str = "notifications.hush";
    const LANE: crate::Lane = crate::Lane::Push;

    async fn run(self, run: &Run) -> Result<()> {
        for _ in 0..ROUNDS {
            let most = run.state.room().wait(false).await.min(AT_ONCE);
            let (found, phones, push) = claim(run, most).await?;
            send(run, phones, push).await;
            if found < most {
                break;
            }
        }
        let mut ctx = run.begin().await?;
        let next = sqlx::query_scalar("SELECT min(hush_at) FROM devices WHERE hush_at IS NOT NULL")
            .fetch_one(ctx.db())
            .await?;
        soon(&mut ctx, next).await?;
        ctx.commit().await
    }
}

/// Takes the phones that are due. Those that don't want to hear of it now get another time.
async fn claim(run: &Run, most: usize) -> Result<(usize, Vec<Phone>, Arc<Push>)> {
    let mut ctx = run.begin().await?;
    let now = ctx.now;
    let push = Arc::new(Push::load(&run.state, ctx.db()).await?);
    let off: Option<i64> = sqlx::query_scalar("SELECT off_until FROM silent_relay")
        .fetch_optional(ctx.db())
        .await?;
    let off = off.filter(|until| *until > now);
    let due = sqlx::query_as::<_, Due>(
        "SELECT id, user_id, kind, address, quiet, hushed_at, hush_ended FROM devices
         WHERE hush_at <= $1 ORDER BY hush_at, id LIMIT $2 FOR NO KEY UPDATE SKIP LOCKED",
    )
    .bind(now)
    .bind(most as i64)
    .fetch_all(ctx.db())
    .await?;
    let users: Vec<String> = due.iter().map(|(_, user, ..)| user.clone()).collect();
    let standings = standings(ctx.db(), &users, now).await?;
    let found = due.len();
    let mut phones = Vec::new();
    for (device, user, kind, sealed, quiet, hushed, ended) in due {
        // Whoever has too many under way misses this one, as if the push had been lost.
        let place = run.state.room().take(false, &user);
        let standing = standings.get(&stored_id(user)?).copied();
        // One that this version can't read is no reason to be loud.
        let quiet = quiet.map(serde_json::from_value::<Quiet>).transpose();
        let quiet = quiet.map_or(Some(now + LOOK_AGAIN_MS), |quiet| quiet?.over(now));
        let busy = standing.is_some_and(|own| own.dnd);
        let recent = hushed.map(|at| at + APART_MS).filter(|_| !ended);
        // Those have no relay that could be too old.
        let off = off.filter(|_| kind.as_deref() != Some(Kind::UnifiedPush.name()));
        let later = [quiet, busy.then_some(now + LOOK_AGAIN_MS), recent, off];
        let later = later.into_iter().flatten().filter(|at| *at > now).max();
        let goes = kind.zip(sealed).filter(|_| later.is_none());
        let goes = goes.and_then(|(kind, sealed)| {
            let kind = Kind::parse(&kind).filter(|kind| push.reaches(*kind))?;
            Some((kind, spread::address(&run.state, &device, &sealed)?))
        });
        sqlx::query(
            "UPDATE devices SET hush_at = $2, hush_ended = false,
                hushed_at = CASE WHEN $3 THEN $4 ELSE hushed_at END
             WHERE id = $1",
        )
        .bind(&device)
        .bind(later)
        .bind(goes.is_some())
        .bind(now)
        .execute(ctx.db())
        .await?;
        if let Some(((kind, address), place)) = goes.zip(place) {
            phones.push(Phone {
                kind,
                address,
                ended,
                place,
            });
        }
    }
    ctx.commit().await?;
    Ok((found, phones, push))
}

/// Holds no transaction, because the other side may take its time. Nobody sends one again.
async fn send(run: &Run, phones: Vec<Phone>, push: Arc<Push>) {
    let mut sending = JoinSet::new();
    for phone in phones {
        let (state, push) = (run.state.clone(), push.clone());
        sending.spawn(async move {
            let is_known = push
                .hush(&state, phone.kind, &phone.address, phone.ended)
                .await;
            drop(phone.place);
            if !is_known && let Err(e) = turn_off(&state).await {
                drop(e.into_failure());
            }
        });
    }
    spread::soon(sending).await;
}

/// The relay is too old for these. It gets the next one tomorrow.
async fn turn_off(state: &State) -> Result<()> {
    let now = state.now();
    let changed = sqlx::query(
        "INSERT INTO silent_relay AS s (off_until) VALUES ($1)
         ON CONFLICT (id) DO UPDATE SET off_until = excluded.off_until WHERE s.off_until <= $2",
    )
    .bind(now + DAY_MS)
    .bind(now)
    .execute(state.pool())
    .await?;
    // Said once, and not for each phone.
    if changed.rows_affected() > 0 {
        eprintln!("the push relay doesn't know silent pushes. An update of it helps");
    }
    Ok(())
}

impl Handle for DeviceQuiet {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        if self.quiet.as_ref().is_some_and(|quiet| !quiet.is_valid()) {
            return Err(Error::invalid("Those aren't hours of a day."));
        }
        let session = ctx.caller()?.session.clone();
        let quiet = self.quiet.map(serde_json::to_value).transpose()?;
        let done = sqlx::query("UPDATE devices SET quiet = $2 WHERE session_id = $1")
            .bind(session.as_str())
            .bind(quiet)
            .execute(ctx.db())
            .await?;
        match done.rows_affected() {
            0 => Err(Error::not_found()),
            _ => Ok(()),
        }
    }
}

impl Answer for SeenNotices {
    async fn run(self, view: &mut View) -> Result<Vec<GoneNotice>> {
        let session = view.caller.session.clone();
        sqlx::query_as::<_, (String, String)>(
            "SELECT g.kind, g.subject FROM gone_notices g JOIN devices d ON d.id = g.device_id
             WHERE d.session_id = $1 ORDER BY g.at DESC, g.subject LIMIT $2",
        )
        .bind(session.as_str())
        .bind(MOST)
        .fetch_all(view.db())
        .await?
        .into_iter()
        .map(|(kind, subject)| {
            Ok(GoneNotice {
                kind: parse_kind(&kind)?,
                subject: stored_id(subject)?,
            })
        })
        .collect()
    }
}
