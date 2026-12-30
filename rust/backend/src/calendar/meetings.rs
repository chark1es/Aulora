//! Aulora meetings that someone also has in their Google calendar.
//!
//! [`Copies`] follows the meetings: it puts a copy into someone's calendar,
//! changes it with the meeting and takes it out again. Someone can write into
//! their copy at Google. That part is theirs from then on: the others still
//! follow the meeting, and the copy stays when the meeting goes. So it does if
//! they made it repeat, invited somebody or attached something. If someone
//! deletes it at Google, the meeting stays, and the copy doesn't come back, so
//! the meeting has to hear of that.
//!
//! **Locks.** What meetings know about a copy comes before what is known here.
//!
//! Put the address of the meeting into the copy, and never a guest's secret.
use super::{
    sync,
    wire::{Entry, MEETING, Stored, body, entry, same_time},
    write::{Target, check},
};
use crate::{
    Ctx, Job, MeetingCopy, MeetingWatch, Result, Run,
    connections::{Access, Trouble, allows, open, personal, seal},
    meetings::copies_ended,
    new_id, stored_id,
};
use aulora_api::{
    Id,
    calendar::{Draft, When},
    connections::Service,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(super) const DRAFT: &str = "calendar.meeting";
/// Names the request that wrote a copy last, in its private properties. It is another name than
/// that of [`sign`](super::seen::sign), because the person can change their copy with Aulora too.
const COPY: &str = "auloraCopy";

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
    Option<String>,
    Option<String>,
    i64,
    i64,
    String,
    String,
    String,
);

/// Others can change the copy at the same moment.
const TRIES: usize = 4;

/// One copy, as its job found it.
struct Twin<'a> {
    run: &'a Run,
    job: &'a Mirror,
    zone: &'a str,
    /// What Google had after our last change. A part that says something else by now was changed
    /// by the person.
    known: Option<Draft>,
    /// What a request said whose answer nobody has heard.
    sent: Option<Sent>,
}

/// What a request says, written down before it leaves.
#[derive(Serialize, Deserialize)]
struct Sent {
    #[serde(flatten)]
    draft: Draft,
    /// The copy has it as [`COPY`] once the request arrived. Nothing in what was written down before
    /// there were names.
    #[serde(default)]
    name: Option<String>,
}

/// What came of it: the copy as it is now, or nothing if it is gone, and what is ours in it.
type Outcome = (Option<Value>, Option<Draft>);

