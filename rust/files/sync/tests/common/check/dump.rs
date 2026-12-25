//! Everything behind a failure, when one seed is replayed.

use crate::common::World;

pub async fn dump(world: &World) {
    for write in world.fake.state().history.iter() {
        eprintln!("write {write:?}");
    }
    eprintln!("disclosed {:?}", world.fake.state().disclosed);
    eprintln!("now {}", world.clock.now());
    eprintln!("logs {:?}", world.fake.state().logs);
    for query in [
        "SELECT concat_ws(' ', seq, source, revision_id, md5, version, operation, at)
         FROM drive_observations WHERE link_id=$1 ORDER BY seq",
        "SELECT concat_ws(' ', operation, phase, base_drive_revision, first_sent_seq, last_sent_seq,
           base_version, completed_version, may_have_written, reply, session_id)
         FROM drive_pushes WHERE link_id=$1",
        "SELECT concat_ws(' ', id, state, operation, md5, boundary_drive_revision, floor_seq, retired)
         FROM drive_sessions WHERE link_id=$1",
        "SELECT concat_ws(' ', kind, subject, detail, at, closed_at, settled, inspected,
           look_at)
         FROM drive_owed WHERE link_id=$1",
        "SELECT concat_ws(' ', state, reason, at, closed_at) FROM drive_halts WHERE link_id=$1",
        "SELECT concat_ws(' ', reason, detail, revision_id, operation, at) FROM drive_gaps WHERE link_id=$1",
        "SELECT concat_ws(' ', pair_drive_revision, pair_version, pair_revision,
           generation, worker, lease_until) FROM drive_links WHERE id=$1",
        "SELECT concat_ws(' ', id, kind, state, operation, not_before, deadline, retries, asked, why,
           revision_id)
         FROM drive_jobs WHERE link_id=$1 ORDER BY id",
        "SELECT concat_ws(' ', revision_id, first_seq, modified_time, linked, imported,
           attributed_to, candidate_of, held, lost, tries, look_at, annotation)
         FROM drive_revisions WHERE link_id=$1",
        "SELECT concat_ws(' ', revision_id, branch, base_revision, after_revision, captured,
           placement, at) FROM drive_captures WHERE link_id=$1",
        "SELECT concat_ws(' ', revision_id, state, reason, answer, operation, writer, counted,
           asked, at, settled_at, gone_at) FROM drive_pins WHERE link_id=$1",
    ] {
        eprintln!("--- {}", &query[..60]);
        for row in world.texts(query).await {
            eprintln!("{row}");
        }
    }
}
