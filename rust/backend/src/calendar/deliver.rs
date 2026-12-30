//! Brings a change of a series to Google.
//!
//! **One rule.** Aulora changes or deletes something at Google only against a version that it had
//! written down before: what the person saw, or what Google answered when Aulora made it. It never
//! takes one that it reads while it makes up for a lost answer, because somebody else can have
//! changed it by then. Whatever has no such version stays as it is, and the person hears that
//! nobody can say what became of the change. The README of `connections` has a table with every
//! request, the version that guards it, and what Google sets back with it.
//!
//! Google sets back single changes of a series without looking at their versions, and a series goes
//! with all of them. So all are compared right before such a request, also those of the new series
//! if it has to go again. What somebody changes in the moment between the two is the one thing that
//! nobody can guard.
use super::{
    repeat::{Series, rewrite::is_over},
    seen::{Seen, is_signed, is_usual, same_lines, sign},
    series::{Moves, New, Plan, Singles, Uncut, instance, is_gone, original, text},
    sync,
    wire::{Entry, Found as Read, body, entry, moment, same_time},
    write::{CHANGED, Done, GONE, Steps, Target, UNSURE, failed, holds},
};
use crate::{Result, State, connections::Trouble};
use aulora_api::calendar::{Draft, When};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Google has at most so many pages of single changes of one series for us.
const PAGES: usize = 8;
const LEFT: &str = "The series has changed, but somebody else changed single times of it meanwhile. \
     Those are still there. Look at it in Google Calendar.";
const DOUBLE: &str = "Google may have made the new series, and somebody can have changed it since. So \
     Aulora left both alone, and some times can be there twice. Look at it in Google Calendar.";
const TOO_MANY: &str = "Aulora doesn't have all times of this series that were changed on their own: \
     some are too long ago, or the calendar has too much in it. Change the series in Google Calendar.";
const REFUSED: &str = "Google doesn't take this change.";

/// The series that a change is for.
#[derive(Clone, Copy)]
struct At<'a> {
    state: &'a State,
    target: &'a Target<'a>,
    /// Of the calendar.
    zone: &'a str,
    /// Of the series, or of one of its times that was changed on its own, as the person saw it.
    version: Option<&'a str>,
}

pub(super) async fn deliver(
    state: &State,
    target: &Target<'_>,
    version: Option<&str>,
    zone: &str,
    plan: &Plan,
    steps: &mut Steps<'_>,
) -> Result<Done, Trouble> {
    let at = At {
        state,
        target,
        zone,
        version,
    };
    match plan {
        Plan::One {
            at: begins,
            whole,
            seen,
            draft,
        } => {
            let time = (*begins, *whole);
            one(at, time, seen.as_ref(), draft.as_ref(), steps).await
        }
        Plan::All { draft, moves } => all(at, draft, moves.as_ref(), steps).await,
        Plan::Gone { singles } => gone(at, singles).await,
        Plan::Later {
            at: from,
            before,
            singles,
            new,
            uncut,
        } => {
            let cut = Cutting {
                from: *from,
                before,
                singles,
                new: new.as_ref(),
                uncut: uncut.as_ref(),
            };
            later(at, &cut, steps).await
        }
    }
}

fn read(event: &Value, zone: &str) -> Option<Box<Read>> {
    match entry(event, zone) {
        Some(Entry::Event(found)) => Some(found),
        _ => None,
    }
}

