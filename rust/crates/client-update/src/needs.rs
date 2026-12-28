//! What a newer version needs from the system. The feed says it, for 1.9.2 too: without it, an
//! app that works would be replaced by one that doesn't start.
use serde_json::Value;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::Command;

/// The system under the name that the feed has for it, with its version.
pub(crate) type System = (&'static str, Option<String>);

/// The name of the oldest system that will do, if this one is older or nobody knows how old
/// it is. A feed that doesn't name this system asks for nothing.
pub(crate) fn missing(needs: &Value, (system, version): &System) -> Option<String> {
    let need = needs.get(system)?;
    let oldest = numbers(need.get("version")?.as_str()?)?;
    let name = need.get("name")?.as_str()?.trim();
    let own = version.as_deref().and_then(numbers);
    own.is_none_or(|own| own < oldest).then(|| name.to_owned())
}

/// Without zeros at the end, so that 12 is as old as 12.0.
fn numbers(version: &str) -> Option<Vec<u64>> {
    let parts = version.trim().split('.').map(|part| part.parse().ok());
    let mut parts = parts.collect::<Option<Vec<u64>>>()?;
    while parts.last() == Some(&0) {
        parts.pop();
    }
    Some(parts)
}

#[cfg(target_os = "macos")]
pub(crate) fn here() -> System {
    let said = said(Command::new("/usr/bin/sw_vers").arg("-productVersion"));
    ("macos", said)
}

#[cfg(target_os = "windows")]
pub(crate) fn here() -> System {
    let it = windows_version::OsVersion::current();
    let version = format!("{}.{}.{}", it.major, it.minor, it.build);
    ("windows", Some(version))
}

/// The version of the C library, which decides whether a program starts there.
#[cfg(target_os = "linux")]
pub(crate) fn here() -> System {
    let said = said(Command::new("getconf").arg("GNU_LIBC_VERSION"));
    let version = said.and_then(|said| Some(said.split_whitespace().last()?.to_owned()));
    ("glibc", version)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn said(command: &mut Command) -> Option<String> {
    let output = command.output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn missing_on(version: Option<&str>, needs: &Value) -> Option<String> {
        missing(needs, &("macos", version.map(str::to_owned)))
    }

    #[test]
    fn an_older_system_hears_what_it_needs() {
        let needs = json!({ "macos": { "version": "13.0", "name": "macOS 13" } });
        for old in [Some("12.7.6"), Some("10.15"), Some("unknown"), None] {
            assert_eq!(missing_on(old, &needs).as_deref(), Some("macOS 13"));
        }
        for new in ["13", "13.0", "13.0.1", "26.1"] {
            assert_eq!(missing_on(Some(new), &needs), None, "{new}");
        }
    }

    #[test]
    fn a_feed_that_names_no_system_asks_for_nothing() {
        for needs in [
            Value::Null,
            json!({}),
            json!({ "windows": { "version": "10.0.22000", "name": "Windows 11" } }),
        ] {
            assert_eq!(missing_on(Some("12.0"), &needs), None, "{needs}");
        }
    }

    #[test]
    fn this_computer_knows_how_old_its_system_is() {
        let (system, version) = here();
        assert!(version.as_deref().and_then(numbers).is_some(), "{system}");
    }
}
