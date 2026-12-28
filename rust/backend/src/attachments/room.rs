//! The quota that an owner sets, for uploads and for versions of files together. The
//! views `storage_used` and `storage_deleted` say what counts.
use super::sweep::GRACE_MS;
use crate::{Result, administration, operations};
use sqlx::PgConnection;

const HOUR_MS: i64 = 60 * 60 * 1000;
/// Deleted bytes below this are never worth a warning.
const WORTH_SAYING: i64 = 1024 * 1024 * 1024;

pub(crate) const FULL: &str = "There is no room for this file: the server's storage has reached \
                               the limit that an owner set. An owner can raise it.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stored {
    pub used: i64,
    /// Gone for everybody, and still in the bucket for some days.
    pub deleted: i64,
    /// Since when the oldest of it is deleted. 0 if it goes with the next run.
    since: i64,
}

pub(crate) async fn stored(db: &mut PgConnection) -> Result<Stored> {
    // One statement, so that nothing is seen on both sides or on none.
    let (used, deleted, since) = sqlx::query_as::<_, (i64, i64, i64)>(
        "SELECT (SELECT coalesce(sum(bytes), 0)::bigint FROM storage_used),
            coalesce(sum(bytes), 0)::bigint, coalesce(min(coalesce(since, 0)), 0)
         FROM storage_deleted",
    )
    .fetch_one(db)
    .await?;
    Ok(Stored {
        used,
        deleted,
        since,
    })
}

/// For everybody, so without the operator's commands.
const STAYS: &str = "There is no room for new files right now. Deleted files still take more space \
                     than the limit that an owner set, and they stay until the server's operator \
                     finishes a restore. An owner can raise the limit.";

/// When the first deleted bytes leave the bucket.
fn free_in(since: i64, now: i64) -> String {
    let left = (since + GRACE_MS - now).max(0).unsigned_abs();
    match left.div_ceil(HOUR_MS.unsigned_abs()) {
        0 | 1 => "within the next two hours".into(),
        hours @ 2..48 => format!("in about {hours} hours"),
        hours => format!("in about {} days", hours / 24),
    }
}

/// Why this many bytes more don't fit, or `None` if they do. Reserve them in the same
/// transaction: until it ends, everybody else who asks waits, or starts again if they
/// run at `SERIALIZABLE`. Without a quota nobody waits and nothing is added up.
///
/// **Two bounds.** What is in use stays within the quota, and deleting makes room at
/// once. But nothing is taken while the deleted bytes are more than the quota. So the
/// bucket never holds more than twice the quota, however often somebody uploads and
/// deletes.
pub(crate) async fn refusal(db: &mut PgConnection, bytes: i64, now: i64) -> Result<Option<String>> {
    let Some(quota) = administration::hold_quota(&mut *db).await? else {
        return Ok(None);
    };
    let stored = stored(db).await?;
    if stored.used.saturating_add(bytes) > quota {
        return Ok(Some(FULL.into()));
    }
    if stored.deleted <= quota {
        return Ok(None);
    }
    if operations::objects_stay(db).await? {
        return Ok(Some(STAYS.into()));
    }
    Ok(Some(format!(
        "There is no room for new files right now. Deleted files still take more space than \
         the limit that an owner set. They are removed for good after {} days, and the first \
         of that space becomes free {}.",
        GRACE_MS / (24 * HOUR_MS),
        free_in(stored.since, now)
    )))
}

/// What an operator should know about deleted files, if anything. `stay` is what
/// [`operations::objects_stay`] says.
pub(crate) fn warning(stored: &Stored, quota: i64, now: i64, stay: bool) -> Option<String> {
    let gigabytes = |bytes: i64| format!("{:.1} GiB", bytes as f64 / (1_i64 << 30) as f64);
    let first = if stay {
        "None of it goes before `auloractl go-live` and `auloractl restore --forget`".to_owned()
    } else {
        format!(
            "The first of it becomes free {}",
            free_in(stored.since, now)
        )
    };
    if quota > 0 && stored.deleted > quota {
        return Some(format!(
            "deleted files still take {}, more than the storage limit, so nobody can upload. \
             {first}",
            gigabytes(stored.deleted)
        ));
    }
    let much = stored.deleted > stored.used && stored.deleted > WORTH_SAYING;
    (quota == 0 && much).then(|| {
        format!(
            "deleted files still take {}, more than the {} in use. {first}. An owner can set a storage limit, which bounds both",
            gigabytes(stored.deleted),
            gigabytes(stored.used)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warning_needs_a_reason() {
        const GIB: i64 = 1 << 30;
        let (now, day) = (100 * GRACE_MS, 24 * HOUR_MS);
        let of = |used, deleted, quota| {
            let since = now - 2 * day;
            let stored = Stored {
                used,
                deleted,
                since,
            };
            warning(&stored, quota, now, false)
        };
        let said = of(GIB, 3 * GIB, 0).unwrap();
        assert!(
            said.contains("3.0 GiB, more than the 1.0 GiB in use"),
            "{said}"
        );
        assert!(said.contains("in about 5 days"), "{said}");
        let stored = Stored {
            used: 0,
            deleted: 3 * GIB,
            since: 0,
        };
        let said = warning(&stored, 2 * GIB, now, true).unwrap();
        assert!(
            said.contains("--forget") && !said.contains("hours"),
            "{said}"
        );
        // Little, or less than what is in use.
        assert_eq!(of(0, GIB, 0), None);
        assert_eq!(of(4 * GIB, 3 * GIB, 0), None);
        // With a limit it matters when uploads are refused.
        assert_eq!(of(0, 3 * GIB, 3 * GIB), None);
        assert!(
            of(0, 3 * GIB, 2 * GIB)
                .unwrap()
                .contains("nobody can upload")
        );
    }

    #[test]
    fn it_says_from_when_there_is_room() {
        let now = 100 * GRACE_MS;
        for (left, words) in [
            (-HOUR_MS, "within the next two hours"),
            (HOUR_MS, "within the next two hours"),
            (5 * HOUR_MS - 1, "in about 5 hours"),
            (48 * HOUR_MS, "in about 2 days"),
        ] {
            assert_eq!(free_in(now - GRACE_MS + left, now), words);
        }
        assert_eq!(free_in(0, now), "within the next two hours");
    }
}
