//! What each account sees of the calls around it.
use super::{
    CALLS,
    store::{self, Row},
    watch,
};
use crate::{
    Answer, Error, Event, Result, State, Stream, View,
    access::{self, Permission},
    stored_id,
};
use aulora_api::{
    Id,
    calls::{Call, CallChange, CallKind, Calls, GetCall, Participant, PutOut, PutOutBecause},
};
use aulora_crypto::{Context, scope};
use serde_json::Value;
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};

pub(super) fn guest_context(guest: &Id) -> Context {
    Context::new(scope::GUEST_PARTICIPANT).record(guest.as_str())
}

fn guest_name(state: &State, guest: &Id, sealed: &str) -> String {
    // One name that can't be opened must not hide the call.
    let name = state.keys().open_string(&guest_context(guest), sealed);
    name.unwrap_or_else(|_| "Guest".into())
}

/// Who can let someone into this call again. The viewer sees all of them there
/// already, or as whoever planned the meeting.
async fn in_charge(
    state: &State,
    db: &mut PgConnection,
    call: &Row,
    here: &[Participant],
    now: i64,
) -> Result<Vec<Id>> {
    let mut found = Vec::new();
    for person in here.iter().filter(|person| person.guest.is_none()) {
        let (user, connect) = (&person.user, Permission::Connect);
        let may = match access::allowed(db, user, connect, &call.scope(), now).await {
            Ok(member) => member.permissions.ends_calls(),
            Err(Error::Failure(_)) => continue,
            Err(e) => return Err(e),
        };
        if may || watch::hosted(state, db, call, user, now).await? {
            found.push(user.clone());
        }
    }
    for lead in watch::led_by(state, db, call, now).await? {
        if !found.contains(&lead) {
            found.push(lead);
        }
    }
    Ok(found)
}

/// The calls as this account sees them. Whether it may is for the caller to ask.
async fn show(
    state: &State,
    db: &mut PgConnection,
    rows: Vec<Row>,
    viewer: &Id,
    now: i64,
) -> Result<Vec<Call>> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&Id> = rows.iter().map(|row| &row.id).collect();
    let names: Vec<&str> = ids.iter().map(|id| id.as_str()).collect();
    let silenced: HashSet<(String, String)> = sqlx::query_as::<_, (String, String)>(
        "SELECT call_id, user_id FROM call_limits WHERE call_id = ANY($1) AND silenced",
    )
    .bind(names.clone())
    .fetch_all(&mut *db)
    .await?
    .into_iter()
    .collect();
    let put_out: Vec<(String, bool)> = sqlx::query_as(
        "SELECT call_id, removed FROM call_limits
         WHERE call_id = ANY($1) AND user_id = $2 AND (removed OR displaced)",
    )
    .bind(names)
    .bind(viewer.as_str())
    .fetch_all(&mut *db)
    .await?;
    let seats = store::seats(db, &ids).await?;
    let allowed = store::allowed(state.env());
    let shown_by_all = |call: &Id| {
        let here = seats.iter().filter(|seat| seat.call == *call);
        store::common(&allowed, here)
    };
    let mut codecs: HashMap<Id, _> = rows
        .iter()
        .map(|row| (row.id.clone(), shown_by_all(&row.id)))
        .collect();
    let mut participants: HashMap<Id, Vec<Participant>> = HashMap::new();
    for seat in seats {
        let own = seat.user == *viewer;
        let key = (seat.call.to_string(), seat.user.to_string());
        let guest = seat
            .guest_name
            .as_deref()
            .map(|name| guest_name(state, &seat.user, name));
        participants
            .entry(seat.call.clone())
            .or_default()
            .push(Participant {
                identity: seat.identity(),
                guest,
                user: seat.user,
                generation: seat.generation,
                joined_at: seat.joined_at,
                media: seat.media,
                silenced: silenced.contains(&key),
                client: own.then_some(seat.client),
                rights: own.then_some(seat.rights),
                share: seat.share.filter(|_| own),
            });
    }
    let mut ringing: HashMap<Id, Vec<Id>> = HashMap::new();
    for (call, user) in store::ringing(db, &ids).await? {
        ringing.entry(call).or_default().push(user);
    }
    let mut reasons: HashMap<Id, PutOut> = HashMap::new();
    for (call, removed) in put_out {
        let Some(row) = rows
            .iter()
            .find(|row| row.id.as_str() == call && !row.over())
        else {
            continue;
        };
        let here = participants.get(&row.id).map_or(&[][..], Vec::as_slice);
        // They have come back in the meantime.
        if here.iter().any(|person| person.user == *viewer) {
            continue;
        }
        let because = match removed {
            true => PutOutBecause::Removed,
            false => PutOutBecause::Meeting,
        };
        let ask = in_charge(state, db, row, here, now).await?;
        reasons.insert(row.id.clone(), PutOut { because, ask });
    }
    Ok(rows
        .into_iter()
        .map(|row| Call {
            unrung: row.unrung
                && row.initiator == *viewer
                && participants.get(&row.id).is_some_and(|all| all.len() == 1),
            put_out: reasons.remove(&row.id),
            codecs: codecs.remove(&row.id).unwrap_or_default(),
            participants: participants.remove(&row.id).unwrap_or_default(),
            ringing: ringing.remove(&row.id).unwrap_or_default(),
            id: row.id,
            channel: row.channel,
            kind: row.kind,
            status: row.status,
            initiator: row.initiator,
            version: row.version,
            room: row.room_generation,
            started_at: row.started_at,
            sharer: row.sharer,
            alone_deadline: row.alone.map(|(_, deadline)| deadline),
            alone_timeout_seconds: row.alone.map(|(since, deadline)| (deadline - since) / 1000),
            ended_because: row.ended.map(|(_, because)| because),
            transcript: row.transcript,
            report: row.asked.is_some(),
            server_now: now,
        })
        .collect())
}

