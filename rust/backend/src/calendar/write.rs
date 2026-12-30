//! Changes to single events. Each can be sent again without doing it twice:
//! a new event has an ID that Aulora chose, and a change or removal names the
//! version that the person saw.
use super::{
    deliver, own,
    respond::{self, Reply},
    seen::split_mark,
    series::{self, Ask, Plan, Planned},
    sync,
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
use serde::{Deserialize, Serialize, de::DeserializeOwned};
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

pub(super) struct Wish<'a> {
    pub calendar: &'a Id,
    pub event: String,
    pub kind: &'static str,
    /// The event at Google has to have it still.
    pub version: Option<String>,
    /// What there is to do, in the form of its kind. It is stored sealed.
    pub content: Option<Value>,
    pub notify: bool,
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

pub(super) async fn queue(ctx: &mut Ctx, wish: Wish<'_>) -> Result<Write> {
    let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
    let id = ctx.new_id();
    let content = match &wish.content {
        Some(content) => Some(seal(&state, DRAFT, id.as_str(), content)?),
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
    .bind(content)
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
            content: Some(serde_json::to_value(&self.draft)?),
            notify: false,
        };
        queue(ctx, wish).await
    }
}

/// An event as the person saw it.
pub(super) struct Found {
    pub stored: Stored,
    /// The series that it belongs to as one that was changed, and when it would have been.
    pub series: Option<String>,
    pub original_at: Option<i64>,
    /// Of the calendar.
    pub zone: String,
}

type FoundRow = (Option<String>, Option<i64>, String, String, String, bool);

/// The event has to be one that this person `may` change, as they saw it.
pub(super) async fn current(
    ctx: &mut Ctx,
    calendar: &Id,
    event: &str,
    version: &str,
    may: fn(Role, &Stored) -> bool,
) -> Result<Found> {
    let own = may_write(ctx, calendar).await?;
    let state = ctx.state.clone();
    let row = sqlx::query_as::<_, FoundRow>(
        "SELECT e.series_id, e.original_at, e.version, e.details, c.time_zone,
            EXISTS (SELECT 1 FROM calendar_meetings m WHERE m.calendar_id = e.calendar_id
                AND m.event_id IN (e.external_id, e.series_id))
         FROM calendar_events e JOIN calendars c ON c.id = e.calendar_id
         WHERE e.calendar_id = $1 AND e.external_id = $2 AND NOT e.cancelled",
    )
    .bind(calendar.as_str())
    .bind(event)
    .fetch_optional(ctx.db())
    .await?;
    let (series, original_at, now, details, zone, is_copy) = row.ok_or_else(Error::not_found)?;
    let stored = sync::opened(&state, calendar.as_str(), event, &details)?;
    if !may(own.role, &stored) {
        return Err(Error::denied());
    }
    if is_copy && stored.meeting.is_some() {
        return Err(Error::invalid(
            "This is a copy of an Aulora meeting. Change the meeting instead.",
        ));
    }
    if now != split_mark(version).0 {
        return Err(Error::conflict(
            "The event has changed meanwhile. Look at it again.",
        ));
    }
    Ok(Found {
        stored,
        series,
        original_at,
        zone,
    })
}

impl Handle for Update {
    async fn run(self, ctx: &mut Ctx) -> Result<Write> {
        check(&self.draft)?;
        let ask = Ask {
            calendar: &self.calendar,
            event: &self.event,
            version: &self.version,
            series: self.series_version.as_deref(),
            singles: None,
            reach: self.reach,
            at: self.at.as_ref(),
            draft: Some(&self.draft),
        };
        change_one(ctx, ask, self.notify).await
    }
}

impl Handle for Delete {
    async fn run(self, ctx: &mut Ctx) -> Result<Write> {
        let ask = Ask {
            calendar: &self.calendar,
            event: &self.event,
            version: &self.version,
            series: self.series_version.as_deref(),
            singles: None,
            reach: self.reach,
            at: self.at.as_ref(),
            draft: None,
        };
        change_one(ctx, ask, self.notify).await
    }
}