impl Twin<'_> {
    /// What we wrote there last. If the last request arrived, what was there before it isn't ours
    /// any more: somebody who sets a title back wants the old one.
    fn ours(&self, there: &Value) -> impl Iterator<Item = &Draft> {
        let name = &there["extendedProperties"]["private"][COPY];
        let (known, sent) = match &self.sent {
            None => (true, false),
            // Only we make an event with this ID.
            Some(_) if self.known.is_none() => (false, true),
            Some(Sent { name: None, .. }) => (true, true),
            Some(Sent {
                name: Some(own), ..
            }) => (*name != own.as_str(), *name == own.as_str()),
        };
        let sent = self.sent.iter().filter(move |_| sent);
        let known = self.known.iter().filter(move |_| known);
        known.chain(sent.map(|sent| &sent.draft))
    }

    /// Which parts of the copy still say what we wrote: the title, the description, the place, and
    /// when it is.
    fn untouched(&self, there: &Value, found: &Stored) -> [bool; 4] {
        let same = |now: &Option<String>, own: &str| now.as_deref().unwrap_or_default() == own;
        let ours = |is: &dyn Fn(&Draft) -> bool| self.ours(there).any(is);
        [
            ours(&|own| same(&found.title, &own.title)),
            ours(&|own| same(&found.description, &own.description)),
            ours(&|own| same(&found.location, &own.location)),
            // Whoever made it repeat has times that we know nothing of, and Google sets back all
            // that they changed alone if the series moves.
            found.recurrence.is_empty()
                && ours(&|own| {
                    same_time(&found.start, &own.start) && same_time(&found.end, &own.end)
                }),
        ]
    }

    /// Written down before each request, so that a retry knows its own words.
    async fn write_down(&self) -> Result<()> {
        let (meeting, user) = (self.job.meeting.as_str(), self.job.user.as_str());
        let (state, record) = (&self.run.state, record(meeting, user));
        let known = self.known.as_ref();
        let known = known.map(|known| seal(state, DRAFT, &record, known));
        let sent = self.sent.as_ref();
        let sent = sent.map(|sent| seal(state, DRAFT, &record, sent));
        let mut ctx = self.run.begin().await?;
        sqlx::query(
            "UPDATE calendar_meetings SET known = $3, sent = $4
             WHERE meeting_id = $1 AND user_id = $2",
        )
        .bind(meeting)
        .bind(user)
        .bind(known.transpose()?)
        .bind(sent.transpose()?)
        .execute(ctx.db())
        .await?;
        ctx.commit().await
    }

    /// Writes down what the next request says, and returns the marks for it.
    async fn send(&mut self, wanted: &Draft) -> Result<Value> {
        let name = new_id(self.run.state.now()).to_string();
        let marks = json!({"private": {MEETING: self.job.meeting, COPY: name}});
        self.sent = Some(Sent {
            draft: wanted.clone(),
            name: Some(name),
        });
        self.write_down().await?;
        Ok(marks)
    }

    /// Makes the copy say this, or removes it. Whatever the person has changed in it stays theirs,
    /// and with that a copy isn't removed either.
    async fn carry(
        &mut self,
        target: &Target<'_>,
        wanted: Option<&Draft>,
    ) -> Result<Outcome, Trouble> {
        let state = &self.run.state;
        for _ in 0..TRIES {
            let there = target.get(state).await?;
            let there = there.filter(|there| there["status"] != "cancelled");
            let Some(there) = there else {
                let Some(wanted) = wanted.filter(|_| self.known.is_none()) else {
                    // It is gone already, or the person has deleted it.
                    return match wanted {
                        None => Ok((None, None)),
                        Some(_) => Err(Trouble::Refused(410)),
                    };
                };
                let mut value = body(wanted, false)?;
                value["extendedProperties"] = self.send(wanted).await?;
                match target.create(state, &value).await? {
                    Some((there, true)) => {
                        let ours = self.said(&there, wanted, [true; 4]);
                        return Ok((Some(there), Some(ours)));
                    }
                    // An earlier try made it, and it was looked at too early.
                    Some((_, false)) => continue,
                    None => return Err(Trouble::Refused(410)),
                }
            };
            let Some(Entry::Event(found)) = entry(&there, self.zone) else {
                return Err(Trouble::Refused(410));
            };
            let ours = self.untouched(&there, &found.stored);
            let version = there["etag"].as_str().unwrap_or_default().to_owned();
            let Some(wanted) = wanted else {
                if ours != [true; 4] || has_more(&there, &found.stored) {
                    return Ok((Some(there), None));
                }
                match target.delete(state, Some(&version)).await {
                    Ok(()) => return Ok((None, None)),
                    Err(Trouble::Refused(412)) => continue,
                    Err(trouble) => return Err(trouble),
                }
            };
            if found.stored.is(wanted) || ours == [false; 4] {
                let said = self.said(&there, wanted, ours);
                return Ok((Some(there), Some(said)));
            }
            let whole = body(wanted, true)?;
            let mut value = json!({});
            let parts = [
                &["summary"][..],
                &["description"],
                &["location"],
                &["start", "end"],
            ];
            for (names, _) in parts.iter().zip(ours).filter(|(_, ours)| *ours) {
                for name in *names {
                    value[*name] = whole[*name].clone();
                }
            }
            // What the last lost answer was about is known by now.
            self.known = Some(self.said(&there, wanted, ours));
            value["extendedProperties"] = self.send(wanted).await?;
            match target.patch(state, &value, Some(&version)).await {
                Ok(there) => {
                    let said = self.said(&there, wanted, ours);
                    return Ok((Some(there), Some(said)));
                }
                Err(Trouble::Refused(412)) => {}
                Err(trouble) => return Err(trouble),
            }
        }
        Err(Trouble::Unavailable)
    }

    /// What is ours in the copy: as Google writes it, or what we wanted where the person has said
    /// something else, which then still counts as theirs.
    fn said(&self, there: &Value, wanted: &Draft, ours: [bool; 4]) -> Draft {
        let Some(Entry::Event(found)) = entry(there, self.zone) else {
            return wanted.clone();
        };
        let now = found.stored;
        let part = |ours: bool, now: Option<String>, wanted: &str| match ours {
            true => now.unwrap_or_default(),
            false => wanted.to_owned(),
        };
        let (start, end) = match ours[3] {
            true => (now.start, now.end),
            false => (wanted.start.clone(), wanted.end.clone()),
        };
        Draft {
            title: part(ours[0], now.title, &wanted.title),
            description: part(ours[1], now.description, &wanted.description),
            location: part(ours[2], now.location, &wanted.location),
            start,
            end,
        }
    }
}

