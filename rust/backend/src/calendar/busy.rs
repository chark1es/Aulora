//! Calendars that only say when somebody is busy. Google has no sync token for that, so the
//! times of the coming months are asked for again and again, and stored as they are.
use super::{
    DAY_MS,
    sync::{Pull, google, unshared},
};
use crate::{
    Request, Result, Run,
    connections::{Access, GOOGLE_API, Trouble, personal},
};
use aulora_api::{Id, calendar::Role};
use jiff::Timestamp;
use serde_json::{Value, json};

/// Nobody hears of a change earlier. Google can't be asked to tell.
const EVERY_MS: i64 = 30 * 60 * 1000;
/// As far back, and in steps as long as the longest view. Google doesn't say how long a
/// question may be.
const PAST_MS: i64 = 31 * DAY_MS;
const STEP_MS: i64 = 62 * DAY_MS;
const STEPS: i64 = 3;
/// Whoever owns the calendar decides how many there are.
const MOST: usize = 4_000;

/// What Google said of one stretch, or why not.
fn busy(value: &Value, calendar: &str) -> Result<Vec<(i64, i64)>, Trouble> {
    let found = &value["calendars"][calendar];
    if let Some(problem) = found["errors"].get(0) {
        return Err(match problem["reason"].as_str() {
            Some("notFound") => Trouble::Refused(404),
            _ => Trouble::Unavailable,
        });
    }
    let time = |value: &Value| {
        let at: Timestamp = value.as_str()?.parse().ok()?;
        Some(at.as_millisecond())
    };
    let times = found["busy"].as_array().ok_or(Trouble::Unanswered)?;
    Ok(times
        .iter()
        .filter_map(|one| Some((time(&one["start"])?, time(&one["end"])?)))
        .filter(|(from, to)| from < to)
        .collect())
}

/// Puts together what touches, such as one that goes over the end of a stretch. Returns also
/// until when nothing is missing.
fn together(mut all: Vec<(i64, i64)>, until: i64, most: usize) -> (Vec<(i64, i64)>, i64) {
    all.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (from, to) in all {
        let full = out.len() == most;
        match out.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ if full => return (out, from),
            _ => out.push((from, to)),
        }
    }
    (out, until)
}

/// One calendar, as its job found it.
pub(super) struct Of<'a> {
    pub connection: &'a Id,
    pub owner: &'a Id,
    pub external: &'a str,
}

pub(super) async fn read(run: &Run, pull: &Pull, of: Of<'_>) -> Result<()> {
    let state = &run.state;
    let url = format!("{GOOGLE_API}/calendar/v3/freeBusy");
    let since = state.now().div_euclid(DAY_MS) * DAY_MS - PAST_MS;
    let mut all = Vec::new();
    for step in 0..STEPS {
        let from = since + step * STEP_MS;
        let time = |at: i64| Timestamp::from_millisecond(at).map_err(anyhow::Error::from);
        let question = json!({
            "timeMin": time(from)?.to_string(), "timeMax": time(from + STEP_MS)?.to_string(),
            "items": [{"id": of.external}],
        })
        .to_string();
        let answer = google(state, of.connection, Access::Read, || {
            Request::post(&url, "application/json", question.clone())
        });
        let found = match answer.await {
            Ok(answer) => answer.json().and_then(|value| busy(&value, of.external)),
            Err(trouble) => Err(trouble),
        };
        match found {
            Ok(found) => all.extend(found),
            Err(Trouble::Refused(403 | 404)) => {
                let role = Role::FreeBusy;
                return unshared(run, &pull.calendar, of.connection, of.owner, role).await;
            }
            Err(trouble) => return trouble.for_job(),
        }
    }
    let (times, until) = together(all, since + STEPS * STEP_MS, MOST);
    let (starts, ends): (Vec<i64>, Vec<i64>) = times.iter().copied().unzip();

    let mut ctx = run.begin().await?;
    let now = ctx.now;
    let id = pull.calendar.as_str();
    // It can have been turned off, or be more than this by now.
    let known: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT c.busy_until FROM calendars c JOIN connections n ON n.id = c.connection_id
         WHERE c.id = $1 AND c.selected AND c.role = 'free_busy' AND n.tokens IS NOT NULL
         FOR NO KEY UPDATE OF c FOR SHARE OF n",
    )
    .bind(id)
    .fetch_optional(ctx.db())
    .await?;
    let Some(known) = known else { return Ok(()) };
    let before: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT starts_at, ends_at FROM calendar_busy WHERE calendar_id = $1 ORDER BY starts_at",
    )
    .bind(id)
    .fetch_all(ctx.db())
    .await?;
    if before != times {
        sqlx::query("DELETE FROM calendar_busy WHERE calendar_id = $1")
            .bind(id)
            .execute(ctx.db())
            .await?;
        sqlx::query(
            "INSERT INTO calendar_busy (calendar_id, starts_at, ends_at)
             SELECT $1::text, * FROM unnest($2::bigint[], $3::bigint[])",
        )
        .bind(id)
        .bind(starts)
        .bind(ends)
        .execute(ctx.db())
        .await?;
    }
    sqlx::query(
        "UPDATE calendars SET since = $2, busy_until = $3, synced_at = $4, due_at = $5,
            refused_role = NULL WHERE id = $1",
    )
    .bind(id)
    .bind(since)
    .bind(until)
    .bind(now)
    .bind(now + EVERY_MS)
    .execute(ctx.db())
    .await?;
    if before != times || known.is_none() {
        let data = json!({"calendar": pull.calendar});
        ctx.emit(personal(of.owner), "calendar", data);
    }
    ctx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_that_touch_are_one() {
        let all = vec![(50, 60), (10, 20), (15, 30), (30, 40), (52, 55)];
        assert_eq!(together(all, 99, 9), (vec![(10, 40), (50, 60)], 99));
    }

    #[test]
    fn too_many_end_where_the_first_is_missing() {
        let all = vec![(10, 20), (30, 40), (35, 45), (50, 60), (70, 80)];
        assert_eq!(together(all, 99, 2), (vec![(10, 20), (30, 45)], 50));
    }

    #[test]
    fn a_problem_with_a_calendar_is_no_free_time() {
        let answer = |of: Value| json!({"calendars": {"boss@example.com": of}});
        let read = |of: Value| busy(&answer(of), "boss@example.com");
        let gone = read(json!({"errors": [{"domain": "global", "reason": "notFound"}]}));
        assert!(matches!(gone, Err(Trouble::Refused(404))));
        let later = read(json!({"errors": [{"reason": "internalError"}], "busy": []}));
        assert!(matches!(later, Err(Trouble::Unavailable)));
        assert!(busy(&json!({"calendars": {}}), "boss@example.com").is_err());
        let found = read(json!({"busy": [
            {"start": "2027-01-15T08:00:00Z", "end": "2027-01-15T10:00:00+01:00"}]}));
        assert_eq!(found.unwrap(), [(1_800_000_000_000, 1_800_003_600_000)]);
    }
}