impl At<'_> {
    /// The series, unless it is gone.
    async fn series(&self) -> Result<Option<Value>, Trouble> {
        let there = self.target.get(self.state).await?;
        Ok(there.filter(|series| !is_gone(series)))
    }

    fn is_seen(&self, there: &Value) -> bool {
        self.version.is_some() && self.version == there["etag"].as_str()
    }

    /// All times of the series that were changed or deleted on their own, as Google has them now.
    /// They share its ID in other calendars, and nothing else does.
    async fn singles(&self, series: &Value) -> Result<Vec<Value>, Trouble> {
        let uid = series["iCalUID"].as_str().ok_or(Trouble::Refused(400))?;
        let (mut found, mut page) = (Vec::new(), String::new());
        for _ in 0..PAGES {
            let path = format!(
                "/calendars/{}/events?iCalUID={}&showDeleted=true&maxResults=2500{page}",
                sync::encode(self.target.calendar),
                sync::encode(uid),
            );
            let mut value = sync::read(self.state, self.target.connection, &path).await?;
            if let Some(Value::Array(items)) = value.get_mut("items").map(Value::take) {
                let own = |one: &Value| one["recurringEventId"] == series["id"];
                found.extend(items.into_iter().filter(own));
            }
            match value["nextPageToken"].as_str() {
                Some(token) => page = format!("&pageToken={}", sync::encode(token)),
                None => return Ok(found),
            }
        }
        // Nobody can compare what isn't all there.
        Err(Trouble::Refused(400))
    }

    /// Why Google must not set back the single changes from this moment on. Nothing if all of them
    /// are still those of the plan.
    async fn why_not(
        &self,
        series: &Value,
        singles: &Singles,
        from: i64,
    ) -> Result<Option<&'static str>, Trouble> {
        let known: HashMap<&str, _> = singles.all.iter().map(|one| (&*one.id, one)).collect();
        let (mut same, mut unknown) = (0, false);
        for one in self.singles(series).await? {
            let Some(begins) = original(&one, self.zone) else {
                return Ok(Some(CHANGED));
            };
            if begins < from {
                continue;
            }
            match known.get(text(&one, "id").as_str()) {
                Some(own)
                    if own.version == text(&one, "etag") && own.cancelled == is_gone(&one) =>
                {
                    same += 1;
                }
                None if begins < singles.from || begins >= singles.to => unknown = true,
                _ => return Ok(Some(CHANGED)),
            }
        }
        Ok(if same != known.len() {
            Some(CHANGED)
        } else {
            unknown.then_some(TOO_MANY)
        })
    }
}

/// Changes or deletes one time.
async fn one(
    at: At<'_>,
    time: (i64, bool),
    seen: Option<&Seen>,
    draft: Option<&Draft>,
    steps: &mut Steps<'_>,
) -> Result<Done, Trouble> {
    let Some(there) = instance(at.state, at.target, time, at.zone).await? else {
        return failed(GONE);
    };
    match draft {
        None if is_gone(&there) => return Ok(Done::with(there)),
        Some(_) if is_gone(&there) => return failed(GONE),
        // We did it, and the answer got lost.
        Some(draft) if holds(&there, at.zone, draft) || is_signed(&there, steps.id()) => {
            return Ok(Done::with(there));
        }
        _ => {}
    }
    let current = text(&there, "etag");
    let version = match (seen, steps.target()) {
        // It is an event of its own, and the person saw this version of it.
        (None, _) => at.version.unwrap_or_default().to_owned(),
        // The one of the first try. If it is another one now, somebody else has changed it.
        (Some(_), Some(version)) => version.to_owned(),
        // Nobody has changed this time, so it has no version that anybody can have seen. It says
        // what the series says, and that is still the one that the person saw.
        (Some(seen), None) => {
            let series = at.series().await?.filter(|series| at.is_seen(series));
            let is_same = series.is_some_and(|series| is_usual(&there, &series))
                && read(&there, at.zone).is_some_and(|found| seen.is(&found.stored));
            if !is_same {
                return failed(CHANGED);
            }
            steps.aim(&current).await?;
            current.clone()
        }
    };
    if version != current {
        return failed(CHANGED);
    }
    let id = text(&there, "id");
    let target = at.target.other(&id);
    let done = match draft {
        Some(draft) => {
            let mut value = body(draft, true)?;
            sign(&mut value, steps.id());
            let done = target.patch(at.state, &value, Some(&version)).await;
            done.map(Done::with)
        }
        None => target.delete(at.state, Some(&version)).await.map(|()| {
            let mut gone = there;
            gone["status"] = "cancelled".into();
            Done::with(gone)
        }),
    };
    match done {
        Err(Trouble::Refused(404 | 410)) => failed(GONE),
        Err(Trouble::Refused(412)) => failed(CHANGED),
        done => done,
    }
}

