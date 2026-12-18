use super::*;
use std::collections::{BTreeMap, HashSet};

const REFERENCES: [&str; 3] = ["replyToId", "threadRootId", "systemTargetId"];
const TIMES: [&str; 3] = ["deletedAt", "editedAt", "pinnedAt"];

const FIELDS: [&str; 6] = [
    "attachmentIds",
    "mentionUserIds",
    "broadcastDirectUserIds",
    "mentionChannelIds",
    "mentionCategoryIds",
    "replyParticipantIds",
];

fn fields(data: &V, message: bool) -> Result<BTreeMap<&str, &V>> {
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
        for name in REFERENCES.into_iter().chain(TIMES) {
            if let Some(value) = data.get(name) {
                fields.insert(name, value);
            }
        }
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

fn validate_links(data: &V, files: &HashSet<&str>, messages: &HashSet<&str>) -> Result<()> {
    for link in array(data, "attachmentIds")? {
        ensure!(
            files.contains(link.as_str().context("file ID")?),
            "unknown attachment"
        );
    }
    for field in REFERENCES {
        if let Some(value) = data.get(field) {
            let id = value.as_str().context("message reference")?;
            ensure!(
                messages.contains(id) && id != text(data, "_id")?,
                "invalid {field}"
            );
        }
    }
    for field in TIMES {
        if let Some(value) = data.get(field) {
            ensure!(value.is_u64(), "invalid {field}");
        }
    }
    Ok(())
}

// Match snapshot.record_inventory's canonical JSON, including absent vs empty
// fields, ID order, and the logical-to-native mapping for both ends of links.
pub fn inventory(rows: &[V]) -> Result<String> {
    let mut inventory = BTreeMap::new();
    let mut files = HashSet::new();
    let mut messages = HashSet::new();
    for row in rows {
        let id = text(row, "id")?;
        let kind = text(row, "kind")?;
        let data = &row["data"];
        let source = text(data, "_id")?;
        if kind == "files" {
            ensure!(files.insert(source), "duplicate file");
        } else {
            ensure!(
                kind == "bodies" && messages.insert(source),
                "invalid message"
            );
        }
        let entry = (kind, source, fields(data, kind == "bodies")?);
        ensure!(inventory.insert(id, entry).is_none(), "duplicate record");
    }
    for row in rows.iter().filter(|r| r["kind"] == "bodies") {
        validate_links(&row["data"], &files, &messages)?;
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
    for name in REFERENCES.into_iter().chain(TIMES) {
        let count = rows
            .iter()
            .filter(|r| r["kind"] == "bodies" && r["data"].get(name).is_some())
            .count();
        check_count(&manifest["counts"], &format!("messages.{name}"), count)?;
    }
    ensure!(manifest["recordArrays"] == actual, "record array mismatch");
    Ok(())
}

fn check_ids(data: &V, field: &str, known: &HashSet<&str>) -> Result<()> {
    if data.get(field).is_some() {
        for id in array(data, field)? {
            ensure!(
                known.contains(id.as_str().context("invalid reference")?),
                "unknown {field}"
            );
        }
    }
    Ok(())
}

fn ids<'a>(data: &'a V, kind: &str, field: &str) -> Result<HashSet<&'a str>> {
    array(data, kind)?
        .iter()
        .map(|row| text(row, field))
        .collect()
}

pub fn references(data: &V, rows: &[V]) -> Result<()> {
    let users = ids(data, "accounts", "uid")?;
    let channels = ids(&data["policy"], "channels", "_id")?;
    let categories = ids(&data["policy"], "categories", "_id")?;
    let messages = rows
        .iter()
        .filter(|row| row["kind"] == "bodies")
        .map(|row| &row["data"]);
    let mut authors = HashSet::new();
    for row in messages.clone() {
        if row.get("threadRootId").is_some() {
            authors.insert((text(row, "threadRootId")?, text(row, "authorId")?));
        }
    }
    for row in messages {
        for field in [
            "mentionUserIds",
            "broadcastDirectUserIds",
            "replyParticipantIds",
        ] {
            check_ids(row, field, &users)?;
        }
        check_ids(row, "mentionChannelIds", &channels)?;
        check_ids(row, "mentionCategoryIds", &categories)?;
        if row.get("replyParticipantIds").is_some() {
            check_participants(row, &authors)?;
        }
    }
    Ok(())
}

fn check_participants(row: &V, authors: &HashSet<(&str, &str)>) -> Result<()> {
    // v1.9.1 withReplyParticipant keeps up to four distinct recent repliers.
    let mut seen = HashSet::new();
    let root = text(row, "_id")?;
    for id in array(row, "replyParticipantIds")? {
        let user = id.as_str().context("participant ID")?;
        ensure!(
            seen.insert(user) && seen.len() <= 4 && authors.contains(&(root, user)),
            "invalid thread participant"
        );
    }
    Ok(())
}
