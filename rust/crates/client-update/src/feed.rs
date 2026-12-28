//! The list of the newest release, as `release.py` writes it. 1.x reads the same form.
use crate::{
    Problem,
    needs::{self, System},
};
use semver::Version;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Package {
    pub url: String,
    pub signature: String,
}

/// A version that is newer than this one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: Version,
    pub notes: String,
    pub package: Package,
}

#[derive(Deserialize)]
struct Feed {
    version: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    needs: serde_json::Value,
    platforms: BTreeMap<String, Package>,
}

/// Whether someone with `current` may get `next`. Another major version has a feed of its
/// own, because its app may not open the servers of this one. A preview is only for people
/// who have one.
fn fits(current: &Version, next: &Version) -> bool {
    next > current
        && next.major == current.major
        && (next.pre.is_empty() || !current.pre.is_empty())
}

/// What a feed has for this version of the app, installed in the way that `target` names.
pub(crate) fn read(
    feed: &[u8],
    current: &Version,
    target: &str,
    system: &System,
) -> Result<Option<Offer>, Problem> {
    let mut feed: Feed = serde_json::from_slice(feed).map_err(|_| Problem::Unreadable)?;
    let version = Version::parse(&feed.version).map_err(|_| Problem::Unreadable)?;
    if !fits(current, &version) {
        return Ok(None);
    }
    if let Some(name) = needs::missing(&feed.needs, system) {
        return Err(Problem::TooOld(name));
    }
    let package = feed.platforms.remove(target).ok_or(Problem::NoPackage)?;
    Ok(Some(Offer {
        version,
        notes: feed.notes.unwrap_or_default(),
        package,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOWHERE: System = ("", None);

    fn feed(version: &str) -> Vec<u8> {
        format!(
            r#"{{"version":"{version}","notes":"Better.","pub_date":"2027-01-01T00:00:00Z",
                "platforms":{{"linux-x86_64":{{"signature":"s","url":"https://a.test/a"}}}}}}"#
        )
        .into_bytes()
    }

    #[test]
    fn only_a_newer_version_of_the_same_kind_is_offered() {
        for (current, next, offered) in [
            ("2.0.0", "2.0.1", true),
            ("2.0.0", "2.10.0", true),
            ("2.0.0", "2.0.0", false),
            ("2.1.0", "2.0.9", false),
            ("2.0.0", "3.0.0", false),
            ("2.0.0", "2.1.0-rc.1", false),
            ("2.0.0-rc.1", "2.0.0-rc.2", true),
            ("2.0.0-rc.1", "2.0.0", true),
        ] {
            let current = Version::parse(current).unwrap();
            let found = read(&feed(next), &current, "linux-x86_64", &NOWHERE).unwrap();
            assert_eq!(found.is_some(), offered, "{current} {next}");
        }
    }

    #[test]
    fn a_feed_that_makes_no_sense_offers_nothing() {
        let current = Version::new(2, 0, 0);
        for bad in [&b""[..], b"<!doctype html>", b"{}", &feed("two")] {
            assert_eq!(
                read(bad, &current, "linux-x86_64", &NOWHERE),
                Err(Problem::Unreadable)
            );
        }
        let other = read(&feed("2.0.1"), &current, "windows-x86_64", &NOWHERE);
        assert_eq!(other, Err(Problem::NoPackage));
        // Nobody has to know about a version that isn't newer.
        let same = read(&feed("2.0.0"), &current, "windows-x86_64", &NOWHERE);
        assert_eq!(same, Ok(None));
    }

    #[test]
    fn a_system_that_is_too_old_is_never_offered_what_it_cant_start() {
        let current = Version::new(2, 0, 0);
        let feed = |version| {
            let text = String::from_utf8(feed(version)).unwrap();
            let needs = r#"{"needs":{"macos":{"version":"13.0","name":"macOS 13"}},"#;
            text.replacen('{', needs, 1).into_bytes()
        };
        let ask = |version, own: &str| {
            let system = ("macos", Some(own.to_owned()));
            read(&feed(version), &current, "linux-x86_64", &system)
        };
        assert_eq!(
            ask("2.1.0", "12.7"),
            Err(Problem::TooOld("macOS 13".into()))
        );
        assert!(ask("2.1.0", "13.0").unwrap().is_some());
        // Nobody hears of it before there is something to miss.
        assert_eq!(ask("2.0.0", "12.7"), Ok(None));
    }
}
