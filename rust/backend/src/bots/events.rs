//! What bots may ask about: messages and reactions of the last hour.
//!
//! A message writes its events without a place, because a place would make every
//! sender in the workspace wait for the one before. Whoever asks next gives out
//! the places in one short transaction. So a place is only ever seen after all
//! smaller ones, and no event can slip in behind a cursor.
use super::{answer, store};
use crate::{
    Caller, Ctx, Error, Happening, MessageHook, Result, Run, State, View,
    access::readable_channels, chat::messages_for, http::Body, stored_id,
};
use aulora_api::{
    Code, Id,
    bots::{Ask, BotEvent, EVENTS_MS, Events, Happened},
    chat::Message,
};
use aulora_crypto::{Context, scope};
use axum::{extract::State as Shared, http::StatusCode, response::Response};
use std::collections::HashMap;

/// Of the answer. Raise it if an old bot would read a new answer wrongly.
const VERSION: u32 = 1;
const PAGE: i64 = 100;
const MAX_PAGE: i64 = 200;
const STEP: i64 = 5_000;

fn emoji_context(message: &str) -> Context {
    Context::new(scope::REACTION).record(message)
}

/// Writes down what happens to messages, while there is a bot that could ask.
pub(super) struct Watch;
impl MessageHook for Watch {
    async fn on(ctx: &mut Ctx, what: &Happening<'_>) -> Result<()> {
        let listening: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM bots b JOIN users u ON u.id = b.user_id
             WHERE b.deleted_at IS NULL AND u.disabled_at IS NULL)",
        )
        .fetch_one(ctx.db())
        .await?;
        if !listening {
            return Ok(());
        }
        let now = ctx.now;
        let (kind, messages) = match what {
            // Bots never heard of the lines that the server writes itself.
            Happening::Posted(message) if message.system.is_some() => return Ok(()),
            Happening::Posted(message) => ("posted", vec![message.id.as_str()]),
            Happening::Edited { message, .. } => ("edited", vec![message.as_str()]),
            Happening::Deleted { messages, .. } => {
                ("deleted", messages.iter().map(Id::as_str).collect())
            }
            Happening::Reacted {
                channel,
                message,
                user,
                emoji,
                added,
            } => {
                let context = emoji_context(message.as_str());
                let sealed = ctx.state.keys().seal_string(&context, emoji);
                sqlx::query(
                    "INSERT INTO bot_events (kind, channel_id, message_id, user_id, emoji, at)
                     VALUES ($1, $2, $3, $4, $5, $6)",
                )
                .bind(if *added { "added" } else { "removed" })
                .bind(channel.as_str())
                .bind(message.as_str())
                .bind(user.as_str())
                .bind(sealed.map_err(anyhow::Error::from)?)
                .bind(now)
                .execute(ctx.db())
                .await?;
                return Ok(());
            }
        };
        // When a whole channel goes, its messages are gone here already, and
        // nobody could read about them.
        let messages: Vec<String> = messages.into_iter().map(str::to_owned).collect();
        sqlx::query(
            "INSERT INTO bot_events (kind, channel_id, message_id, user_id, at)
             SELECT $1, channel_id, id, author_id, $3 FROM messages WHERE id = ANY($2)",
        )
        .bind(kind)
        .bind(messages)
        .bind(now)
        .execute(ctx.db())
        .await?;
        Ok(())
    }
}

/// Gives a place to every event that has none, in the order in which they were
/// written.
async fn give_places(state: &State) -> Result<()> {
    loop {
        let waiting: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM bot_events WHERE seq IS NULL)")
                .fetch_one(state.pool())
                .await?;
        if !waiting {
            return Ok(());
        }
        let mut tx = state.pool().begin().await?;
        // One at a time. The next statement sees what the last one did.
        let last: i64 = sqlx::query_scalar("SELECT last FROM bot_event_places FOR UPDATE")
            .fetch_one(&mut *tx)
            .await?;
        let given = sqlx::query(
            "UPDATE bot_events e SET seq = $1 + w.place FROM (
                SELECT n, row_number() OVER (ORDER BY n) AS place FROM bot_events
                WHERE seq IS NULL ORDER BY n LIMIT $2
             ) w WHERE e.n = w.n",
        )
        .bind(last)
        .bind(STEP)
        .execute(&mut *tx)
        .await?
        .rows_affected() as i64;
        sqlx::query("UPDATE bot_event_places SET last = last + $1")
            .bind(given)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if given < STEP {
            return Ok(());
        }
    }
}

type Row = (i64, String, String, String, String, Option<String>, i64);

