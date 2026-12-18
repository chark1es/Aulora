use super::*;
use std::collections::{BTreeMap, HashSet};

const FIELDS: [&str; 6] = [
    "attachmentIds",
    "mentionUserIds",
    "broadcastDirectUserIds",
    "mentionChannelIds",
    "mentionCategoryIds",
    "replyParticipantIds",
];

fn arrays(data: &V, message: bool) -> Result<BTreeMap<&str, &V>> {
    let mut fields = BTreeMap::new();
    for (name, value) in data.as_object().context("record data")? {
        if value.is_array() {
            ensure!(
                message && FIELDS.contains(&name.as_str()),
                "unexpected array"
            );
            fields.insert(name.as_str(), value);
        }
    }
    if message {
        for name in FIELDS {
            if data.get(name).is_some() || matches!(name, "attachmentIds" | "mentionUserIds") {
                ensure!(
                    array(data, name)?.iter().all(V::is_string),
                    "invalid ID array"
                );
            }
        }
    }
    Ok(fields)
}

// Match snapshot.record_inventory's canonical JSON, including absent vs empty
// fields, ID order, and the logical-to-native mapping for both ends of links.
pub fn inventory(rows: &[V]) -> Result<String> {
    let mut inventory = BTreeMap::new();
    let mut files = HashSet::new();
    for row in rows {
        let id = text(row, "id")?;
        let kind = text(row, "kind")?;
        let data = &row["data"];
        let source = text(data, "_id")?;
        if kind == "files" {
            ensure!(files.insert(source), "duplicate file");
        }
        let entry = (kind, source, arrays(data, kind == "bodies")?);
        ensure!(inventory.insert(id, entry).is_none(), "duplicate record");
    }
    for row in rows.iter().filter(|r| r["kind"] == "bodies") {
        for link in array(&row["data"], "attachmentIds")? {
            ensure!(
                files.contains(link.as_str().context("file ID")?),
                "unknown attachment"
            );
        }
    }
    Ok(digest(&serde_json::to_vec(&inventory)?))
}

pub fn validate(manifest: &V, rows: &[V]) -> Result<()> {
    let actual = inventory(rows)?;
    for name in FIELDS {
        let count = rows
            .iter()
            .filter_map(|r| r["data"][name].as_array())
            .map(Vec::len)
            .sum();
        check_count(&manifest["counts"], &format!("messages.{name}"), count)?;
    }
    ensure!(manifest["recordArrays"] == actual, "record array mismatch");
    Ok(())
}
