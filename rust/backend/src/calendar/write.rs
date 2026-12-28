//! Changes to single events. Each can be sent again without doing it twice:
//! a new event has an ID that Aulora chose, and a change or removal names the
//! version that the person saw.
use super::{
    own, sync,
    view::editable,
    wire::{Entry, Stored, body, entry},
};
use crate::{
    Answer, Ctx, Error, Handle, Job, Request, Result, Run, State, View, access,
    connections::{Access, GOOGLE_API, Trouble, allows, open, personal, seal},
    limit, stored_id,
};
use aulora_api::{
    Id,
    calendar::{Create, Delete, Draft, GetWrite, Role, Update, When, Write, Written},
    connections::Service,
};
use axum::http::Method;
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(super) const DRAFT: &str = "calendar.draft";
const MAX_TITLE: usize = 1024;
const MAX_TEXT: usize = 8192;

/// Refuses what Google would refuse, while the person can still correct it.
pub(super) fn check(draft: &Draft) -> Result<()> {
    let long = |text: &str, max: usize| text.chars().count() > max;
    if long(&draft.title, MAX_TITLE)
        || long(&draft.location, MAX_TITLE)
        || long(&draft.description, MAX_TEXT)
    {
        return Err(Error::invalid(
            "The title, place or description is too long.",
        ));
    }
    let good = match (&draft.start, &draft.end) {
        (When::Day { date: start }, When::Day { date: end }) => {
            // Written exactly as Google wants it.
            let day = |text: &str| {
                let date: Date = text.parse().ok()?;
                (date.to_string() == text).then_some(date)
            };
            matches!((day(start), day(end)), (Some(start), Some(end)) if start < end)
        }
        (
            When::Time { at: start, zone },
            When::Time {
                at: end,
                zone: other,
            },
        ) => {
            let moment = |at: i64| Timestamp::from_millisecond(at).is_ok();
            let known = |name: &str| TimeZone::get(name).is_ok();
            start < end && moment(*start) && moment(*end) && known(zone) && known(other)
        }
        _ => false,
    };
    if good {
        Ok(())
    } else {
        Err(Error::invalid(
            "The event needs a start and a later end, both as days or both as times.",
        ))
    }
}

struct Wish<'a> {
    calendar: &'a Id,
    event: String,
    kind: &'static str,
    version: Option<&'a str>,
    draft: Option<&'a Draft>,
    notify: bool,
}

/// Checks what every change needs, and gives the calendar's role.
async fn may_write(ctx: &mut Ctx, calendar: &Id) -> Result<super::Own> {
    let (user, now) = (ctx.user()?, ctx.now);
    access::participant(ctx.db(), &user, now).await?;
    let own = own(ctx, calendar).await?;
    if allows(Service::GoogleCalendar, &own.scopes) != Access::Write {
        return Err(Trouble::NeedsAccess.into());
    }
    limit::take(ctx.db(), now, &format!("calendar-write:{user}"), 30, 30).await?;
    Ok(own)
}

async fn queue(ctx: &mut Ctx, wish: Wish<'_>) -> Result<Write> {
    let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
    let id = ctx.new_id();
    let draft = match wish.draft {
        Some(draft) => Some(seal(&state, DRAFT, id.as_str(), draft)?),
        None => None,
    };
    sqlx::query(
        "INSERT INTO calendar_writes (id, user_id, calendar_id, event_id, kind, version, draft,
            notify, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id.as_str())
    .bind(user.as_str())
    .bind(wish.calendar.as_str())
    .bind(&wish.event)
    .bind(wish.kind)
    .bind(wish.version)
    .bind(draft)
    .bind(wish.notify)
    .bind(now)
    .execute(ctx.db())
    .await?;
    ctx.enqueue(&Deliver { id: id.clone() }, Some(id.as_str()), now)
        .await?;
    Ok(Write {
        id,
        event: wish.event,
    })
}

/// Sends what waited while the addon was off. Its week starts now. If a job for one
/// is just ending, it runs once more.
pub(super) async fn again(ctx: &mut Ctx) -> Result<()> {
    let now = ctx.now;
    let ids: Vec<String> = sqlx::query_scalar(
        "UPDATE calendar_writes SET created_at = $1 WHERE state = 'sending' RETURNING id",
    )
    .bind(now)
    .fetch_all(ctx.db())
    .await?;
    for id in ids {
        let job = Deliver {
            id: stored_id(id.clone())?,
        };
        ctx.enqueue(&job, Some(&id), now).await?;
    }
    Ok(())
}

