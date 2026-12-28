//! The list "For you": what waits for someone beside the messages, so that it and what they
//! have seen are the same on all of their devices. Messages have marks of their own.
//!
//! An entry has only IDs. Whether someone may still see what it is about is asked each time
//! that it is read, so nothing has to be taken back when rights change.
use super::spread::{kind_name, parse_kind};
use crate::{
    Answer, Ctx, Error, Event, Handle, Job, Result, Run, Stream, View, access, board, connections,
    files, github, meetings, stored_id,
};
use aulora_api::{
    Id,
    notifications::{
        Deed, FOR_YOU_MS, ForYou, GetForYou, MAX_FOR_YOU, NoticeKind, SeeForYou, SeenForYou, Waits,
        WaitsChange,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

/// Something that waits for someone.
pub(crate) struct Entry<'a> {
    pub kind: NoticeKind,
    pub subject: &'a Id,
    pub channel: Option<&'a Id>,
    pub deed: Deed,
    /// It isn't put on their own list.
    pub by: Option<&'a Id>,
}

fn stream(user: &str) -> String {
    format!("{}:{user}", List::PREFIX)
}

fn deed_name(deed: Deed) -> Result<String> {
    match serde_json::to_value(deed)? {
        Value::String(name) => Ok(name),
        _ => Err(anyhow::anyhow!("a deed is a name").into()),
    }
}

macro_rules! add {
    ($same:literal) => {
        concat!(
            "INSERT INTO for_you AS f (id, user_id, kind, subject, channel_id, deed, actor, at)
             SELECT w.id, w.user_id, $3, $4, $5, $6, $7, $8
             FROM unnest($1::text[], $2::text[]) WITH ORDINALITY AS w(id, user_id, place)
             JOIN users u ON u.id = w.user_id AND u.disabled_at IS NULL ORDER BY w.place
             ON CONFLICT ",
            $same,
            " RETURNING f.id, f.user_id"
        )
    };
}
/// Something new about a thing takes the place of what there was.
const ADDED: &str = add!(
    "(user_id, kind, subject) DO UPDATE SET channel_id = excluded.channel_id,
        deed = excluded.deed, actor = excluded.actor, at = excluded.at, seen_at = NULL"
);
/// Whoever calls again and again in one place has one entry there. It counts the calls since
/// the person looked.
const CALLED: &str = add!(
    "(user_id, actor, channel_id) WHERE kind = 'missed_call' DO UPDATE SET
        subject = excluded.subject, at = excluded.at, seen_at = NULL,
        count = CASE WHEN f.subject = excluded.subject THEN f.count
            WHEN f.seen_at IS NULL THEN f.count + 1 ELSE 1 END"
);

/// Puts something on the list of these people, in the transaction in which it happened. It is
/// new again if it was there already. Name generously: who may not see it doesn't, and
/// a deleted account gets nothing.
pub(crate) async fn add(ctx: &mut Ctx, entry: &Entry<'_>, people: &[Id]) -> Result<()> {
    let mut users: Vec<&str> = people
        .iter()
        .filter(|user| entry.by != Some(*user))
        .map(Id::as_str)
        .collect();
    // Always in one order, so that two of these can't wait for each other.
    users.sort_unstable();
    users.dedup();
    if users.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = users.iter().map(|_| ctx.new_id().to_string()).collect();
    let (now, deed) = (ctx.now, deed_name(entry.deed)?);
    let added: Vec<(String, String)> = sqlx::query_as(if entry.kind == NoticeKind::MissedCall {
        CALLED
    } else {
        ADDED
    })
    .bind(ids)
    .bind(users)
    .bind(kind_name(entry.kind))
    .bind(entry.subject.as_str())
    .bind(entry.channel.map(Id::as_str))
    .bind(deed)
    .bind(entry.by.map(Id::as_str))
    .bind(now)
    .fetch_all(ctx.db())
    .await?;
    changed(ctx, added);
    Ok(())
}

/// These calls, meetings or cards are over or gone, for everyone.
pub(super) async fn forget(ctx: &mut Ctx, subjects: &[&str]) -> Result<()> {
    let gone: Vec<(String, String)> =
        sqlx::query_as("DELETE FROM for_you WHERE subject = ANY($1) RETURNING id, user_id")
            .bind(subjects)
            .fetch_all(ctx.db())
            .await?;
    changed(ctx, gone);
    Ok(())
}

fn changed(ctx: &mut Ctx, entries: Vec<(String, String)>) {
    for (id, user) in entries {
        ctx.emit(stream(&user), "entry", json!({"id": id}));
    }
}

/// Rights have changed, so the list may be another one now.
pub(super) async fn look_again(ctx: &mut Ctx, user: Option<&Id>) -> Result<()> {
    let users: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT user_id FROM for_you WHERE $1::text IS NULL OR user_id = $1",
    )
    .bind(user.map(Id::as_str))
    .fetch_all(ctx.db())
    .await?;
    for user in users {
        ctx.emit(stream(&user), "list", json!({}));
    }
    Ok(())
}