/// Changes or deletes an event, one time of a series, or more of them.
async fn change_one(ctx: &mut Ctx, mut ask: Ask<'_>, notify: bool) -> Result<Write> {
    let (version, own) = split_mark(ask.version);
    let series = ask.series.map(split_mark);
    ask.version = version;
    ask.series = series.map(|(version, _)| version);
    ask.singles = own.or(series.and_then(|(_, mark)| mark));
    let found = current(ctx, ask.calendar, ask.event, ask.version, editable).await?;
    let planned = series::plan(ctx, &ask, &found).await?;
    let (event, kind, version, content) = match planned {
        Planned::Single => {
            let kind = if ask.draft.is_some() {
                "update"
            } else {
                "delete"
            };
            let content = ask.draft.map(serde_json::to_value).transpose()?;
            (ask.event.to_owned(), kind, ask.version.to_owned(), content)
        }
        Planned::Series {
            series,
            version,
            plan,
        } => {
            let content = serde_json::to_value(plan)?;
            (series, "series", version, Some(content))
        }
    };
    let wish = Wish {
        calendar: ask.calendar,
        event,
        kind,
        version: Some(version),
        content,
        notify,
    };
    queue(ctx, wish).await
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

    /// The same calendar and wish for another event.
    pub fn other<'a>(&'a self, event: &'a str) -> Target<'a> {
        Target { event, ..*self }
    }

    /// Creates it, or finds that it is there already. `None` if it was deleted
    /// since, which nothing brings back.
    pub async fn insert(&self, state: &State, value: &Value) -> Result<Option<Value>, Trouble> {
        Ok(self.create(state, value).await?.map(|(there, _)| there))
    }

    /// The same, and whether it was this request that made it. Otherwise somebody can have changed
    /// it since.
    pub async fn create(
        &self,
        state: &State,
        value: &Value,
    ) -> Result<Option<(Value, bool)>, Trouble> {
        let mut value = value.clone();
        value["id"] = self.event.into();
        let mut url = self.url(false);
        // Otherwise Google leaves them out without a word.
        if !value["conferenceData"].is_null() {
            url += "&conferenceDataVersion=1";
        }
        if !value["attachments"].is_null() {
            url += "&supportsAttachments=true";
        }
        let value = value.to_string();
        let sent = sync::google(state, self.connection, Access::Write, || {
            Request::post(&url, "application/json", value.clone())
        });
        match sent.await {
            Ok(answer) => answer.json().map(|there| Some((there, true))),
            // An earlier try got through.
            Err(Trouble::Refused(409)) => {
                let there = self.get(state).await?;
                let there = there.filter(|event| event["status"] != "cancelled");
                Ok(there.map(|there| (there, false)))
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
    Option<String>,
    bool,
    Option<String>,
);

/// How far a change is that takes several requests. It is stored before the next request, so that
/// a retry knows what the one before can have done.
pub(super) struct Steps<'a> {
    run: &'a Run,
    write: &'a Id,
    /// The version of the new series as we made it. Nothing if nobody can say.
    made: Option<String>,
    /// The old series can have been cut.
    cutting: bool,
    /// Which version of one time or of an invitation this changes.
    target: Option<String>,
}

impl Steps<'_> {
    /// Names the change at Google.
    pub fn id(&self) -> &str {
        self.write.as_str()
    }

    pub fn made(&self) -> Option<&str> {
        self.made.as_deref()
    }

    pub fn is_cutting(&self) -> bool {
        self.cutting
    }

    pub fn target(&self) -> Option<&str> {
        self.target.as_deref()
    }

    async fn write_down(&self) -> Result<()> {
        let mut ctx = self.run.begin().await?;
        sqlx::query(
            "UPDATE calendar_writes SET cutting = $2, made_version = $3, target_version = $4
             WHERE id = $1",
        )
        .bind(self.write.as_str())
        .bind(self.cutting)
        .bind(&self.made)
        .bind(&self.target)
        .execute(ctx.db())
        .await?;
        ctx.commit().await
    }

    /// Google has just made the new series, with this version.
    pub async fn has_made(&mut self, version: &str) -> Result<()> {
        self.made = Some(version.to_owned());
        self.write_down().await
    }

    /// The next request cuts the old series.
    pub async fn cut(&mut self) -> Result<()> {
        self.cutting = true;
        self.write_down().await
    }

    /// The next request changes this version, and no later one takes another.
    pub async fn aim(&mut self, version: &str) -> Result<()> {
        self.target = Some(version.to_owned());
        self.write_down().await
    }

    /// Nothing is left of it, so this try can say how it ended.
    pub fn forget(&mut self) {
        (self.cutting, self.made) = (false, None);
    }
}

/// How a change ended.
pub(super) enum Done {
    /// With each event that is another one now, as Google has it, or nothing if it is gone.
    Made(Vec<(String, Option<Value>)>),
    Failed(String),
}

impl Done {
    pub fn with(event: Value) -> Self {
        let id = event["id"].as_str().unwrap_or_default().to_owned();
        Self::Made(vec![(id, Some(event))])
    }
}

pub(super) fn failed(message: &str) -> Result<Done, Trouble> {
    Ok(Done::Failed(message.into()))
}

pub(super) const CHANGED: &str =
    "The event has changed in Google Calendar meanwhile. Look at it again.";
pub(super) const GONE: &str = "The event doesn't exist any more.";
pub(super) const UNSURE: &str = "Nobody can say whether all of this change arrived, because somebody \
     else changed the event too. Aulora has stopped there. Look at it in Google Calendar.";

/// What a stored change wants, as its kind says.
enum Content {
    Create(Draft),
    Update(Draft),
    Delete,
    Series(Plan),
    Respond(Reply),
}

fn content(state: &State, id: &Id, kind: &str, sealed: Option<&str>) -> Result<Option<Content>> {
    fn of<T: DeserializeOwned>(state: &State, id: &Id, sealed: Option<&str>) -> Result<Option<T>> {
        let content = sealed.map(|sealed| open(state, DRAFT, id.as_str(), sealed));
        content.transpose()
    }
    Ok(match kind {
        "create" => of(state, id, sealed)?.map(Content::Create),
        "update" => of(state, id, sealed)?.map(Content::Update),
        "series" => of(state, id, sealed)?.map(Content::Series),
        "respond" => of(state, id, sealed)?.map(Content::Respond),
        "delete" => Some(Content::Delete),
        _ => None,
    })
}

async fn change(
    state: &State,
    target: &Target<'_>,
    version: Option<&str>,
    content: Option<Content>,
    zone: &str,
    steps: &mut Steps<'_>,
) -> Result<Done, Trouble> {
    match content {
        Some(Content::Series(plan)) => {
            deliver::deliver(state, target, version, zone, &plan, steps).await
        }
        Some(Content::Respond(reply)) => respond::deliver(state, target, zone, &reply, steps).await,
        Some(Content::Create(draft)) => match target.insert(state, &body(&draft, false)?).await? {
            Some(event) => Ok(Done::with(event)),
            None => failed(GONE),
        },
        Some(Content::Update(draft)) => {
            match target.patch(state, &body(&draft, true)?, version).await {
                Ok(event) => Ok(Done::with(event)),
                Err(Trouble::Refused(404 | 410)) => failed(GONE),
                // Someone else changed it, or we did and the answer got lost.
                Err(Trouble::Refused(412)) => match target.get(state).await? {
                    Some(event) if holds(&event, zone, &draft) => Ok(Done::with(event)),
                    Some(_) => failed(CHANGED),
                    None => failed(GONE),
                },
                Err(trouble) => Err(trouble),
            }
        }
        Some(Content::Delete) => {
            let gone = || Ok(Done::Made(vec![(target.event.to_owned(), None)]));
            match target.delete(state, version).await {
                Ok(()) => gone(),
                Err(Trouble::Refused(412)) => match target.get(state).await? {
                    Some(event) if event["status"] != "cancelled" => failed(CHANGED),
                    _ => gone(),
                },
                Err(trouble) => Err(trouble),
            }
        }
        None => failed("The change was incomplete."),
    }
}

pub(super) fn holds(event: &Value, zone: &str, draft: &Draft) -> bool {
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
                c.external_id, c.connection_id, c.time_zone, w.made_version, w.cutting,
                w.target_version
             FROM calendar_writes w JOIN calendars c ON c.id = w.calendar_id
             WHERE w.id = $1 AND w.state = 'sending'",
        )
        .bind(self.id.as_str())
        .fetch_optional(state.pool())
        .await?;
        let Some(row) = row else {
            return Ok(());
        };
        let (user, calendar, event, kind, version, draft, notify, ..) = row;
        let (.., external, connection, zone, made, cutting, aimed) = row;
        let mut steps = Steps {
            run,
            write: &self.id,
            made,
            cutting,
            target: aimed,
        };
        let connection = stored_id(connection)?;
        let content = content(state, &self.id, &kind, draft.as_deref())?;
        let target = Target {
            connection: &connection,
            calendar: &external,
            event: &event,
            notify,
        };
        let version = version.as_deref();
        let changed = change(state, &target, version, content, &zone, &mut steps);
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
            // Both series can be there.
            Err(_) if steps.is_cutting() => Done::Failed(UNSURE.into()),
            Err(trouble) => Done::Failed(Error::from(trouble).into_failure().message),
        };
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        let (standing, message) = match done {
            Done::Made(events) => {
                for (id, value) in events {
                    let change = match value {
                        Some(value) => entry(&value, &zone),
                        None => Some(Entry::Gone(id)),
                    };
                    if let Some(change) = change {
                        sync::apply(&mut ctx, &calendar, change).await?;
                    }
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