impl Handle for Create {
    async fn run(self, ctx: &mut Ctx) -> Result<Write> {
        let own = may_write(ctx, &self.calendar).await?;
        check(&self.draft)?;
        if !matches!(own.role, Role::Owner | Role::Writer) {
            return Err(Error::denied());
        }
        // Google takes digits and the letters up to `v`. Ours are hexadecimal.
        let event = ctx.new_id().to_string();
        let wish = Wish {
            calendar: &self.calendar,
            event,
            kind: "create",
            version: None,
            draft: Some(&self.draft),
            notify: false,
        };
        queue(ctx, wish).await
    }
}

/// The event has to be one that this person may change, as they saw it.
async fn current(ctx: &mut Ctx, calendar: &Id, event: &str, version: &str) -> Result<()> {
    let own = may_write(ctx, calendar).await?;
    let state = ctx.state.clone();
    let row = sqlx::query_as::<_, (Option<String>, String, String)>(
        "SELECT series_id, version, details FROM calendar_events
         WHERE calendar_id = $1 AND external_id = $2 AND NOT cancelled",
    )
    .bind(calendar.as_str())
    .bind(event)
    .fetch_optional(ctx.db())
    .await?;
    let (series, now, details) = row.ok_or_else(Error::not_found)?;
    let stored = sync::opened(&state, calendar.as_str(), event, &details)?;
    if !editable(own.role, &stored, series.as_deref()) {
        return Err(Error::denied());
    }
    if stored.meeting.is_some() {
        return Err(Error::invalid(
            "This is a copy of an Aulora meeting. Change the meeting instead.",
        ));
    }
    if now != version {
        return Err(Error::conflict(
            "The event has changed meanwhile. Look at it again.",
        ));
    }
    Ok(())
}

impl Handle for Update {
    async fn run(self, ctx: &mut Ctx) -> Result<Write> {
        check(&self.draft)?;
        current(ctx, &self.calendar, &self.event, &self.version).await?;
        let wish = Wish {
            calendar: &self.calendar,
            event: self.event.clone(),
            kind: "update",
            version: Some(&self.version),
            draft: Some(&self.draft),
            notify: self.notify,
        };
        queue(ctx, wish).await
    }
}

impl Handle for Delete {
    async fn run(self, ctx: &mut Ctx) -> Result<Write> {
        current(ctx, &self.calendar, &self.event, &self.version).await?;
        let wish = Wish {
            calendar: &self.calendar,
            event: self.event.clone(),
            kind: "delete",
            version: Some(&self.version),
            draft: None,
            notify: self.notify,
        };
        queue(ctx, wish).await
    }
}

impl Answer for GetWrite {
    async fn run(self, view: &mut View) -> Result<Written> {
        let user = view.caller.user.clone();
        let row = sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT state, message FROM calendar_writes WHERE id = $1 AND user_id = $2",
        )
        .bind(self.id.as_str())
        .bind(user.as_str())
        .fetch_optional(view.db())
        .await?;
        let (standing, message) = row.ok_or_else(Error::not_found)?;
        Ok(match standing.as_str() {
            "done" => Written::Done,
            "failed" => Written::Failed {
                message: message.unwrap_or_default(),
            },
            _ => Written::Sending,
        })
    }
}

/// An event at Google.
pub(super) struct Target<'a> {
    pub connection: &'a Id,
    /// Google's ID of the calendar.
    pub calendar: &'a str,
    pub event: &'a str,
    pub notify: bool,
}

