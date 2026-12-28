//! Files a 2.0 client reads after it replaces this one, and the recovery export.
//!
//! `migration/v1` lives in the app data directory, which 2.0 keeps because it
//! has the same bundle identifier. `docs/rust-redesign/client-handoff.md` is the
//! contract. The webview supplies the content; this module owns every path.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

/// Writes replace a whole file, so two at once must not share a temporary name.
static WRITES: Mutex<()> = Mutex::new(());

/// Unknown fields are refused, so a token or endpoint can never be added here
/// by accident.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProfileHandoff {
    format: String,
    version: u32,
    active_address: Option<String>,
    profiles: Vec<HandoffProfile>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct HandoffProfile {
    address: String,
    name: String,
}

/// The path chosen in the save dialog, held until the archive arrives. The
/// webview never names a path itself.
#[derive(Default)]
pub struct RecoveryDestination(Mutex<Option<PathBuf>>);

fn private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Writes beside the target and renames over it, so a reader sees the old file
/// or the new one, never part of one.
fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let _guard = WRITES.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let temporary = path.with_extension("json.new");
    let mut file = private_file(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

fn write_migration(app: &AppHandle, name: &str, bytes: &[u8]) -> Result<(), String> {
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    replace_file(&directory.join("migration").join("v1").join(name), bytes)
        .map_err(|error| format!("Could not write {name}: {error}"))
}

fn require_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Only the app window can use recovery files.".to_string())
    }
}

/// Refreshes `migration/v1/profiles.json`.
#[tauri::command]
pub fn write_profile_handoff(
    app: AppHandle,
    window: WebviewWindow,
    handoff: ProfileHandoff,
) -> Result<(), String> {
    require_main(&window)?;
    let bytes = serde_json::to_vec(&handoff).map_err(|error| error.to_string())?;
    write_migration(&app, "profiles.json", &bytes)
}

/// Refreshes `migration/v1/recovery.json`, the private copy of unsent work.
#[tauri::command]
pub fn write_recovery_snapshot(
    app: AppHandle,
    window: WebviewWindow,
    snapshot: String,
) -> Result<(), String> {
    require_main(&window)?;
    write_migration(&app, "recovery.json", snapshot.as_bytes())
}

/// Asks where to save the archive. Returns whether a place was chosen.
#[tauri::command]
pub async fn choose_recovery_destination(
    app: AppHandle,
    window: WebviewWindow,
    file_name: String,
) -> Result<bool, String> {
    require_main(&window)?;
    let dialog = app
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Save unsent messages")
        .set_file_name(file_name)
        .add_filter("ZIP archive", &["zip"]);
    let chosen = tauri::async_runtime::spawn_blocking(move || dialog.blocking_save_file())
        .await
        .map_err(|error| error.to_string())?;
    let path = chosen
        .map(|path| path.into_path())
        .transpose()
        .map_err(|error| error.to_string())?;
    let selected = path.is_some();
    *app.state::<RecoveryDestination>()
        .0
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = path;
    Ok(selected)
}

/// Writes the archive to the chosen place. The body is raw bytes, never JSON.
#[tauri::command]
pub fn write_recovery_archive(
    window: WebviewWindow,
    destination: State<'_, RecoveryDestination>,
    request: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    require_main(&window)?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("write_recovery_archive expects raw bytes".to_string());
    };
    let path = destination
        .0
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take()
        .ok_or("Choose where to save the file first.")?;
    let written = private_file(&path).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    written.map_err(|error| format!("Could not save the file: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{replace_file, ProfileHandoff};

    #[test]
    fn replaces_the_whole_file_and_leaves_no_temporary() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("migration-test-{}", std::process::id()));
        let path = root.join("migration").join("v1").join("profiles.json");
        replace_file(&path, b"a longer first version").expect("first write");
        replace_file(&path, b"second").expect("second write");
        assert_eq!(std::fs::read(&path).expect("read"), b"second");
        assert!(!path.with_extension("json.new").exists());
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn refuses_a_handoff_with_any_other_field() {
        let valid = r#"{"format":"aulora-profile-handoff","version":1,"activeAddress":null,
            "profiles":[{"address":"https://chat.example.com","name":"Acme"}]}"#;
        assert!(serde_json::from_str::<ProfileHandoff>(valid).is_ok());
        let token = valid.replace("\"name\"", "\"token\":\"x\",\"name\"");
        assert!(serde_json::from_str::<ProfileHandoff>(&token).is_err());
    }
}