pub(super) async fn end_account(ctx: &mut Ctx, user: &Id) -> Result<()> {
    for sql in [
        "DELETE FROM for_you WHERE user_id = $1",
        // Nobody can call them back.
        "DELETE FROM for_you WHERE actor = $1 AND kind = 'missed_call'",
        "UPDATE for_you SET actor = NULL WHERE actor = $1",
    ] {
        sqlx::query(sql)
            .bind(user.as_str())
            .execute(ctx.db())
            .await?;
    }
    Ok(())
}

/// The columns in the order of [`load`]'s query.
type Row = (
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    i64,
    Option<i64>,
    i32,
);

/// The newest entries of the caller that they may see now, or those of them with these IDs.
async fn load(view: &mut View, wanted: Option<&[String]>) -> Result<Vec<Waits>> {
    let user = view.caller.user.clone();
    let rows = sqlx::query_as::<_, Row>(
        "SELECT id, kind, subject, channel_id, deed, actor, at, seen_at, count FROM for_you
         WHERE user_id = $1 AND ($2::text[] IS NULL OR id = ANY($2)) AND at > $3
         ORDER BY at DESC, id DESC LIMIT $4",
    )
    .bind(user.as_str())
    .bind(wanted)
    .bind(view.now - FOR_YOU_MS)
    .bind(MAX_FOR_YOU as i64)
    .fetch_all(view.db())
    .await?;
    let mut entries = Vec::with_capacity(rows.len());
    for (id, kind, subject, channel, deed, actor, at, seen_at, count) in rows {
        entries.push(Waits {
            id: stored_id(id)?,
            kind: parse_kind(&kind)?,
            subject: stored_id(subject)?,
            channel: channel.map(stored_id).transpose()?,
            deed: serde_json::from_value(Value::String(deed))?,
            by: actor.map(stored_id).transpose()?,
            at,
            seen: seen_at.is_some(),
            count: count.unsigned_abs(),
        });
    }
    let open = Open::of(view, &entries).await?;
    entries.retain(|entry| open.has(entry));
    Ok(entries)
}

/// What the caller may see of these entries, asked once for each kind.
struct Open {
    channels: HashSet<Id>,
    /// Of every other kind.
    subjects: HashMap<NoticeKind, HashSet<Id>>,
}

/// Someone who may see nothing of a kind has none of it. Only a real failure is one.
fn or_none(found: Result<HashSet<Id>>) -> Result<HashSet<Id>> {
    match found {
        Err(Error::Failure(_)) => Ok(HashSet::new()),
        found => found,
    }
}

impl Open {
    async fn of(view: &mut View, entries: &[Waits]) -> Result<Self> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let mut asked: HashMap<NoticeKind, Vec<Id>> = HashMap::new();
        for entry in entries {
            asked
                .entry(entry.kind)
                .or_default()
                .push(entry.subject.clone());
        }
        let channels = if entries.iter().any(|entry| entry.channel.is_some()) {
            let all = access::visible_channels(view.db(), &user, now).await?;
            all.into_iter().map(|(channel, _)| channel).collect()
        } else {
            HashSet::new()
        };
        let mut subjects = HashMap::new();
        for (kind, ids) in asked {
            let db = view.db();
            let found = match kind {
                NoticeKind::Card => or_none(board::cards_seen(db, &user, &ids, now).await)?,
                NoticeKind::Meeting => or_none(meetings::seen(&state, db, &user, &ids, now).await)?,
                // Done, or connected again, and then nothing waits any more.
                NoticeKind::Review => still(db, &user, ids, Kind::Review).await?,
                NoticeKind::Connection => still(db, &user, ids, Kind::Connection).await?,
                NoticeKind::File => files::told(db, &user, &ids, now).await?,
                NoticeKind::MissedCall => ids.into_iter().collect(),
                // These are never on the list.
                NoticeKind::Message | NoticeKind::Ring => HashSet::new(),
            };
            subjects.insert(kind, found);
        }
        Ok(Self { channels, subjects })
    }

    fn has(&self, entry: &Waits) -> bool {
        let channel = entry.channel.as_ref();
        let subjects = self.subjects.get(&entry.kind);
        channel.is_none_or(|channel| self.channels.contains(channel))
            && subjects.is_some_and(|subjects| subjects.contains(&entry.subject))
    }
}

enum Kind {
    Review,
    Connection,
}

/// Those that still wait. People have few of these at a time.
async fn still(db: &mut PgConnection, user: &Id, ids: Vec<Id>, kind: Kind) -> Result<HashSet<Id>> {
    let mut found = HashSet::new();
    for id in ids {
        let there = match kind {
            Kind::Review => github::still_waiting(db, user, &id).await?,
            Kind::Connection => connections::is_lost(db, user, &id).await?,
        };
        if there {
            found.insert(id);
        }
    }
    Ok(found)
}