/// One call for someone who has just entered it.
pub(super) async fn one(
    state: &State,
    db: &mut PgConnection,
    row: Row,
    viewer: &Id,
    now: i64,
) -> Result<Call> {
    let mut calls = show(state, db, vec![row], viewer, now).await?;
    calls.pop().ok_or_else(Error::not_found)
}

/// Keeps the calls that the viewer may know about: those in the channels and
/// conversations that they see, and meetings that would let them in or that
/// they are in.
async fn visible(view: &mut View, mut rows: Vec<Row>) -> Result<Vec<Row>> {
    if rows.is_empty() {
        return Ok(rows);
    }
    let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
    let db = view.db();
    let channels: HashSet<Id> = access::visible_channels(db, &user, now)
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let seat = store::seat_of(db, &user).await?.map(|seat| seat.call);
    let mut hidden = HashSet::new();
    for row in &rows {
        let shown = match &row.channel {
            Some(id) => channels.contains(id),
            None if seat.as_ref() == Some(&row.id) => true,
            None => match watch::admitted(&state, db, row, &user, now).await {
                Ok(()) => true,
                Err(Error::Failure(_)) => false,
                Err(e) => return Err(e),
            },
        };
        if !shown {
            hidden.insert(row.id.clone());
        }
    }
    rows.retain(|row| !hidden.contains(&row.id));
    Ok(rows)
}

async fn all(view: &mut View) -> Result<Value> {
    let rows = store::live(view.db()).await?;
    let rows = visible(view, rows).await?;
    let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
    let db = view.db();
    let settings = access::settings(db).await?;
    Ok(serde_json::to_value(Calls {
        available: store::available(&state, &settings, CallKind::Voice),
        calls: show(&state, db, rows, &user, now).await?,
    })?)
}

fn text<'a>(event: &'a Event, field: &str) -> Option<&'a str> {
    event.data[field].as_str()
}

pub(super) struct Feed;
impl Stream for Feed {
    const PREFIX: &'static str = CALLS;

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        if !key.is_empty() {
            return Err(Error::not_found());
        }
        access::browse(view).await
    }

    async fn snapshot(view: &mut View, _: &str) -> Result<Value> {
        all(view).await
    }

    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let user = view.caller.user.clone();
        // `calls` replaces everything before it, if it is for this account.
        let everything = events.iter().rposition(|event| {
            event.kind == "calls" && text(event, "user").is_none_or(|id| id == user.as_str())
        });
        // Each event is read from now, so only the last one for a call counts.
        let mut last: HashMap<&str, usize> = HashMap::new();
        for (at, event) in events.iter().enumerate() {
            if event.kind == "call"
                && everything.is_none_or(|everything| at > everything)
                && let Some(id) = text(event, "id")
            {
                last.insert(id, at);
            }
        }
        let wanted = last
            .keys()
            .map(|id| stored_id(id.to_string()))
            .collect::<Result<Vec<_>>>()?;
        let rows = store::named(view.db(), &wanted).await?;
        let rows = visible(view, rows).await?;
        let (state, now) = (view.state.clone(), view.now);
        let mut calls: HashMap<Id, Call> = show(&state, view.db(), rows, &user, now)
            .await?
            .into_iter()
            .map(|call| (call.id.clone(), call))
            .collect();
        let mut data = Vec::with_capacity(events.len());
        for (at, event) in events.iter().enumerate() {
            if everything == Some(at) {
                data.push(Some(all(view).await?));
                continue;
            }
            let id = text(event, "id").filter(|id| last.get(id) == Some(&at));
            data.push(match id {
                Some(id) => {
                    let id = stored_id(id.into())?;
                    // Gone and hidden look the same, and either way the client
                    // has to forget it.
                    let call = calls.remove(&id);
                    Some(serde_json::to_value(CallChange { id, call })?)
                }
                None => None,
            });
        }
        Ok(data)
    }
}

impl Answer for GetCall {
    async fn run(self, view: &mut View) -> Result<Call> {
        access::browse(view).await?;
        let rows = store::named(view.db(), &[self.call]).await?;
        let row = visible(view, rows).await?.pop();
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let row = row.ok_or_else(Error::not_found)?;
        one(&state, view.db(), row, &user, now).await
    }
}
