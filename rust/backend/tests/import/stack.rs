//! Writes the export that `deploy/test/import.sh` moves on the real stack, with
//! the settings that go with it. All of it is synthetic.
use crate::{
    content::{fixtures, workspace},
    support::KEY,
};
use serde_json::json;
use std::path::PathBuf;

/// Enough that a run can be ended in the middle of them.
const ENTRIES: i64 = 150_000;

#[test]
fn an_export_for_the_real_stack() {
    let Some(directory) = std::env::var_os("AULORA_WRITE_EXPORT").map(PathBuf::from) else {
        return;
    };
    let mut export = workspace();
    for number in 0..ENTRIES {
        let row = json!({
            "actorId": "mira", "action": "role.create", "targetId": "r1", "at": number as f64,
        });
        export.row("auditLog", &format!("stack{number:06}"), row);
    }
    let digest = export.write(&directory);
    std::fs::write(directory.join("digest"), digest).unwrap();
    let fixtures = fixtures();
    let answers: String = [
        ("AULORA_ENCRYPTION_KEY", KEY),
        ("AULORA_ENCRYPTION_KEY_VERSION", "2"),
        (
            "BETTER_AUTH_SECRET",
            fixtures["factor"]["authSecret"].as_str().unwrap(),
        ),
        ("GITHUB_CLIENT_ID", "synthetic"),
        ("GITHUB_CLIENT_SECRET", "synthetic"),
        ("AUDIT_LOG_RETENTION_DAYS", "90"),
    ]
    .iter()
    .map(|(name, value)| format!("{name}='{value}'\n"))
    .collect();
    std::fs::write(directory.join("answers"), answers).unwrap();
}
