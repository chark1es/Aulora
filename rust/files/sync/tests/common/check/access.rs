//! Who may see a conflicted copy, judged against the original.

use super::Check;
use crate::common::World;

/// Whoever lost the original loses its copy. The fake judges what is given and sent
/// in between. Here: once Aulora has been shown it, either the look is still to
/// come, and nothing is sent before, or the copy is held back and its holder has
/// been told. `at_the_end` there has been time for every look.
pub(super) async fn nobody_sees_more(world: &World, at_the_end: bool) -> Check {
    let exposed = world.fake.exposures();
    for seen in exposed.iter().filter(|e| e.told.is_some()) {
        let excused: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM drive_copies c JOIN drive_links l ON l.id=c.copy_link
               JOIN drive_grants g ON g.id=l.grant_id WHERE c.drive_file=$1
               AND (c.withheld IS NOT NULL OR g.revoked OR drive_state(l.id)='stopped'
                 OR EXISTS (SELECT FROM drive_halts h WHERE h.link_id=l.id
                   AND h.closed_at IS NULL AND h.reason LIKE 'pick this file again%')
                 OR (NOT $3 AND (c.look_at<=$2 OR c.tries>0 OR EXISTS (SELECT FROM drive_jobs j
                   WHERE j.state='queued' AND (j.kind='drain'
                     OR (j.link_id=l.id AND j.kind='share')))))))",
        )
        .bind(&seen.copy)
        .bind(world.clock.now())
        .bind(at_the_end)
        .fetch_one(&world.base.pool)
        .await
        .unwrap();
        ensure!(
            excused,
            "{} still sees a copy after losing the original",
            seen.who
        );
    }
    Ok(())
}
