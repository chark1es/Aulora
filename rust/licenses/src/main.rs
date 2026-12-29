//! Reconcile independently of cargo-deny, including inactive target packages.
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};
use toml::Value;

mod test_only;

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| panic!("missing {key} in {row:?}"))
}
fn packages<'a>(file: &'a Value, table: &str) -> BTreeMap<(&'a str, &'a str, &'a str), &'a Value> {
    let mut result = BTreeMap::new();
    for p in file[table].as_array().unwrap() {
        if table == "package" && p.get("source").is_none() {
            continue;
        }
        let key = (text(p, "name"), text(p, "version"), text(p, "source"));
        assert!(result.insert(key, p).is_none(), "duplicate {key:?}");
    }
    result
}
fn main() {
    // Only these two commands are accepted and paths are fixed.
    // nosemgrep: rust.lang.security.args.args
    let args: Vec<_> = std::env::args().skip(1).collect();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    match args.first().map_or("license-drift", String::as_str) {
        "license-drift" if args.len() < 2 => license_drift(root),
        "test-only" if args.len() < 2 => {
            let metadata = metadata(root, &[]);
            let mut packages = metadata["packages"].as_array().unwrap().iter();
            let gpui = packages.find(|package| package["name"] == "gpui").unwrap();
            let manifest = Path::new(gpui["manifest_path"].as_str().unwrap());
            println!("{}", test_only::check(root, manifest.parent().unwrap()));
        }
        _ => panic!("usage: cargo xtask license-drift | test-only"),
    }
}

fn metadata(root: &Path, features: &[&str]) -> serde_json::Value {
    let output = Command::new("cargo")
        .current_dir(root)
        .args(["metadata", "--locked", "--format-version=1"])
        .args(features)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn license_drift(root: &Path) {
    let read = |file: &str| {
        toml::from_str::<Value>(&fs::read_to_string(root.join(file)).unwrap())
            .unwrap_or_else(|e| panic!("{file}: {e}"))
    };
    let inventory = read("licenses/inventory.toml");
    let lock = read("Cargo.lock");
    let metadata = |features: &[&str]| metadata(root, features);
    let (usual, with_calls) = split(&lock, &metadata(&[]));
    let package_count = verify_packages(&inventory, &usual, &metadata(&[]), true);
    // Only the feature `calls` of the desktop brings these. The engine has reviewed them.
    let engine = read("crates/media/licenses/inventory.toml");
    let call_count = verify_packages(&engine, &with_calls, &metadata(&["--all-features"]), false);
    let component_count = verify_components(&inventory);
    let asset_count = verify_assets(root, &inventory);
    println!(
        "{package_count} third-party packages, {call_count} more with calls, {component_count} component records, {asset_count} asset files. No drift."
    );
}

fn verify_assets(root: &Path, inventory: &Value) -> usize {
    let assets = root.join("crates/ui-gpui/assets");
    let mut files = vec![];
    for dir in [assets.clone(), assets.join("fonts")] {
        for item in fs::read_dir(dir).unwrap() {
            let item = item.unwrap();
            let path = item.path();
            let kind = item.file_type().unwrap();
            if kind.is_file() {
                files.push(path);
            } else {
                assert!(
                    kind.is_dir() && path == assets.join("fonts"),
                    "unexpected asset path {path:?}"
                );
            }
        }
    }
    files.sort();
    let mut hash = Sha256::new();
    for file in &files {
        hash.update(
            file.strip_prefix(&assets)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/"),
        );
        hash.update([0]);
        let bytes = if file.extension().unwrap() == "ttf" {
            fs::read(file).unwrap()
        } else {
            fs::read_to_string(file)
                .unwrap()
                .replace("\r\n", "\n")
                .into_bytes()
        };
        hash.update(Sha256::digest(bytes));
    }
    assert_eq!(
        text(inventory, "assets_sha256"),
        hash.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        "bundled assets changed"
    );
    files.len()
}

/// Every component needs an entry here, in `PLANNED` or in the Python
/// requirements, so that no record can disappear unnoticed.
const REVIEWED: &[&str] = &[
    "DM Sans",
    "ring native crypto",
    "PostgreSQL",
    "libfaketime",
    "Convex backend",
    "Convex CLI",
    "Convex Better Auth component",
    "Better Auth",
    "jose",
    "Space Grotesk",
    "Ember Loam",
    "GPUI input example",
    "FreeType",
    "libFuzzer",
    "alloca shim",
    "Wayland logging shim",
    "Visual Studio discovery",
    "rav1e SIMD",
    "av-scenechange SIMD",
    "Windows import libraries",
    "winapi GNU import libraries",
    "SQLite",
    "AndroidX RecyclerView",
    "Droid Sans Fallback",
    "PDFium",
    "Liberation Sans Regular",
    "LibreOffice for tests",
    "LiveKit server",
    "Firebase Cloud Messaging",
    "Google Play services",
    "Gradle and the Android Gradle Plugin",
    "Selfie Segmenter weights",
    "Unicode emoji data",
    "gemoji",
    "Blobatar",
    "AppImage runtime",
    "musl",
];
/// Parts that we want and nobody has reviewed yet. None may be in anything we distribute.
const PLANNED: &[&str] = &[];
const REQUIREMENTS: &str = include_str!("../../m0b/requirements.txt");

fn verify_components(inventory: &Value) -> usize {
    let mut components = BTreeMap::new();
    for c in inventory["component"].as_array().unwrap() {
        let name = text(c, "name");
        assert!(components.insert(name, c).is_none(), "duplicate {name}");
        let _ = text(c, "source");
        let _ = text(c, "version");
        let _ = text(c, "notices");
        let _ = text(c, "obligations");
        if text(c, "review") == "planned" {
            assert_eq!(c["included"].as_bool(), Some(false));
            continue;
        }
        assert_eq!(text(c, "review"), "reviewed", "{name}");
        let _ = text(c, "license");
    }
    require_reviewed(&components);
    for requirement in REQUIREMENTS.lines() {
        let (name, version) = requirement.split_once("==").unwrap();
        assert_eq!(text(components[name], "review"), "reviewed");
        assert_eq!(text(components[name], "version"), version);
    }
    for name in PLANNED {
        let record = components
            .get(name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(text(record, "review"), "planned", "{name}");
        assert_eq!(record["included"].as_bool(), Some(false), "{name}");
    }
    components.len()
}

fn require_reviewed(components: &BTreeMap<&str, &Value>) {
    for name in REVIEWED {
        assert_eq!(text(components[name], "review"), "reviewed");
    }
}

/// The locked packages of the usual build, and the others.
fn split(lock: &Value, usual: &serde_json::Value) -> (Value, Value) {
    let built: BTreeSet<_> = usual["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| Some((p["name"].as_str()?, p["version"].as_str()?)))
        .collect();
    let rows = lock["package"].as_array().unwrap().iter().cloned();
    let (usual, others) =
        rows.partition(|p| built.contains(&(text(p, "name"), text(p, "version"))));
    let table =
        |rows: Vec<Value>| Value::Table([("package".into(), rows.into())].into_iter().collect());
    (table(usual), table(others))
}

/// Locked by a package that only wants to keep it in step, under a condition that is never
/// true. Nothing builds them, so Cargo doesn't list them, and their entries were compared
/// with the packages by hand.
const NEVER_BUILT: &[&str] = &["cxxbridge-cmd"];

/// `exact` if the inventory may have nothing else.
fn verify_packages(
    inventory: &Value,
    lock: &Value,
    metadata: &serde_json::Value,
    exact: bool,
) -> usize {
    let mut entries = packages(inventory, "crates");
    let locked = packages(lock, "package");
    let licenses: BTreeMap<_, _> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| {
            Some((
                (
                    p["name"].as_str()?,
                    p["version"].as_str()?,
                    p["source"].as_str()?,
                ),
                (p["license"].as_str(), p["license_file"].as_str()),
            ))
        })
        .collect();
    for (&key, package) in &locked {
        let entry = entries
            .remove(&key)
            .unwrap_or_else(|| panic!("missing {key:?}"));
        assert_eq!(text(entry, "review"), "policy-checked", "{key:?}");
        let never_built = NEVER_BUILT.contains(&key.0);
        match licenses.get(&key) {
            Some(_) if never_built => panic!("{key:?} is built now, so take it off NEVER_BUILT"),
            Some((Some(license), _)) => assert_eq!(text(entry, "license"), *license, "{key:?}"),
            // Somebody has to read the file, and say in the entry which one it was.
            Some((None, Some(file))) => assert_eq!(
                entry.get("license_file").and_then(Value::as_str),
                Some(*file),
                "{key:?} names no license, only a file"
            ),
            Some((None, None)) => panic!("{key:?} names no license at all"),
            None => assert!(never_built, "Cargo doesn't list {key:?}, which is locked"),
        }
        let _ = text(entry, "license");
        assert_eq!(entry.get("checksum"), package.get("checksum"), "{key:?}");
        let _ = text(entry, "notices");
        let _ = text(entry, "obligations");
    }
    assert!(
        !exact || entries.is_empty(),
        "stale entries {:?}",
        entries.keys()
    );
    locked.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn required_components() {
        let mut inventory: Value = toml::from_str(include_str!("../inventory.toml")).unwrap();
        let count = REVIEWED.len() + PLANNED.len() + REQUIREMENTS.lines().count();
        assert_eq!(verify_components(&inventory), count);
        for i in 0..count {
            let record = inventory["component"].as_array_mut().unwrap().remove(i);
            assert!(std::panic::catch_unwind(|| verify_components(&inventory)).is_err());
            inventory["component"]
                .as_array_mut()
                .unwrap()
                .insert(i, record);
        }
    }
    #[test]
    #[should_panic(expected = "Some(true)")]
    fn a_planned_component_is_in_nothing() {
        let mut inventory: Value = toml::from_str(include_str!("../inventory.toml")).unwrap();
        let first = &mut inventory["component"][0];
        first["review"] = "planned".into();
        first
            .as_table_mut()
            .unwrap()
            .insert("included".into(), true.into());
        verify_components(&inventory);
    }
    #[test]
    #[should_panic(expected = "reviewed")]
    fn a_reviewed_component_does_not_go_back_unnoticed() {
        let mut inventory: Value = toml::from_str(include_str!("../inventory.toml")).unwrap();
        let first = &mut inventory["component"][0];
        first["review"] = "planned".into();
        first
            .as_table_mut()
            .unwrap()
            .insert("included".into(), false.into());
        verify_components(&inventory);
    }
    fn verify(entries: &str) {
        let key = r#"name="demo",version="1.0.0",source="registry+demo",checksum="123""#;
        let record = format!(
            r#"{{{key},license="MIT",review="policy-checked",notices="LICENSE",obligations="Retain notice"}}"#
        );
        let lock = toml::from_str(&format!("package=[{{{key}}}]")).unwrap();
        let inventory = toml::from_str(&format!(
            "crates=[{}]",
            entries
                .replace("ENTRY", &record)
                .replace("PENDING", &record.replace("policy-checked", "pending"))
                .replace("STALE", &record.replace("1.0.0", "1.0.1"))
        ))
        .unwrap();
        let metadata = serde_json::json!({"packages":[{"name":"demo","version":"1.0.0","source":"registry+demo","license":"MIT"}]});
        assert_eq!(verify_packages(&inventory, &lock, &metadata, true), 1);
    }
    #[test]
    fn what_only_a_feature_brings_is_told_apart() {
        let lock: Value = toml::from_str(
            "[[package]]\nname='a'\nversion='1'\nsource='s'\n\
             [[package]]\nname='a'\nversion='2'\nsource='s'",
        )
        .unwrap();
        let usual = serde_json::json!({"packages": [{"name": "a", "version": "1"}]});
        let (usual, others) = split(&lock, &usual);
        assert!(packages(&usual, "package").contains_key(&("a", "1", "s")));
        assert!(packages(&others, "package").contains_key(&("a", "2", "s")));
        assert_eq!(packages(&usual, "package").len(), 1);
    }
    /// A locked package `name`, which Cargo describes with `listed`, or not at all.
    fn described(name: &str, entry: &str, listed: Option<serde_json::Value>) {
        let row = format!("name='{name}'\nversion='1'\nsource='s'\nchecksum='c'\n");
        let lock = toml::from_str(&format!("[[package]]\n{row}")).unwrap();
        let inventory = format!(
            "[[crates]]\n{row}license='MIT'\nnotices='n'\nobligations='o'\n\
             review='policy-checked'\n{entry}"
        );
        let packages = listed.map(|mut it| {
            it["name"] = name.into();
            it["version"] = "1".into();
            it["source"] = "s".into();
            it
        });
        let metadata = serde_json::json!({"packages": packages.as_slice()});
        verify_packages(&toml::from_str(&inventory).unwrap(), &lock, &metadata, true);
    }
    #[test]
    fn accepts_a_license_file_that_somebody_read() {
        let listed = serde_json::json!({"license": null, "license_file": "TERMS"});
        described("demo", "license_file='TERMS'", Some(listed));
    }
    #[test]
    #[should_panic(expected = "demo\", \"1\", \"s\") names no license, only a file")]
    fn names_a_package_with_an_unread_license_file() {
        let listed = serde_json::json!({"license": null, "license_file": "TERMS"});
        described("demo", "", Some(listed));
    }
    #[test]
    #[should_panic(expected = "demo\", \"1\", \"s\") names no license at all")]
    fn names_a_package_without_a_license() {
        described("demo", "", Some(serde_json::json!({"license": null})));
    }
    #[test]
    #[should_panic(expected = "Cargo doesn't list (\"demo\"")]
    fn names_a_package_that_cargo_leaves_out() {
        described("demo", "", None);
    }
    #[test]
    fn accepts_one_that_nothing_can_build() {
        described(NEVER_BUILT[0], "", None);
    }
    #[test]
    #[should_panic(expected = "is built now")]
    fn rejects_one_that_is_built_after_all() {
        let listed = serde_json::json!({"license": "MIT"});
        described(NEVER_BUILT[0], "", Some(listed));
    }
    #[test]
    fn accepts_exact_match() {
        verify("ENTRY");
    }
    #[test]
    #[should_panic(expected = "missing")]
    fn rejects_missing() {
        verify("");
    }
    #[test]
    #[should_panic(expected = "stale")]
    fn rejects_stale() {
        verify("ENTRY,STALE");
    }
    #[test]
    #[should_panic(expected = "pending")]
    fn rejects_pending() {
        verify("PENDING");
    }
    #[test]
    #[should_panic(expected = "duplicate")]
    fn rejects_duplicate() {
        verify("ENTRY,ENTRY");
    }
}
