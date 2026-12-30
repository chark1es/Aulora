//! Answers to invitations. Google keeps the guests in one list, and a change of the list
//! replaces it. With `attendeesOmitted` it only takes what the person says of themselves.
use super::{
    repeat::Series,
    series::{WHICH, has, instance},
    wire::{Entry, Stored, entry, instant, zone},
    write::{CHANGED, Done, GONE, Steps, Target, UNSURE, Wish, current, failed, queue},
};
use crate::{Ctx, Error, Handle, Result, State, connections::Trouble};
use aulora_api::calendar::{Answer, MAX_NOTE, Reach, Respond, Role, When, Write};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Others can answer at the same moment.
const TRIES: usize = 4;
const UNINVITED: &str = "You aren't invited to this event any more.";

/// Stored sealed until Google has it.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Reply {
    /// One time of the series, by when it would begin, and whether that is a whole day.
    one: Option<(i64, bool)>,
    /// How Google calls the person in the list of guests.
    email: String,
    answer: Answer,
    note: String,
    /// When it was as the person saw it. Nobody agrees to another time.
    start: When,
    end: When,
    lines: Vec<String>,
    /// What the person had said until then. Whoever has said something else since, such as in
    /// Google Calendar, has the last word.
    before: (Answer, String),
}

/// Whether the person is a guest here who can say something.
pub(super) fn invited(role: Role, stored: &Stored) -> bool {
    matches!(role, Role::Owner | Role::Writer)
        && stored.ordinary
        && stored
            .guests
            .iter()
            .any(|guest| guest.own && !guest.organizer)
}

fn name(answer: Answer) -> &'static str {
    match answer {
        Answer::NeedsAction => "needsAction",
        Answer::Declined => "declined",
        Answer::Tentative => "tentative",
        Answer::Accepted => "accepted",
    }
}

impl Handle for Respond {
    async fn run(self, ctx: &mut Ctx) -> Result<Write> {
        let note = self.note.trim();
        if note.chars().count() > MAX_NOTE {
            return Err(Error::invalid("The note is too long."));
        }
        if self.answer == Answer::NeedsAction {
            return Err(Error::invalid("Say yes, no or maybe."));
        }
        let found = current(ctx, &self.calendar, &self.event, &self.version, invited).await?;
        let stored = &found.stored;
        let is_series = !stored.recurrence.is_empty();
        let mut event = self.event.clone();
        let (mut one, mut times) = (None, (stored.start.clone(), stored.end.clone()));
        let mut lines = stored.recurrence.clone();
        let mut own = stored.guests.iter().find(|guest| guest.own).cloned();
        match self.reach {
            Reach::Later => {
                return Err(Error::invalid(
                    "Google takes an answer for one time or for all of them.",
                ));
            }
            Reach::One if is_series => {
                let at = self.at.as_ref();
                let at = at.and_then(|at| instant(at, &zone(&found.zone)));
                let series = Series::new(&stored.start, &stored.end, &found.zone);
                let Some((at, series)) = at.zip(series) else {
                    return Err(Error::invalid(WHICH));
                };
                let is_there = has(ctx, &self.calendar, &event, &series, &lines, at).await?;
                let Some(shown) = series.time(at).filter(|_| is_there) else {
                    return Err(Error::conflict(
                        "This time of the series has changed meanwhile. Look at it again.",
                    ));
                };
                one = Some((at, matches!(stored.start, When::Day { .. })));
                times = shown;
                lines.clear();
            }
            // The whole series is another event at Google.
            Reach::All if !is_series => {
                let Some(series) = &found.series else {
                    return Err(Error::invalid("This event doesn't repeat."));
                };
                let version = self.series_version.as_deref();
                let whole = super::series::stored(ctx, &self.calendar, series, version).await?;
                // Whoever was only asked for one time has no more to answer.
                let whole = whole.filter(|whole| invited(Role::Owner, whole));
                let whole = whole.ok_or_else(|| {
                    Error::invalid("You are only invited to this one time of the series.")
                })?;
                own = whole.guests.iter().find(|guest| guest.own).cloned();
                times = (whole.start, whole.end);
                lines = whole.recurrence;
                event.clone_from(series);
            }
            _ => {}
        }
        let own = own.ok_or_else(|| Error::invalid(UNINVITED))?;
        let reply = Reply {
            one,
            before: (own.answer, own.note.unwrap_or_default()),
            email: own.email,
            answer: self.answer,
            note: note.to_owned(),
            start: times.0,
            end: times.1,
            lines,
        };
        let wish = Wish {
            calendar: &self.calendar,
            event,
            kind: "respond",
            version: None,
            content: Some(serde_json::to_value(reply)?),
            notify: self.notify,
        };
        queue(ctx, wish).await
    }
}

pub(super) async fn deliver(
    state: &State,
    target: &Target<'_>,
    calendar_zone: &str,
    reply: &Reply,
    steps: &mut Steps<'_>,
) -> Result<Done, Trouble> {
    // Google has surely refused the last request of this try.
    let mut is_refused = false;
    for _ in 0..TRIES {
        let there = match reply.one {
            Some(one) => instance(state, target, one, calendar_zone).await?,
            None => target.get(state).await?,
        };
        let Some(there) = there else {
            return failed(GONE);
        };
        let Some(Entry::Event(found)) = entry(&there, calendar_zone) else {
            return failed(GONE);
        };
        let stored = &found.stored;
        let Some(own) = stored.guests.iter().find(|guest| guest.own) else {
            return failed(UNINVITED);
        };
        if own.answer == reply.answer && own.note.as_deref().unwrap_or_default() == reply.note {
            return Ok(Done::with(there));
        }
        let is_same = (&stored.start, &stored.end) == (&reply.start, &reply.end)
            && stored.recurrence == reply.lines;
        if !is_same || own.email != reply.email {
            return failed(CHANGED);
        }
        // The version is that of the whole event, and others answer too. So what guards this is the
        // person's own entry, which is all that the request changes.
        if (own.answer, own.note.as_deref().unwrap_or_default())
            != (reply.before.0, reply.before.1.as_str())
        {
            return failed(CHANGED);
        }
        let version = there["etag"].as_str().unwrap_or_default();
        if !is_refused && steps.target().is_some_and(|aimed| aimed != version) {
            // An earlier try can have arrived, and then somebody has taken it back.
            return failed(UNSURE);
        }
        steps.aim(version).await?;
        let value = json!({
            "attendeesOmitted": true,
            "attendees": [{"email": own.email, "responseStatus": name(reply.answer),
                "comment": reply.note}],
        });
        let target = target.other(&found.id);
        match target.patch(state, &value, Some(version)).await {
            Ok(event) => return Ok(Done::with(event)),
            // Somebody else answered in between.
            Err(Trouble::Refused(412)) => is_refused = true,
            Err(Trouble::Refused(404 | 410)) => return failed(GONE),
            Err(trouble) => return Err(trouble),
        }
    }
    Err(Trouble::Unavailable)
}