/// The next events that this bot may know about at this moment.
pub(crate) async fn poll(state: &State, caller: &Caller, wanted: Ask) -> Result<Events> {
    give_places(state).await?;
    let mut view = View::open(state, caller).await?;
    let (user, now) = (caller.user.clone(), view.now);
    if store::by_user(view.db(), &user).await?.is_none() {
        return Err(Error::new(Code::Denied, "Only a bot can ask for this."));
    }
    let (last, pruned): (i64, i64) = sqlx::query_as("SELECT last, pruned FROM bot_event_places")
        .fetch_one(view.db())
        .await?;
    let nothing = |cursor, missed| Events {
        version: VERSION,
        events: Vec::new(),
        cursor,
        missed,
    };
    let Some(cursor) = wanted.cursor else {
        return Ok(nothing(last, false));
    };
    // One from the future belongs to a database that was replaced by a backup.
    let missed = cursor < pruned || cursor > last;
    // Not from `pruned`: a transaction that began earlier can write its event later, so a
    // younger event may have a place before one that is gone.
    let from = cursor.min(last);
    if from == last {
        return Ok(nothing(last, missed));
    }
    let limit = wanted.limit.map_or(PAGE, i64::from).clamp(1, MAX_PAGE);
    let readable = readable_channels(view.db(), &user, now).await?;
    let readable: Vec<String> = readable.into_iter().map(String::from).collect();
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT seq, kind, channel_id, message_id, user_id, emoji, at FROM bot_events
         WHERE seq > $1 AND channel_id = ANY($2) ORDER BY seq LIMIT $3",
    )
    .bind(from)
    .bind(readable)
    .bind(limit)
    .fetch_all(view.db())
    .await?;
    let cursor = match rows.last() {
        Some(row) if rows.len() as i64 == limit => row.0,
        _ => last,
    };
    // Read now, and not when it happened: a message that was deleted since has
    // no text any more.
    let mut ids: Vec<String> = rows.iter().map(|row| row.3.clone()).collect();
    ids.sort();
    ids.dedup();
    let messages: HashMap<Id, Message> = messages_for(state, view.db(), &user, &ids)
        .await?
        .into_iter()
        .map(|message| (message.id.clone(), message))
        .collect();
    let mut events = Vec::with_capacity(rows.len());
    for (seq, kind, channel, message, by, emoji, at) in rows {
        let (message, by) = (stored_id(message)?, stored_id(by)?);
        let own = by == user;
        let Some(found) = messages.get(&message) else {
            continue;
        };
        let what = match (kind.as_str(), emoji) {
            ("posted", _) => Happened::Posted {
                message: found.clone(),
            },
            ("edited", _) => Happened::Edited {
                message: found.clone(),
            },
            ("deleted", _) => Happened::Deleted {
                message: found.clone(),
            },
            (kind, Some(sealed)) => {
                let context = emoji_context(message.as_str());
                let Ok(emoji) = state.keys().open_string(&context, &sealed) else {
                    continue;
                };
                Happened::Reacted {
                    message,
                    user: by,
                    emoji,
                    added: kind == "added",
                }
            }
            _ => continue,
        };
        events.push(BotEvent {
            seq,
            at,
            channel: stored_id(channel)?,
            own,
            what,
        });
    }
    Ok(Events {
        version: VERSION,
        events,
        cursor,
        missed,
    })
}

/// `POST /v2/bots/events`
pub(super) async fn ask(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wanted): Body<Ask>,
) -> Result<Response> {
    let events = poll(&state, &caller, wanted).await?;
    Ok(answer(StatusCode::OK, serde_json::to_value(events)?))
}

/// Forgets what is older than an hour, and remembers up to where, so that a bot
/// with an older cursor learns that it missed something.
pub(super) async fn prune(run: &Run) -> Result<()> {
    give_places(&run.state).await?;
    let before = run.state.now() - EVENTS_MS;
    loop {
        let gone: i64 = sqlx::query_scalar(
            "WITH gone AS (DELETE FROM bot_events WHERE n = ANY(ARRAY(
                SELECT n FROM bot_events WHERE at < $1 AND seq IS NOT NULL ORDER BY at LIMIT $2))
                RETURNING seq),
             told AS (UPDATE bot_event_places
                SET pruned = greatest(pruned, (SELECT max(seq) FROM gone)))
             SELECT count(*) FROM gone",
        )
        .bind(before)
        .bind(STEP)
        .fetch_one(run.state.pool())
        .await?;
        if gone < STEP {
            return Ok(());
        }
    }
}