/// Changes a whole series.
async fn all(
    at: At<'_>,
    draft: &Draft,
    moves: Option<&Moves>,
    steps: &Steps<'_>,
) -> Result<Done, Trouble> {
    let mut value = json!({
        "summary": draft.title,
        "description": draft.description,
        "location": draft.location,
    });
    sign(&mut value, steps.id());
    if let Some(moves) = moves {
        value["start"] = moment(&moves.start, true)?;
        value["end"] = moment(&moves.end, true)?;
        value["recurrence"] = json!(moves.lines);
        let Some(series) = at.series().await? else {
            return failed(GONE);
        };
        if at.is_seen(&series)
            && let Some(why) = at.why_not(&series, &moves.singles, i64::MIN).await?
        {
            return failed(why);
        }
    }
    let event = match at.target.patch(at.state, &value, at.version).await {
        Ok(event) => event,
        Err(Trouble::Refused(404 | 410)) => return failed(GONE),
        // Someone else changed it, or we did and the answer got lost.
        Err(Trouble::Refused(412)) => {
            let Some(event) = at.series().await? else {
                return failed(GONE);
            };
            let is_ours = is_signed(&event, steps.id());
            let is_done = has_all(&event, at.zone, draft, moves);
            match moves {
                None if is_ours || is_done => event,
                Some(_) if is_ours && is_done => event,
                // It arrived, and somebody changed it since. Which times belong to it now is
                // theirs to say.
                Some(_) if is_ours => return failed(UNSURE),
                _ => return failed(CHANGED),
            }
        }
        Err(trouble) => return Err(trouble),
    };
    if let Some(moves) = moves {
        let goes = |own: i64| !moves.keeps(at.zone, own);
        if !clean(at, &event, &moves.singles, &goes).await? {
            return failed(LEFT);
        }
    }
    Ok(Done::with(event))
}

/// Deletes a whole series, and Google deletes its single changes with it.
async fn gone(at: At<'_>, singles: &Singles) -> Result<Done, Trouble> {
    let done = || Ok(Done::Made(vec![(at.target.event.to_owned(), None)]));
    let Some(series) = at.series().await? else {
        return done();
    };
    if !at.is_seen(&series) {
        return failed(CHANGED);
    }
    if let Some(why) = at.why_not(&series, singles, i64::MIN).await? {
        return failed(why);
    }
    match at.target.delete(at.state, at.version).await {
        Ok(()) => done(),
        Err(Trouble::Refused(412)) => failed(CHANGED),
        Err(trouble) => Err(trouble),
    }
}

/// Whether a whole series is already as somebody wanted it, with the way it repeats.
fn has_all(event: &Value, zone: &str, draft: &Draft, moves: Option<&Moves>) -> bool {
    let Some(found) = read(event, zone) else {
        return false;
    };
    let stored = &found.stored;
    let (start, end) = moves.map_or((&stored.start, &stored.end), |moves| {
        (&moves.start, &moves.end)
    });
    let repeats = moves.is_none_or(|moves| {
        same_lines(&stored.recurrence, &moves.lines)
            && zone_of(&stored.start) == zone_of(&moves.start)
    });
    repeats
        && stored.is(&Draft {
            start: start.clone(),
            end: end.clone(),
            ..draft.clone()
        })
}

/// A series in another zone has other times in another half of the year.
fn zone_of(when: &When) -> Option<&str> {
    match when {
        When::Day { .. } => None,
        When::Time { zone, .. } => Some(zone),
    }
}

/// What there is to do for all times from one on.
struct Cutting<'a> {
    from: i64,
    before: &'a [String],
    singles: &'a Singles,
    new: Option<&'a New>,
    uncut: Option<&'a Uncut>,
}

impl Cutting<'_> {
    /// Whether the old series still has every time that it had. Then nothing is lost without the new
    /// one, whatever became of the cut.
    fn is_whole(&self, series: &Value, zone: &str) -> bool {
        let Some((found, uncut)) = read(series, zone).zip(self.uncut) else {
            return false;
        };
        let now = &found.stored;
        same_time(&now.start, &uncut.start)
            && same_time(&now.end, &uncut.end)
            && zone_of(&now.start) == zone_of(&uncut.start)
            && same_lines(&now.recurrence, &uncut.lines)
    }
}

