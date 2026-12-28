//! Compares this workspace's lockfile with its inventory, as `cargo xtask
//! license-drift` does for the main one.

use std::{collections::BTreeMap, fs, path::Path, process::Command};

use toml::{Table, Value};

fn read(path: &str) -> Table {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .parse()
        .unwrap()
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| panic!("missing {key} in {row:?}"))
}

type Key<'a> = (&'a str, &'a str, &'a str);

fn rows(table: &Value) -> BTreeMap<Key<'_>, &Value> {
    let rows = table.as_array().unwrap();
    let keyed: BTreeMap<_, _> = rows
        .iter()
        .filter(|row| row.get("source").is_some())
        .map(|row| {
            (
                (text(row, "name"), text(row, "version"), text(row, "source")),
                row,
            )
        })
        .collect();
    let external = rows.iter().filter(|row| row.get("source").is_some());
    assert_eq!(keyed.len(), external.count(), "duplicate rows");
    keyed
}

#[test]
fn every_locked_package_is_in_the_inventory() {
    let (lock, inventory) = (read("Cargo.lock"), read("licenses/inventory.toml"));
    let metadata = Command::new(env!("CARGO"))
        .args(["metadata", "--locked", "--format-version=1"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(metadata.status.success());
    let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout).unwrap();
    let licences: BTreeMap<_, _> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| {
            let text = |key: &str| row[key].as_str();
            Some((
                (text("name")?, text("version")?, text("source")?),
                text("license")?,
            ))
        })
        .collect();
    assert!(licences.len() > 400, "Cargo's list is far too short");
    let mut listed = rows(&inventory["crates"]);
    for (key, package) in rows(&lock["package"]) {
        let entry = listed
            .remove(&key)
            .unwrap_or_else(|| panic!("{key:?} is not in the inventory"));
        match licences.get(&key) {
            Some(licence) => assert_eq!(text(entry, "license"), *licence, "{key:?}"),
            // `cxx` only locks its version, and nothing can ever build it.
            None => assert_eq!(key.0, "cxxbridge-cmd", "Cargo names no licence for {key:?}"),
        }
        assert_eq!(entry.get("checksum"), package.get("checksum"), "{key:?}");
        assert_eq!(text(entry, "review"), "policy-checked", "{key:?}");
        text(entry, "notices");
        text(entry, "obligations");
    }
    assert!(listed.is_empty(), "stale rows: {:?}", listed.keys());
}

#[test]
fn blocked_components_are_not_cleared_for_distribution() {
    let inventory = read("licenses/inventory.toml");
    let mut blocked = vec![];
    for component in inventory["component"].as_array().unwrap() {
        for key in ["source", "version", "license", "notices", "obligations"] {
            text(component, key);
        }
        let included = component["included"].as_bool().unwrap();
        match text(component, "review") {
            "reviewed" => {}
            "blocked" => {
                assert!(!included, "{component:?}");
                blocked.push(text(component, "name"));
            }
            other => panic!("unknown review {other}"),
        }
    }
    assert_eq!(
        blocked,
        [
            "FFmpeg in desktop libwebrtc",
            "OpenH264 in desktop libwebrtc"
        ]
    );
}

#[test]
fn the_policy_is_the_main_workspaces() {
    let allow = |path| read(path)["licenses"]["allow"].clone();
    assert_eq!(allow("deny.toml"), allow("../../deny.toml"));
}
