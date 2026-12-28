//! Aulora meetings that someone also has in their Google calendar.
//!
//! [`Copies`] follows the meetings: it puts a copy into someone's calendar,
//! changes it with the meeting and takes it out again. Aulora decides what the
//! copy says. If someone deletes it at Google, the meeting stays, and the copy
//! doesn't come back, so the meeting has to hear of that.
//!
//! **Locks.** What meetings know about a copy comes before what is known here.
//!
//! Put the address of the meeting into the copy, and never a guest's secret.
use super::{
    sync,
    wire::{MEETING, body, entry},
    write::{Target, check},
};
use crate::{
    Ctx, Job, MeetingCopy, MeetingWatch, Result, Run,
    connections::{Access, Trouble, allows, open, seal},
    meetings::copies_ended,
    stored_id,
};
use aulora_api::{
    Id,
    calendar::{Draft, When},
    connections::Service,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub(super) const DRAFT: &str = "calendar.meeting";

pub(super) struct Copies;

impl MeetingWatch for Copies {
    async fn copy(ctx: &mut Ctx, user: &Id, copy: &MeetingCopy) -> Result<bool> {
        let MeetingCopy {
            meeting,
            title,
            description,
            url,
            starts_at,
            ends_at,
            zone,
        } = copy.clone();
        let meeting = Meeting {
            id: meeting,
            title,
            description,
            url,
            starts_at,
            ends_at,
            zone,
        };
        put_meeting(ctx, user, &meeting).await
    }

    async fn drop_copy(ctx: &mut Ctx, meeting: &Id, user: Option<&Id>) -> Result<()> {
        drop_meeting(ctx, meeting, user).await
    }
}

/// What the copy says.
pub(crate) struct Meeting {
    pub id: Id,
    pub title: String,
    pub description: String,
    /// Where to join. It becomes the place of the event.
    pub url: String,
    pub starts_at: i64,
    pub ends_at: i64,
    /// An IANA name.
    pub zone: String,
}

fn record(meeting: &str, user: &str) -> String {
    format!("{meeting}/{user}")
}

/// Creates or changes the copy in the person's main calendar. Returns false if
/// they haven't connected a calendar that Aulora may write to. A copy that is there
/// already waits for that, and then says what is newest.
pub(crate) async fn put_meeting(ctx: &mut Ctx, user: &Id, meeting: &Meeting) -> Result<bool> {
    let state = ctx.state.clone();
    let time = |at| When::Time {
        at,
        zone: meeting.zone.clone(),
    };
    let draft = Draft {
        title: meeting.title.clone(),
        description: meeting.description.clone(),
        location: meeting.url.clone(),
        start: time(meeting.starts_at),
        end: time(meeting.ends_at),
    };
    check(&draft)?;
    let main = sqlx::query_as::<_, (String, Vec<String>)>(
        "SELECT c.id, n.scopes FROM calendars c JOIN connections n ON n.id = c.connection_id
         WHERE n.user_id = $1 AND n.tokens IS NOT NULL AND c.is_primary FOR SHARE",
    )
    .bind(user.as_str())
    .fetch_optional(ctx.db())
    .await?;
    let main = main.filter(|(_, scopes)| allows(Service::GoogleCalendar, scopes) == Access::Write);
    let sealed = seal(
        &state,
        DRAFT,
        &record(meeting.id.as_str(), user.as_str()),
        &draft,
    )?;
    let Some((calendar, _)) = main else {
        let waits = sqlx::query(
            "UPDATE calendar_meetings SET draft = $3, wanted = wanted + 1
             WHERE meeting_id = $1 AND user_id = $2",
        )
        .bind(meeting.id.as_str())
        .bind(user.as_str())
        .bind(sealed)
        .execute(ctx.db())
        .await?;
        return Ok(waits.rows_affected() > 0);
    };
    let event = ctx.new_id();
    sqlx::query(
        "INSERT INTO calendar_meetings AS m (meeting_id, user_id, calendar_id, event_id, draft,
            wanted) VALUES ($1, $2, $3, $4, $5, 1)
         ON CONFLICT (meeting_id, user_id) DO UPDATE SET draft = $5, wanted = m.wanted + 1",
    )
    .bind(meeting.id.as_str())
    .bind(user.as_str())
    .bind(calendar)
    .bind(event.as_str())
    .bind(sealed)
    .execute(ctx.db())
    .await?;
    ask(ctx, meeting.id.as_str(), user.as_str()).await?;
    Ok(true)
}

/// Removes every copy of a meeting, or only the one of this person.
pub(crate) async fn drop_meeting(ctx: &mut Ctx, meeting: &Id, user: Option<&Id>) -> Result<()> {
    let users: Vec<String> = sqlx::query_scalar(
        "UPDATE calendar_meetings SET draft = NULL, wanted = wanted + 1
         WHERE meeting_id = $1 AND ($2::text IS NULL OR user_id = $2) RETURNING user_id",
    )
    .bind(meeting.as_str())
    .bind(user.map(Id::as_str))
    .fetch_all(ctx.db())
    .await?;
    for user in users {
        ask(ctx, meeting.as_str(), &user).await?;
    }
    Ok(())
}

async fn ask(ctx: &mut Ctx, meeting: &str, user: &str) -> Result<()> {
    let now = ctx.now;
    let job = Mirror {
        meeting: stored_id(meeting.to_owned())?,
        user: stored_id(user.to_owned())?,
    };
    ctx.enqueue(&job, Some(&record(meeting, user)), now).await
}