/// Whether somebody has put more into the copy than words: others who are invited, or files. They
/// would lose it with the event. A color or a reminder means nothing without the meeting.
fn has_more(there: &Value, found: &Stored) -> bool {
    let files = there["attachments"].as_array();
    files.is_some_and(|files| !files.is_empty()) || found.guests.iter().any(|guest| !guest.own)
}

impl Job for Mirror {
    const KIND: &'static str = "calendar.meeting";
    const LANE: crate::Lane = crate::Lane::Outside;
    const ATTEMPTS: i32 = 12;

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let (meeting, user) = (self.meeting.as_str(), self.user.as_str());
        let row = sqlx::query_as::<_, Row>(
            "SELECT m.calendar_id, m.event_id, m.draft, m.known, m.sent, m.wanted, m.written,
                c.external_id, c.connection_id, c.time_zone
             FROM calendar_meetings m JOIN calendars c ON c.id = m.calendar_id
             WHERE m.meeting_id = $1 AND m.user_id = $2 AND m.written < m.wanted",
        )
        .bind(meeting)
        .bind(user)
        .fetch_optional(state.pool())
        .await?;
        let Some((calendar, event, draft, known, sent, wanted, _, external, connection, zone)) =
            row
        else {
            return Ok(());
        };
        let connection = stored_id(connection)?;
        let own = record(meeting, user);
        let opened = |sealed: Option<String>| -> Result<Option<Draft>> {
            let draft = sealed.map(|sealed| open(state, DRAFT, &own, &sealed));
            draft.transpose()
        };
        let sent = sent.map(|sealed| open::<Sent>(state, DRAFT, &own, &sealed));
        let draft = opened(draft)?;
        let removing = draft.is_none();
        let target = Target {
            connection: &connection,
            calendar: &external,
            event: &event,
            notify: false,
        };
        let mut copy = Twin {
            run,
            job: &self,
            zone: &zone,
            known: opened(known)?,
            sent: sent.transpose()?,
        };
        let before = sync::progress(state, &calendar).await?;
        let result = copy.carry(&target, draft.as_ref()).await;
        let mut ctx = run.begin().await?;
        match result {
            Ok((value, ours)) => {
                let change = value.as_ref().and_then(|value| entry(value, &zone));
                let changes = Vec::from_iter(change);
                sync::apply(&mut ctx, &calendar, before.as_ref(), changes).await?;
                if removing {
                    sqlx::query(
                        "DELETE FROM calendar_meetings
                         WHERE meeting_id = $1 AND user_id = $2 AND draft IS NULL",
                    )
                    .bind(meeting)
                    .bind(user)
                    .execute(ctx.db())
                    .await?;
                    // A copy that stays is an event like any other from now on.
                    ctx.emit(
                        personal(&self.user),
                        "calendar",
                        json!({"calendar": calendar}),
                    );
                    // Wanted again meanwhile. Google doesn't take an ID twice.
                    let event = ctx.new_id();
                    sqlx::query(
                        "UPDATE calendar_meetings SET event_id = $3, written = 0, known = NULL,
                            sent = NULL WHERE meeting_id = $1 AND user_id = $2",
                    )
                    .bind(meeting)
                    .bind(user)
                    .bind(event.as_str())
                    .execute(ctx.db())
                    .await?;
                } else {
                    let ours = ours.as_ref();
                    let ours = ours.map(|ours| seal(state, DRAFT, &record(meeting, user), ours));
                    sqlx::query(
                        "UPDATE calendar_meetings SET written = $3, known = $4, sent = NULL
                         WHERE meeting_id = $1 AND user_id = $2",
                    )
                    .bind(meeting)
                    .bind(user)
                    .bind(wanted)
                    .bind(ours.transpose()?)
                    .execute(ctx.db())
                    .await?;
                }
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
