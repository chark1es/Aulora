//! What the histories actually reached, so that a simulation that stops
//! exercising something fails instead of passing quietly.

use crate::common::*;
use std::{collections::BTreeMap, sync::Mutex};

pub static REACHED: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

pub async fn count(world: &World) {
    let status = world.status().await;
    let mut seen = vec![format!("ended {:?}", status.state)];
    seen.extend(
        status
            .gaps
            .iter()
            .map(|gap| format!("{} {}", gap.reason, gap.detail)),
    );
    seen.extend(status.owed.iter().map(|(kind, ..)| format!("owed {kind}")));
    seen.extend(
        world
            .session_states()
            .await
            .into_iter()
            .map(|s| format!("session {s}")),
    );
    if let Some(copy) = &status.copy {
        seen.push(format!("copy delivered: {}", copy.delivered));
    }
    if status.gaps.iter().any(|g| g.reviewed) {
        seen.push("reviewed".into());
    }
    let delivered = "SELECT count(*) FROM drive_divergences
                     WHERE link_id=$1 AND closed_at IS NOT NULL";
    if world.count(delivered).await > 0 {
        seen.push("resolution delivered".into());
    }
    if !status.captures.is_empty() {
        seen.push("captured".into());
    }
    let chained = "SELECT count(*) FROM drive_captures WHERE link_id=$1 AND after_revision>0";
    if world.count(chained).await > 0 {
        seen.push("captured in proven order".into());
    }
    seen.extend(status.pins.kept.iter().map(|(_, why)| format!("pin {why}")));
    if !world.fake.aulora_writes(&world.drive_file).is_empty() {
        seen.push("Aulora committed".into());
    }
    let resumed = "SELECT count(*) FROM drive_sessions WHERE link_id=$1 AND resumes>0";
    if world.count(resumed).await > 0 {
        seen.push("resumed".into());
    }
    seen.sort();
    seen.dedup();
    let mut reached = REACHED.lock().unwrap();
    for what in seen {
        *reached.entry(what).or_default() += 1;
    }
}