/// Nobody may be left with both series, so the new one goes again, if it is surely still the one
/// that we made. `why` is why nothing came of the change.
async fn undo(
    at: At<'_>,
    next: Option<&Target<'_>>,
    steps: &mut Steps<'_>,
    why: &str,
) -> Result<Done, Trouble> {
    let Some(next) = next else {
        return failed(why);
    };
    let there = next.get(at.state).await?;
    let Some(there) = there.filter(|there| !is_gone(there)) else {
        // It was never made, or it is gone again.
        steps.forget();
        return failed(why);
    };
    let Some(made) = steps.made().map(str::to_owned) else {
        // Nobody has heard of it.
        return failed(DOUBLE);
    };
    if there["etag"] != made.as_str() {
        return failed(UNSURE);
    }
    // Its version stays the same if somebody changes one of its times alone. It had no such times
    // as we made it, so each of them is somebody's.
    if !at.singles(&there).await?.is_empty() {
        return failed(DOUBLE);
    }
    match next.delete(at.state, Some(&made)).await {
        Ok(()) => {
            steps.forget();
            failed(why)
        }
        Err(Trouble::Refused(412)) => failed(UNSURE),
        Err(trouble) => Err(trouble),
    }
}

/// Makes the series that goes on, or finds the one that an earlier try has made. An error is why
/// both have to stay as they are.
async fn go_ahead(
    at: At<'_>,
    next: &Target<'_>,
    series: &Value,
    new: &New,
    steps: &mut Steps<'_>,
) -> Result<Result<Value, &'static str>, Trouble> {
    if steps.made().is_none() {
        let mut value = go_on(series, new)?;
        sign(&mut value, steps.id());
        match next.create(at.state, &value).await? {
            Some((there, true)) => steps.has_made(&text(&there, "etag")).await?,
            // An earlier try made it, and what it was then is lost with the answer.
            Some((_, false)) => return Ok(Err(DOUBLE)),
            None => return Ok(Err(UNSURE)),
        }
    }
    // The old one only ends if all later times are surely in the new one.
    let there = next.get(at.state).await?;
    let there = there.filter(|there| steps.made() == there["etag"].as_str() && !is_gone(there));
    Ok(there.ok_or(UNSURE))
}

/// Ends a series before one of its times, and lets the new one go on.
async fn later(at: At<'_>, cut: &Cutting<'_>, steps: &mut Steps<'_>) -> Result<Done, Trouble> {
    // An earlier try can have cut the old one, and nobody has heard of it.
    let was_cutting = steps.is_cutting();
    let next = cut.new.map(|new| at.target.other(&new.id));
    let Some(series) = at.series().await? else {
        // If the old one was cut before it went, then the new one is all that is left.
        if next.is_some() && steps.is_cutting() {
            return failed(UNSURE);
        }
        return undo(at, next.as_ref(), steps, GONE).await;
    };
    let is_cut = read(&series, at.zone).is_some_and(|found| {
        let stored = &found.stored;
        let own = Series::new(&stored.start, &stored.end, at.zone);
        own.is_some_and(|own| is_over(&own, &stored.recurrence, cut.from))
    });
    let is_ours = is_signed(&series, steps.id());
    let mut out = Vec::new();
    let series = if at.is_seen(&series) {
        if let Some(why) = at.why_not(&series, cut.singles, cut.from).await? {
            return undo(at, next.as_ref(), steps, why).await;
        }
        if let Some((next, new)) = next.as_ref().zip(cut.new) {
            match go_ahead(at, next, &series, new, steps).await? {
                Ok(there) => out.push(there),
                Err(why) => return failed(why),
            }
        }
        steps.cut().await?;
        let mut value = json!({ "recurrence": cut.before });
        sign(&mut value, steps.id());
        match at.target.patch(at.state, &value, at.version).await {
            Ok(series) => series,
            // It is another one since a moment ago. The next try finds out what the earlier one did.
            Err(Trouble::Refused(404 | 410 | 412)) if was_cutting => {
                return Err(Trouble::Unavailable);
            }
            // So it wasn't cut.
            Err(Trouble::Refused(status)) => {
                let why = match status {
                    404 | 410 => GONE,
                    412 => CHANGED,
                    _ => REFUSED,
                };
                return undo(at, next.as_ref(), steps, why).await;
            }
            Err(trouble) => return Err(trouble),
        }
    } else if is_cut && (is_ours || next.is_none()) {
        // We did it, and the answer got lost. If the new one is gone too, somebody wanted that.
        if let Some(next) = &next {
            let there = next.get(at.state).await?;
            out.extend(there.filter(|there| !is_gone(there)));
        }
        series
    } else if was_cutting && !cut.is_whole(&series, at.zone) {
        // It can have been cut and then changed, by somebody else or by another change of ours. Then
        // the new one has times that nobody else has.
        return failed(UNSURE);
    } else {
        // The old one goes on, so the new one is one too many.
        return undo(at, next.as_ref(), steps, CHANGED).await;
    };
    let goes = |own: i64| own >= cut.from;
    if !clean(at, &series, cut.singles, &goes).await? {
        return failed(LEFT);
    }
    out.push(series);
    let events = out
        .into_iter()
        .map(|event| (text(&event, "id"), Some(event)));
    Ok(Done::Made(events.collect()))
}

