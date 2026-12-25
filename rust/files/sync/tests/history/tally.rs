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
            .map(|(reason, detail)| format!("{reason} {detail}")),
    );
    seen.extend(status.owed.iter().map(|(kind, ..)| format!("owed {kind}")));
    seen.extend(
        world
            .session_states()
            .await
            .into_iter()
            .map(|s| format!("session {s}")),
    );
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
