//! What is still open on a link, and its end.

use crate::Error;
use sqlx::PgConnection;

/// What is still open on a link. Shown before it is ended, and handed back with that.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ending {
    /// Drive does not have the newest version from Aulora.
    pub unsent: bool,
    /// An upload may still arrive, or waits for its review. Afterwards nobody asks.
    pub uncertain: bool,
    /// Drive has a version that Aulora has not fetched.
    pub missing: bool,
    /// Both sides changed, and nobody has decided yet.
    pub conflict: bool,
    /// There is a conflicted copy in Drive. It stays, and so does who can see it.
    pub copy: bool,
}

impl Ending {
    /// Whether something is open now that is not in `seen`. What is done by now
    /// needs no second look.
    pub(crate) fn beyond(self, seen: Self) -> bool {
        (self.unsent && !seen.unsent)
            || (self.uncertain && !seen.uncertain)
            || (self.missing && !seen.missing)
            || (self.conflict && !seen.conflict)
            || (self.copy && !seen.copy)
    }
}

/// A link's and its copy's together. During a conflict Aulora's newest version is one
/// side of it, and not a save that is merely late.
pub(crate) async fn ending(db: &mut PgConnection, link: &str) -> Result<Ending, Error> {
    let (unsent, uncertain, missing, conflict, copy) =
        sqlx::query_as::<_, (bool, bool, bool, bool, bool)>(
            "WITH own AS (SELECT id FROM drive_links WHERE id=$1 OR copy_of=$1)
             SELECT h.revision_id<>coalesce(d.delivered,l.pair_revision),
               EXISTS (SELECT FROM drive_sessions s WHERE s.link_id IN (SELECT id FROM own)
                 AND s.state IN ('active','outstanding')),
               EXISTS (SELECT FROM drive_owed o WHERE o.link_id IN (SELECT id FROM own)
                 AND o.closed_at IS NULL AND o.kind NOT IN ('delivery','contradiction')),
               EXISTS (SELECT FROM drive_divergences e JOIN file_conflicts c ON c.id=e.conflict_id
                 WHERE e.link_id IN (SELECT id FROM own) AND e.closed_at IS NULL
                 AND c.resolved_by IS NULL),
               EXISTS (SELECT FROM drive_copies k WHERE k.link_id=l.id
                 AND k.created_at IS NOT NULL)
             FROM drive_links l JOIN file_heads h USING (file_id)
             LEFT JOIN drive_divergences d ON d.link_id=l.id AND d.closed_at IS NULL
             WHERE l.id=$1",
        )
        .bind(link)
        .fetch_one(db)
        .await?;
    Ok(Ending {
        unsent: unsent && !conflict,
        uncertain,
        missing,
        conflict,
        copy,
    })
}

/// Mark them, and let go of what was to be done for them: all but notices, and the
/// pushes that still have to be judged. The caller holds the links.
pub(crate) async fn end_links(
    db: &mut PgConnection,
    links: &[String],
    member: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_links SET ended_at=$2, ended_by=$3 WHERE id=ANY($1)")
        .bind(links)
        .bind(at)
        .bind(member)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "UPDATE drive_jobs j SET state='done' WHERE state IN ('queued','paused')
         AND link_id=ANY($1) AND kind<>'notify' AND NOT EXISTS (SELECT FROM drive_pushes p
           WHERE p.operation=j.operation AND p.phase IN ('sending','completed'))",
    )
    .bind(links)
    .execute(db)
    .await?;
    Ok(())
}

/// What links that have ended still hold, with the file: nothing of theirs is sent, inspected or
/// captured any more, and a conflict keeps its versions by itself. A push that still has to be
/// judged comes first.
pub(crate) async fn held_by_ended(db: &mut PgConnection) -> Result<Vec<(String, String)>, Error> {
    Ok(sqlx::query_as(
        "SELECT DISTINCT v.file_id, h.holder FROM file_holds h
         JOIN file_revisions v ON v.id=h.revision_id JOIN drive_links l ON l.file_id=v.file_id
         WHERE l.ended_at IS NOT NULL AND (h.holder IN (l.id, 'copy:'||l.id)
           OR EXISTS (SELECT FROM drive_pushes p WHERE p.link_id=l.id AND p.operation=h.holder)
           OR EXISTS (SELECT FROM drive_divergences d
             WHERE d.link_id=l.id AND 'delivery:'||d.id=h.holder))
         AND NOT EXISTS (SELECT FROM drive_jobs j WHERE j.link_id=l.id AND j.kind='push'
           AND j.state='queued') ORDER BY 1,2",
    )
    .fetch_all(db)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_nobody_has_seen_needs_another_look() {
        let none = Ending::default();
        let one = |set: fn(&mut Ending)| {
            let mut one = none;
            set(&mut one);
            one
        };
        let all = [
            one(|it| it.unsent = true),
            one(|it| it.uncertain = true),
            one(|it| it.missing = true),
            one(|it| it.conflict = true),
            one(|it| it.copy = true),
        ];
        for (at, now) in all.into_iter().enumerate() {
            assert!(now.beyond(none), "{now:?}");
            assert!(!none.beyond(now), "it is done by now: {now:?}");
            for (other, seen) in all.into_iter().enumerate() {
                assert_eq!(now.beyond(seen), at != other, "{now:?} {seen:?}");
            }
        }
    }
}