impl Target<'_> {
    fn url(&self, event: bool) -> String {
        let calendar = sync::encode(self.calendar);
        let mut url = format!("{GOOGLE_API}/calendar/v3/calendars/{calendar}/events");
        if event {
            url = format!("{url}/{}", sync::encode(self.event));
        }
        // Google's own default still tells guests without a Google calendar,
        // whose copy would be wrong otherwise.
        let tell = if self.notify { "all" } else { "externalOnly" };
        format!("{url}?sendUpdates={tell}")
    }

    /// Creates it, or finds that it is there already. `None` if it was deleted
    /// since, which nothing brings back.
    pub async fn insert(&self, state: &State, value: &Value) -> Result<Option<Value>, Trouble> {
        let mut value = value.clone();
        value["id"] = self.event.into();
        let (url, value) = (self.url(false), value.to_string());
        let sent = sync::google(state, self.connection, Access::Write, || {
            Request::post(&url, "application/json", value.clone())
        });
        match sent.await {
            Ok(answer) => answer.json().map(Some),
            // An earlier try got through.
            Err(Trouble::Refused(409)) => {
                let there = self.get(state).await?;
                Ok(there.filter(|event| event["status"] != "cancelled"))
            }
            Err(trouble) => Err(trouble),
        }
    }

    /// Changes it, if it still has the version.
    pub async fn patch(
        &self,
        state: &State,
        value: &Value,
        version: Option<&str>,
    ) -> Result<Value, Trouble> {
        let (url, value) = (self.url(true), value.to_string());
        let sent = sync::google(state, self.connection, Access::Write, || {
            let mut request = Request::new(Method::PATCH, &url);
            request.body = value.clone().into_bytes();
            let request = request.header("content-type", "application/json");
            match version {
                Some(version) => request.header("if-match", version),
                None => request,
            }
        });
        sent.await?.json()
    }

    /// Removes it. One that is gone already is fine.
    pub async fn delete(&self, state: &State, version: Option<&str>) -> Result<(), Trouble> {
        let url = self.url(true);
        let sent = sync::google(state, self.connection, Access::Write, || {
            let request = Request::new(Method::DELETE, &url);
            match version {
                Some(version) => request.header("if-match", version),
                None => request,
            }
        });
        match sent.await {
            Ok(_) | Err(Trouble::Refused(404 | 410)) => Ok(()),
            Err(trouble) => Err(trouble),
        }
    }

    /// `None` if there is no such event.
    pub async fn get(&self, state: &State) -> Result<Option<Value>, Trouble> {
        let path = format!(
            "/calendars/{}/events/{}",
            sync::encode(self.calendar),
            sync::encode(self.event)
        );
        match sync::read(state, self.connection, &path).await {
            Ok(value) => Ok(Some(value)),
            Err(Trouble::Refused(404 | 410)) => Ok(None),
            Err(trouble) => Err(trouble),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Deliver {
    id: Id,
}

type Row = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    bool,
    String,
    String,
    String,
);

/// How a change ended.
enum Done {
    /// With the event as Google has it now, unless it is gone.
    Made(Option<Value>),
    Failed(String),
}

fn failed(message: &str) -> Result<Done, Trouble> {
    Ok(Done::Failed(message.into()))
}

const CHANGED: &str = "The event has changed in Google Calendar meanwhile. Look at it again.";
const GONE: &str = "The event doesn't exist any more.";

async fn change(
    state: &State,
    target: &Target<'_>,
    kind: &str,
    version: Option<&str>,
    draft: Option<&Draft>,
    zone: &str,
) -> Result<Done, Trouble> {
    match (kind, draft) {
        ("create", Some(draft)) => match target.insert(state, &body(draft, false)?).await? {
            Some(event) => Ok(Done::Made(Some(event))),
            None => failed(GONE),
        },
        ("update", Some(draft)) => {
            match target.patch(state, &body(draft, true)?, version).await {
                Ok(event) => Ok(Done::Made(Some(event))),
                Err(Trouble::Refused(404 | 410)) => failed(GONE),
                // Someone else changed it, or we did and the answer got lost.
                Err(Trouble::Refused(412)) => match target.get(state).await? {
                    Some(event) if holds(&event, zone, draft) => Ok(Done::Made(Some(event))),
                    Some(_) => failed(CHANGED),
                    None => failed(GONE),
                },
                Err(trouble) => Err(trouble),
            }
        }
        ("delete", _) => match target.delete(state, version).await {
            Ok(()) => Ok(Done::Made(None)),
            Err(Trouble::Refused(412)) => match target.get(state).await? {
                Some(event) if event["status"] != "cancelled" => failed(CHANGED),
                _ => Ok(Done::Made(None)),
            },
            Err(trouble) => Err(trouble),
        },
        _ => failed("The change was incomplete."),
    }
}

fn holds(event: &Value, zone: &str, draft: &Draft) -> bool {
    let is = |stored: &Stored| stored.is(draft);
    matches!(entry(event, zone), Some(Entry::Event(found)) if is(&found.stored))
}

impl Job for Deliver {
    const KIND: &'static str = "calendar.write";
    const LANE: crate::Lane = crate::Lane::Outside;
    const ATTEMPTS: i32 = 10;

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let row = sqlx::query_as::<_, Row>(
            "SELECT w.user_id, w.calendar_id, w.event_id, w.kind, w.version, w.draft, w.notify,
                c.external_id, c.connection_id, c.time_zone
             FROM calendar_writes w JOIN calendars c ON c.id = w.calendar_id
             WHERE w.id = $1 AND w.state = 'sending'",
        )
        .bind(self.id.as_str())
        .fetch_optional(state.pool())
        .await?;
        let Some((user, calendar, event, kind, version, draft, notify, external, connection, zone)) =
            row
        else {
            return Ok(());
        };
        let connection = stored_id(connection)?;
        let draft: Option<Draft> = match draft {
            Some(sealed) => Some(open(state, DRAFT, self.id.as_str(), &sealed)?),
            None => None,
        };
        let target = Target {
            connection: &connection,
            calendar: &external,
            event: &event,
            notify,
        };
        let changed = change(
            state,
            &target,
            &kind,
            version.as_deref(),
            draft.as_ref(),
            &zone,
        );
        let last = run.attempt >= Self::ATTEMPTS;
        let done = match changed.await {
            Ok(done) => done,
            // Then `again` sends it.
            Err(Trouble::SwitchedOff) => return Ok(()),
            Err(Trouble::Unanswered) if last => Done::Failed(
                "Google didn't answer. Look in Google Calendar whether the change arrived.".into(),
            ),
            Err(
                trouble @ (Trouble::Unanswered
                | Trouble::Unavailable
                | Trouble::Resting(_)
                | Trouble::Internal(_)),
            ) if !last => return Err(trouble.into()),
            Err(trouble) => Done::Failed(Error::from(trouble).into_failure().message),
        };
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        let (standing, message) = match done {
            Done::Made(value) => {
                let change = match value {
                    Some(value) => entry(&value, &zone),
                    None => Some(Entry::Gone(event)),
                };
                if let Some(change) = change {
                    sync::apply(&mut ctx, &calendar, change).await?;
                }
                ("done", None)
            }
            Done::Failed(message) => ("failed", Some(message)),
        };
        sqlx::query(
            "UPDATE calendar_writes SET state = $2, message = $3, draft = NULL WHERE id = $1",
        )
        .bind(self.id.as_str())
        .bind(standing)
        .bind(message)
        .execute(ctx.db())
        .await?;
        let calendar = stored_id(calendar)?;
        sync::ask(&mut ctx, &calendar, now).await?;
        let stream = personal(&stored_id(user)?);
        ctx.emit(stream.clone(), "calendar.write", json!({"id": self.id}));
        ctx.emit(stream, "calendar", json!({"calendar": calendar}));
        ctx.commit().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(start: When, end: When) -> Draft {
        Draft {
            title: "Plan".into(),
            description: String::new(),
            location: String::new(),
            start,
            end,
        }
    }

    #[test]
    fn a_draft_has_a_start_and_a_later_end() {
        let day = |date: &str| When::Day { date: date.into() };
        let time = |at, zone: &str| When::Time {
            at,
            zone: zone.into(),
        };
        let good = [
            (day("2027-07-01"), day("2027-07-02")),
            (time(1, "UTC"), time(2, "Europe/Berlin")),
        ];
        for (start, end) in good {
            check(&draft(start, end)).unwrap();
        }
        let bad = [
            (day("2027-07-01"), day("2027-07-01")),
            (day("20270701"), day("2027-07-02")),
            (day("2027-02-30"), day("2027-07-02")),
            (day("2027-07-01"), time(2, "UTC")),
            (time(2, "UTC"), time(2, "UTC")),
            (time(1, "Nowhere/Land"), time(2, "UTC")),
            (time(1, "UTC"), time(i64::MAX, "UTC")),
        ];
        for (start, end) in bad {
            assert!(check(&draft(start.clone(), end)).is_err(), "{start:?}");
        }
        let mut long = draft(day("2027-07-01"), day("2027-07-02"));
        long.title = "x".repeat(MAX_TITLE + 1);
        assert!(check(&long).is_err());
    }
}