async fn list(view: &mut View) -> Result<ForYou> {
    let entries = load(view, None).await?;
    Ok(ForYou { entries })
}

impl Answer for GetForYou {
    async fn run(self, view: &mut View) -> Result<ForYou> {
        let (user, now) = (view.caller.user.clone(), view.now);
        access::member(view.db(), &user, false, now).await?;
        list(view).await
    }
}

impl Handle for SeeForYou {
    /// The marks are the caller's own and tell nobody anything, so this needs no right.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        if self
            .entries
            .as_ref()
            .is_some_and(|all| all.len() > MAX_FOR_YOU)
        {
            return Err(Error::invalid("That's too many entries at once."));
        }
        let (user, now) = (ctx.user()?, ctx.now);
        let entries = self.entries.as_ref();
        let ids: Option<Vec<&str>> = entries.map(|all| all.iter().map(Id::as_str).collect());
        let seen = sqlx::query(
            "UPDATE for_you SET seen_at = $2 WHERE user_id = $1 AND seen_at IS NULL
             AND at <= $3 AND ($4::text[] IS NULL OR id = ANY($4))",
        )
        .bind(user.as_str())
        .bind(now)
        .bind(self.until)
        .bind(ids)
        .execute(ctx.db())
        .await?;
        if seen.rows_affected() > 0 {
            let seen = SeenForYou {
                entries: self.entries,
                until: self.until,
            };
            ctx.emit(stream(user.as_str()), "seen", serde_json::to_value(seen)?);
        }
        Ok(())
    }
}

/// `for_you:<user>`, for that person alone.
pub(super) struct List;

impl Stream for List {
    const PREFIX: &'static str = "for_you";

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        let (user, now) = (view.caller.user.clone(), view.now);
        if user.as_str() != key {
            return Err(Error::not_found());
        }
        access::member(view.db(), &user, false, now).await.map(drop)
    }

    async fn snapshot(view: &mut View, _: &str) -> Result<Value> {
        Ok(serde_json::to_value(list(view).await?)?)
    }

    /// Reads each entry once for the whole batch, as it is now. After a new list, nothing that
    /// came before it matters.
    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let whole = events.iter().rposition(|event| event.kind == "list");
        let from = whole.map_or(0, |at| at + 1);
        let mut data = vec![None; events.len()];
        if let Some(at) = whole {
            data[at] = Some(serde_json::to_value(list(view).await?)?);
        }
        let mut last: HashMap<Id, usize> = HashMap::new();
        for (at, event) in events.iter().enumerate().skip(from) {
            if event.kind == "seen" {
                data[at] = Some(event.data.clone());
            } else if let Some(id) = event.data["id"].as_str().and_then(Id::new) {
                last.insert(id, at);
            }
        }
        if last.is_empty() {
            return Ok(data);
        }
        let wanted: Vec<String> = last.keys().map(Id::to_string).collect();
        let found = load(view, Some(&wanted)).await?.into_iter();
        let mut found: HashMap<Id, Waits> = found.map(|entry| (entry.id.clone(), entry)).collect();
        for (id, at) in last {
            let entry = found.remove(&id);
            data[at] = Some(serde_json::to_value(WaitsChange { id, entry })?);
        }
        Ok(data)
    }
}

/// Keeps the newest entries of each person, and none that is too old. Nobody is told: a client
/// drops them by the same rule.
#[derive(Serialize, Deserialize)]
pub(super) struct Trim {}

impl Job for Trim {
    const KIND: &'static str = "notifications.trim";
    const EVERY: Option<Duration> = Some(Duration::from_secs(60 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        const BATCH: i64 = 500;
        let old = run.state.now() - FOR_YOU_MS;
        loop {
            let done = sqlx::query(
                "DELETE FROM for_you WHERE id = ANY(ARRAY(
                    SELECT id FROM for_you WHERE at <= $1 LIMIT $2))",
            )
            .bind(old)
            .bind(BATCH)
            .execute(run.state.pool())
            .await?;
            if done.rows_affected() < BATCH as u64 {
                break;
            }
        }
        sqlx::query(
            "DELETE FROM for_you WHERE id IN (SELECT extra.id
                FROM (SELECT user_id FROM for_you GROUP BY user_id HAVING count(*) > $1) many
                CROSS JOIN LATERAL (SELECT f.id FROM for_you f WHERE f.user_id = many.user_id
                    ORDER BY f.at DESC, f.id DESC OFFSET $1) extra)",
        )
        .bind(MAX_FOR_YOU as i64)
        .execute(run.state.pool())
        .await?;
        Ok(())
    }
}
