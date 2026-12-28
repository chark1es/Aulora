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

/// What the person chose for this device. Like the profiles, it has room for
/// nothing else. An older file or a missing part means that nobody changed it.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ChoicesHandoff {
    format: String,
    version: u32,
    theme: Option<Theme>,
    message_alignment: Option<Alignment>,
    voice: Option<VoiceChoices>,
    sounds: Option<SoundChoices>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Theme {
    System,
    Dark,
    Light,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Alignment {
    Left,
    Right,
}

/// The webview checks the values. This checks the names and kinds, so neither
/// an ID of a device nor anything new gets in by accident.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct VoiceChoices {
    echo_cancellation: bool,
    noise_suppression: bool,
    enhanced_noise_suppression: bool,
    voice_isolation: bool,
    auto_gain_control: bool,
    input_volume: f64,
    output_volume: f64,
    push_to_talk: bool,
    noise_gate_threshold: f64,
    mirror_camera: bool,
    video_resolution: String,
    background_effect: String,
    background_blur: String,
    background_image: String,
    screen_codec: String,
    stream_resolution: String,
    stream_frame_rate: u32,
    stream_audio: bool,
    join_muted: bool,
    join_with_camera: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SoundChoices {
    enabled: bool,
    volume: f64,
    events: SoundEvents,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct SoundEvents {
    message: bool,
    mention: bool,
    call_ring: bool,
    call_connect: bool,
    call_join: bool,
    call_leave: bool,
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

/// Refreshes `migration/v1/choices.json`.
#[tauri::command]
pub fn write_choices_handoff(
    app: AppHandle,
    window: WebviewWindow,
    handoff: ChoicesHandoff,
) -> Result<(), String> {
    require_main(&window)?;
    let bytes = serde_json::to_vec(&handoff).map_err(|error| error.to_string())?;
    write_migration(&app, "choices.json", &bytes)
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
    use super::{replace_file, ChoicesHandoff, ProfileHandoff};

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

    /// The same object that `packages/core/test/choices-handoff.test.ts` expects.
    const CHOICES: &str = include_str!("../../../../packages/core/test/fixtures/choices.json");

    #[test]
    fn choices_go_into_the_file_as_they_came() {
        let given: serde_json::Value = serde_json::from_str(CHOICES).expect("fixture");
        let read: ChoicesHandoff = serde_json::from_str(CHOICES).expect("choices");
        assert_eq!(serde_json::to_value(read).expect("written"), given);
        let none = r#"{"format":"aulora-choices-handoff","version":1,"theme":null,
            "messageAlignment":null,"voice":null,"sounds":null}"#;
        assert!(serde_json::from_str::<ChoicesHandoff>(none).is_ok());
    }

    #[test]
    fn choices_refuse_any_other_field_or_kind() {
        for (from, to) in [
            ("\"theme\"", "\"token\": \"x\", \"theme\""),
            ("\"pushToTalk\"", "\"inputDeviceId\": \"x\", \"pushToTalk\""),
            ("\"volume\"", "\"token\": \"x\", \"volume\""),
            ("\"mention\"", "\"token\": \"x\", \"mention\""),
            ("\"light\",", "\"https://chat.example.com\","),
        ] {
            let changed = CHOICES.replacen(from, to, 1);
            assert_ne!(changed, CHOICES, "{from}");
            assert!(
                serde_json::from_str::<ChoicesHandoff>(&changed).is_err(),
                "{to}"
            );
        }
    }
}