/// Removes the single changes that belong to no time of the series any more, if Google hasn't, and
/// if they are still those of the plan. `series` is how our change left it: as soon as it is
/// another one, nothing more is removed. Says whether none is left.
async fn clean(
    at: At<'_>,
    series: &Value,
    singles: &Singles,
    goes: &(dyn Fn(i64) -> bool + Sync),
) -> Result<bool, Trouble> {
    let Some(ours) = read(series, at.zone) else {
        return Ok(false);
    };
    let mut left = at.singles(series).await?;
    left.retain(|one| !is_gone(one) && original(one, at.zone).is_some_and(goes));
    let mut is_clean = true;
    for one in left {
        let id = text(&one, "id");
        let known = singles.all.iter().find(|known| known.id == id);
        let version = known.map(|known| known.version.as_str());
        if version.is_none() || version != one["etag"].as_str() {
            is_clean = false;
            continue;
        }
        let now = at.series().await?;
        let now = now.and_then(|now| read(&now, at.zone));
        let is_ours = now.is_some_and(|now| {
            same_time(&now.stored.start, &ours.stored.start)
                && zone_of(&now.stored.start) == zone_of(&ours.stored.start)
                && same_lines(&now.stored.recurrence, &ours.stored.recurrence)
        });
        if !is_ours {
            return Ok(false);
        }
        match at.target.other(&id).delete(at.state, version).await {
            Ok(()) => {}
            Err(Trouble::Refused(412)) => is_clean = false,
            Err(trouble) => return Err(trouble),
        }
    }
    Ok(is_clean)
}

/// Everything that a series says besides its times and what somebody changed. Guests are asked
/// again, because Google takes no answer from anybody else.
fn go_on(series: &Value, new: &New) -> Result<Value> {
    const SAME: [&str; 11] = [
        "colorId",
        "visibility",
        "transparency",
        "reminders",
        "guestsCanInviteOthers",
        "guestsCanModify",
        "guestsCanSeeOtherGuests",
        "anyoneCanAddSelf",
        "source",
        "attachments",
        "status",
    ];
    const GUEST: [&str; 5] = [
        "email",
        "displayName",
        "optional",
        "additionalGuests",
        "resource",
    ];
    let pick = |from: &Value, names: &[&str]| {
        let kept = names.iter().filter(|name| !from[**name].is_null());
        let kept = kept.map(|name| ((*name).to_owned(), from[*name].clone()));
        Value::Object(kept.collect())
    };
    let mut value = pick(series, &SAME);
    let changed = body(&new.draft, false)?;
    for (name, part) in changed.as_object().into_iter().flatten() {
        value[name.as_str()] = part.clone();
    }
    value["recurrence"] = json!(new.lines);
    if let Some(guests) = series["attendees"].as_array() {
        let guests = guests.iter().map(|guest| {
            let mut kept = pick(guest, &GUEST);
            if guest["self"] == true {
                kept["responseStatus"] = guest["responseStatus"].clone();
            }
            kept
        });
        value["attendees"] = guests.collect();
    }
    let conference = &series["conferenceData"];
    if conference["conferenceSolution"]["key"]["type"] == "hangoutsMeet" {
        // Google warns of one meeting room for two events.
        value["conferenceData"] = json!({"createRequest": {
            "requestId": new.id, "conferenceSolutionKey": {"type": "hangoutsMeet"}}});
    } else if !conference.is_null() {
        value["conferenceData"] = conference.clone();
    }
    Ok(value)
}
