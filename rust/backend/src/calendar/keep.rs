//! How much of a calendar is stored. Whoever may write to it decides what is in it for everyone
//! who shows it, so it has a limit, which nobody reaches with the events of a life.
//!
//! Over it, the events nearest to today stay, and the calendar remembers between which two
//! moments nothing is missing. What Google sends of others isn't stored. Google never says
//! again what was left out, so a limited calendar is read anew once a week: today moves on, and
//! somebody may have cleaned it up.
use super::{DAY_MS, sync::PAST_MS, wire::Found};
use crate::{Ctx, Result};

/// Google has no date that is further from 1970, in milliseconds.
pub(super) const FAR: i64 = 400_000_000_000_000;
const AGAIN_MS: i64 = 7 * DAY_MS;

/// Single events, and changed or cancelled times of series.
const SINGLE: (i64, i64) = (16_000, 48 * 1024 * 1024);
/// An answer looks at 2,000 of them.
const SERIES: (i64, i64) = (4_000, 16 * 1024 * 1024);

/// From when to when everything is stored. Neither end is part of it.
pub(super) type Window = (i64, i64);

/// Whether a limited calendar stores this. The number of series is limited, but not when they
/// begin, because most of them go on until today.
pub(super) fn holds(window: Window, found: &Found) -> bool {
    !found.stored.recurrence.is_empty()
        || (found.starts_at < window.1 && found.ends_at > window.0)
        // A time that moved away is missing where it was.
        || found.original_at.is_some_and(|at| holds_moment(window, at))
}

pub(super) fn holds_moment((from, to): Window, at: i64) -> bool {
    from < at && at < to
}

/// Whether to read everything anew. `since` is a year before the last time.
pub(super) fn is_due(window: Option<Window>, since: Option<i64>, now: i64) -> bool {
    window.is_some() && since.is_none_or(|since| now - since >= PAST_MS + AGAIN_MS)
}

/// Removes the single events that are furthest from now, and says how far the nearest of them
/// is. Those that go on now are at 0, where only their number can decide.
const PRUNE_SINGLE: &str = "WITH ranked AS (
        SELECT external_id, far, row_number() OVER near AS place, sum(size) OVER near AS bytes
        FROM (SELECT external_id,
                least(CASE WHEN starts_at IS NOT NULL
                    THEN greatest(starts_at - $2::bigint, $2::bigint - ends_at, 0) END,
                    abs(original_at - $2::bigint)) AS far,
                octet_length(details) + octet_length(version) + octet_length(external_id)
                    + octet_length(coalesce(series_id, '')) + 200 AS size
            FROM calendar_events WHERE calendar_id = $1 AND NOT recurring
                AND ($5::text IS NULL OR run = $5)) e
        WINDOW near AS (ORDER BY far, external_id)),
     cut AS (SELECT min(far) AS far FROM ranked WHERE place > $3::bigint OR bytes > $4::bigint),
     gone AS (DELETE FROM calendar_events e USING ranked r, cut
        WHERE e.calendar_id = $1 AND e.external_id = r.external_id
            AND (r.place > $3::bigint OR r.bytes > $4::bigint
                OR (r.far >= cut.far AND r.far > 0)))
     SELECT far FROM cut";
/// Of the series, those stay that began last, and then those that begin next.
const PRUNE_SERIES: &str = "WITH ranked AS (
        SELECT external_id, row_number() OVER near AS place, sum(size) OVER near AS bytes
        FROM (SELECT external_id, starts_at,
                octet_length(details) + octet_length(version) + octet_length(external_id) + 200
                    AS size
            FROM calendar_events WHERE calendar_id = $1 AND recurring
                AND ($5::text IS NULL OR run = $5)) e
        WINDOW near AS (ORDER BY greatest(starts_at - $2::bigint, 0), starts_at DESC, external_id))
     DELETE FROM calendar_events e USING ranked r
     WHERE e.calendar_id = $1 AND e.external_id = r.external_id
        AND (r.place > $3::bigint OR r.bytes > $4::bigint)";

/// Brings a calendar back to its limits. Needs its row to be locked. While a full read goes on,
/// only what it brought counts. What was there before is within the limits too, and goes at its
/// end.
pub(super) async fn prune(ctx: &mut Ctx, calendar: &str, full_run: Option<&str>) -> Result<()> {
    let now = ctx.now;
    let nearest: Option<i64> = sqlx::query_scalar(PRUNE_SINGLE)
        .bind(calendar)
        .bind(now)
        .bind(SINGLE.0)
        .bind(SINGLE.1)
        .bind(full_run)
        .fetch_one(ctx.db())
        .await?;
    let series = sqlx::query(PRUNE_SERIES)
        .bind(calendar)
        .bind(now)
        .bind(SERIES.0)
        .bind(SERIES.1)
        .bind(full_run)
        .execute(ctx.db())
        .await?;
    if nearest.is_none() && series.rows_affected() == 0 {
        return Ok(());
    }
    let far = nearest.unwrap_or(FAR);
    // It only gets smaller, until everything is read anew.
    sqlx::query(
        "UPDATE calendars SET limited = true, kept_from = greatest(kept_from, $2),
            kept_to = least(kept_to, $3) WHERE id = $1",
    )
    .bind(calendar)
    .bind(now.saturating_sub(far))
    .bind(now.saturating_add(far))
    .execute(ctx.db())
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limited_calendar_is_read_anew_once_a_week() {
        let since = Some(1_000);
        let read_at = 1_000 + PAST_MS;
        let window = Some((0, 1));
        assert!(!is_due(window, since, read_at + AGAIN_MS - 1));
        assert!(is_due(window, since, read_at + AGAIN_MS));
        // One that fits never is.
        assert!(!is_due(None, since, read_at + 100 * AGAIN_MS));
    }

    #[test]
    fn neither_end_is_kept() {
        let held = [9, 10, 11, 19, 20].map(|at| holds_moment((10, 20), at));
        assert_eq!(held, [false, false, true, true, false]);
    }
}
