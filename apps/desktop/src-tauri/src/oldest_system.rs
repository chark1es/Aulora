//! The oldest systems that the next major version runs on.
//!
//! It needs more than this version does, and nothing else would notice: the
//! updater would put the new app in this one's place, and it wouldn't start.
//! The feed of the next major version names its oldest systems, so they can
//! change without a release of this one:
//!
//! ```json
//! "needs": { "macos": { "version": "12.0", "name": "macOS 12" } }
//! ```
//!
//! `windows` counts as `10.0.<build>`, and `glibc` stands for Linux.

use serde_json::Value;

/// System, oldest version and its name, for a feed that doesn't say.
const BUILT_IN: [(&str, &str, &str); 2] = [
    ("macos", "12.0", "macOS 12"),
    ("windows", "10.0.17763", "Windows 10, version 1809"),
];

/// Longer names than this are no names.
const LONGEST_NAME: usize = 60;

/// What the next major version needs, if this system is older than that. An
/// unknown version of this system is an error: the app would be lost if a guess
/// were wrong.
pub fn too_old(feed: Option<&Value>) -> Result<Option<String>, String> {
    let (system, version) = this_system();
    judge(system, version.as_deref(), feed)
}

fn judge(
    system: &str,
    version: Option<&str>,
    feed: Option<&Value>,
) -> Result<Option<String>, String> {
    let Some((oldest, name)) = oldest(system, feed) else {
        return Ok(None);
    };
    let own = version
        .and_then(numbers)
        .ok_or("The version of this system is unknown.")?;
    Ok((own < oldest).then_some(name))
}

fn oldest(system: &str, feed: Option<&Value>) -> Option<(Vec<u64>, String)> {
    feed.and_then(|feed| announced(feed.get("needs")?.get(system)?))
        .or_else(|| {
            let (_, version, name) = BUILT_IN.iter().find(|(known, _, _)| *known == system)?;
            Some((numbers(version)?, (*name).to_string()))
        })
}

fn announced(entry: &Value) -> Option<(Vec<u64>, String)> {
    let version = numbers(entry.get("version")?.as_str()?)?;
    let name = entry.get("name")?.as_str()?.trim();
    let fits = !name.is_empty() && name.chars().count() <= LONGEST_NAME;
    fits.then(|| (version, name.to_string()))
}

/// The parts of a version without zeros at its end, so that 12 equals 12.0.
fn numbers(version: &str) -> Option<Vec<u64>> {
    let mut parts = version
        .trim()
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<Vec<u64>>>()?;
    while parts.last() == Some(&0) {
        parts.pop();
    }
    Some(parts)
}

#[cfg(target_os = "macos")]
fn this_system() -> (&'static str, Option<String>) {
    let version = std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok());
    ("macos", version)
}

/// Unlike `GetVersionEx`, this call names the real version without a manifest.
#[cfg(target_os = "windows")]
fn this_system() -> (&'static str, Option<String>) {
    use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid structure of the size that it names.
    let status = unsafe { RtlGetVersion(&mut info) };
    let version = (status == 0).then(|| {
        format!(
            "{}.{}.{}",
            info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
        )
    });
    ("windows", version)
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn this_system() -> (&'static str, Option<String>) {
    extern "C" {
        fn gnu_get_libc_version() -> *const std::ffi::c_char;
    }
    // SAFETY: glibc returns a string that lives as long as the program.
    let version = unsafe { std::ffi::CStr::from_ptr(gnu_get_libc_version()) };
    ("glibc", version.to_str().ok().map(str::to_string))
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
)))]
fn this_system() -> (&'static str, Option<String>) {
    ("", None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn needs(system: &str, version: &str, feed: Option<&Value>) -> Option<String> {
        judge(system, Some(version), feed).expect("a known version")
    }

    #[test]
    fn the_built_in_limits_hold_back_what_1x_still_supports() {
        for old in ["10.15", "10.15.7", "10.16", "11", "11.7.10"] {
            assert_eq!(needs("macos", old, None).as_deref(), Some("macOS 12"));
        }
        for new in ["12", "12.0", "12.0.1", "12.7.6", "13.0", "26.1"] {
            assert_eq!(needs("macos", new, None), None, "{new}");
        }
        assert_eq!(
            needs("windows", "10.0.17134", None).as_deref(),
            Some("Windows 10, version 1809")
        );
        for new in ["10.0.17763", "10.0.19045", "10.0.26100"] {
            assert_eq!(needs("windows", new, None), None, "{new}");
        }
    }

    #[test]
    fn the_feed_can_raise_and_lower_a_limit() {
        let feed = |version: &str, name: &str| json!({ "needs": { "macos": { "version": version, "name": name } } });
        let raised = feed("13.0", "macOS 13");
        assert_eq!(
            needs("macos", "12.7", Some(&raised)).as_deref(),
            Some("macOS 13")
        );
        assert_eq!(needs("macos", "13.0", Some(&raised)), None);
        let lowered = feed("11.0", "macOS 11");
        assert_eq!(needs("macos", "11.2", Some(&lowered)), None);
        // It says nothing about Windows, so what is built in counts there.
        assert!(needs("windows", "10.0.17134", Some(&raised)).is_some());
    }

    #[test]
    fn a_damaged_entry_never_opens_the_door() {
        for entry in [
            json!(null),
            json!("10.15"),
            json!({ "version": "10.15" }),
            json!({ "version": "ten", "name": "macOS 10.15" }),
            json!({ "version": 10, "name": "macOS 10.15" }),
            json!({ "version": "10.15", "name": " " }),
            json!({ "version": "10.15", "name": "x".repeat(61) }),
        ] {
            let feed = json!({ "needs": { "macos": entry } });
            assert_eq!(
                needs("macos", "11.0", Some(&feed)).as_deref(),
                Some("macOS 12"),
                "{feed}"
            );
        }
    }

    #[test]
    fn an_unknown_version_is_refused_only_where_there_is_a_limit() {
        assert!(judge("macos", None, None).is_err());
        assert!(judge("macos", Some("unknown"), None).is_err());
        assert_eq!(judge("glibc", None, None), Ok(None));
        let feed = json!({ "needs": { "glibc": { "version": "2.39", "name": "Ubuntu 24.04" } } });
        assert_eq!(
            needs("glibc", "2.35", Some(&feed)).as_deref(),
            Some("Ubuntu 24.04")
        );
        assert_eq!(needs("glibc", "2.41", Some(&feed)), None);
    }

    #[test]
    fn this_computer_knows_its_version() {
        let (system, version) = this_system();
        assert!(!system.is_empty());
        let version = version.expect("a version");
        assert!(numbers(&version).is_some_and(|parts| !parts.is_empty()));
        // Tests run only on systems that the next major version supports.
        assert_eq!(too_old(None), Ok(None), "{system} {version}");
    }
}