/// Sends what still waits, after someone connected again or the addon was turned on.
pub(super) async fn again(ctx: &mut Ctx, connection: Option<&Id>) -> Result<()> {
    let waiting: Vec<(String, String)> = sqlx::query_as(
        "SELECT m.meeting_id, m.user_id FROM calendar_meetings m
         JOIN calendars c ON c.id = m.calendar_id
         WHERE ($1::text IS NULL OR c.connection_id = $1) AND m.written < m.wanted",
    )
    .bind(connection.map(Id::as_str))
    .fetch_all(ctx.db())
    .await?;
    for (meeting, user) in waiting {
        ask(ctx, &meeting, &user).await?;
    }
    Ok(())
}

/// The person deleted the copy at Google.
pub(super) async fn gone(ctx: &mut Ctx, calendar: &str, event: &str) -> Result<()> {
    let copy: Option<(String, String)> = sqlx::query_as(
        "SELECT meeting_id, user_id FROM calendar_meetings
         WHERE calendar_id = $1 AND event_id = $2 AND written > 0",
    )
    .bind(calendar)
    .bind(event)
    .fetch_optional(ctx.db())
    .await?;
    let Some((meeting, user)) = copy else {
        return Ok(());
    };
    copies_ended(ctx, &stored_id(user)?, Some(&stored_id(meeting)?)).await?;
    sqlx::query(
        "DELETE FROM calendar_meetings WHERE calendar_id = $1 AND event_id = $2 AND written > 0",
    )
    .bind(calendar)
    .bind(event)
    .execute(ctx.db())
    .await?;
    Ok(())
}

/// Makes one copy at Google what Aulora wants it to be.
#[derive(Serialize, Deserialize)]
pub(super) struct Mirror {
    meeting: Id,
    user: Id,
}

type Row = (
    String,
    String,
    Option<String>,
    i64,
    i64,
    String,
    String,
    String,
);

impl Job for Mirror {
    const KIND: &'static str = "calendar.meeting";
    const LANE: crate::Lane = crate::Lane::Outside;
    const ATTEMPTS: i32 = 12;

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let (meeting, user) = (self.meeting.as_str(), self.user.as_str());
        let row = sqlx::query_as::<_, Row>(
            "SELECT m.calendar_id, m.event_id, m.draft, m.wanted, m.written, c.external_id,
                c.connection_id, c.time_zone
             FROM calendar_meetings m JOIN calendars c ON c.id = m.calendar_id
             WHERE m.meeting_id = $1 AND m.user_id = $2 AND m.written < m.wanted",
        )
        .bind(meeting)
        .bind(user)
        .fetch_optional(state.pool())
        .await?;
        let Some((calendar, event, draft, wanted, written, external, connection, zone)) = row
        else {
            return Ok(());
        };
        let connection = stored_id(connection)?;
        let removing = draft.is_none();
        let target = Target {
            connection: &connection,
            calendar: &external,
            event: &event,
            notify: false,
        };
        let result = match draft {
            None => target.delete(state, None).await.map(|()| None),
            Some(sealed) => {
                let draft: Draft = open(state, DRAFT, &record(meeting, user), &sealed)?;
                let mut value = body(&draft, written > 0)?;
                value["extendedProperties"] = json!({"private": {MEETING: meeting}});
                if written > 0 {
                    target.patch(state, &value, None).await.map(Some)
                } else {
                    // A try whose answer got lost may have sent an older
                    // draft. So one that is there gets this one too.
                    match target.insert(state, &value).await {
                        Ok(Some(there)) => match entry(&there, &zone) {
                            Some(super::wire::Entry::Event(found)) if found.stored.is(&draft) => {
                                Ok(Some(there))
                            }
                            _ => {
                                let mut value = body(&draft, true)?;
                                value["extendedProperties"] =
                                    json!({"private": {MEETING: meeting}});
                                target.patch(state, &value, None).await.map(Some)
                            }
                        },
                        Ok(None) => Err(Trouble::Refused(410)),
                        Err(trouble) => Err(trouble),
                    }
                }
            }
        };
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        match result {
            Ok(value) => {
                if let Some(change) = value.as_ref().and_then(|value| entry(value, &zone)) {
                    sync::apply(&mut ctx, &calendar, change).await?;
                }
                if removing {
                    sqlx::query(
                        "DELETE FROM calendar_meetings
                         WHERE meeting_id = $1 AND user_id = $2 AND draft IS NULL",
                    )
                    .bind(meeting)
                    .bind(user)
                    .execute(ctx.db())
                    .await?;
                    // Wanted again meanwhile. Google doesn't take an ID twice.
                    let event = ctx.new_id();
                    sqlx::query(
                        "UPDATE calendar_meetings SET event_id = $3, written = 0
                         WHERE meeting_id = $1 AND user_id = $2",
                    )
                    .bind(meeting)
                    .bind(user)
                    .bind(event.as_str())
                    .execute(ctx.db())
                    .await?;
                } else {
                    sqlx::query(
                        "UPDATE calendar_meetings SET written = $3
                         WHERE meeting_id = $1 AND user_id = $2",
                    )
                    .bind(meeting)
                    .bind(user)
                    .bind(wanted)
                    .execute(ctx.db())
                    .await?;
                }
                sync::ask(&mut ctx, &stored_id(calendar)?, now).await?;
                ctx.commit().await
            }
            // The person deleted it, or may no longer write there.
            Err(Trouble::Refused(_) | Trouble::Moved(_)) => {
                copies_ended(&mut ctx, &self.user, Some(&self.meeting)).await?;
                sqlx::query("DELETE FROM calendar_meetings WHERE meeting_id = $1 AND user_id = $2")
                    .bind(meeting)
                    .bind(user)
                    .execute(ctx.db())
                    .await?;
                ctx.commit().await
            }
            Err(trouble) => {
                drop(ctx);
                // Without a grant or the addon it waits, and `again` sends it.
                trouble.for_job()
            }
        }
    }
}
