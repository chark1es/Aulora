//! From the store to the two files, by the rules of 1.9.2: `packages/core/src/recovery`,
//! `packages/core/src/profile-handoff.ts` and `apps/mobile/src/lib/recovery.ts`.
use serde_json::{Value, json};

use crate::{ACTIVE, DRAFT, Entries, OUTBOX, PROFILES};

/// After so many tries without an answer, 1.x gave up. The server may still have the message.
const UNANSWERED: f64 = 5.;

fn value<'a>(entries: &'a Entries, key: &str) -> Option<&'a str> {
    let found = entries.iter().find(|(own, _)| own == key);
    found.map(|(_, value)| value.as_str())
}

/// Nothing if the store has no list, or a damaged one. Then a file of 1.9.2 is better.
pub fn profiles(entries: &Entries) -> Option<String> {
    let list: Value = serde_json::from_str(value(entries, PROFILES)?).ok()?;
    let active = value(entries, ACTIVE);
    let mut was_open = None;
    let mut profiles = vec![];
    for one in list.as_array()? {
        let Some(address) = one["baseUrl"].as_str().filter(|text| !text.is_empty()) else {
            continue;
        };
        if active.is_some() && one["id"].as_str() == active {
            was_open = Some(address);
        }
        let name = one["name"].as_str().unwrap_or_default();
        profiles.push(json!({"address": address, "name": name}));
    }
    let file = json!({"format": "aulora-profile-handoff", "version": 1,
        "activeAddress": was_open, "profiles": profiles});
    Some(file.to_string())
}

/// What `encodeURIComponent` made. Nothing if it can't be that.
fn decode(text: &str) -> Option<String> {
    let mut bytes = vec![];
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let mut digit = || char::from(rest.next()?).to_digit(16);
        let (high, low) = (digit()?, digit()?);
        bytes.push(u8::try_from(high * 16 + low).ok()?);
    }
    String::from_utf8(bytes).ok()
}

/// Whose it is: the server, the person, and the conversation of a draft. A key that makes no
/// sense belongs to nobody, and what is under it is still there for the person.
fn owner(key: &str, prefix: &str) -> (Option<String>, Option<String>, Option<String>) {
    let mut parts = key[prefix.len()..].split('/').map(decode);
    let (server, user) = (parts.next().flatten(), parts.next().flatten());
    let rest = parts.next().flatten();
    match (server, user) {
        (Some(server), Some(user)) => (Some(server), Some(user), rest),
        _ => (None, None, rest),
    }
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

fn queued(item: &Value) -> Option<Value> {
    let id = text(&item["id"])?;
    let files = item["attachments"].as_array().into_iter().flatten();
    let files = files.filter_map(|file| {
        Some(json!({
            "fileId": text(&file["fileId"])?,
            "name": text(&file["name"]).unwrap_or("attachment"),
            "mime": text(&file["mime"]).unwrap_or("application/octet-stream"),
            "size": file["size"].as_f64().unwrap_or_default(),
        }))
    });
    let files: Vec<Value> = files.collect();
    let body = item["text"].as_str().unwrap_or_default();
    if body.trim().is_empty() && files.is_empty() {
        return None;
    }
    let tries = item["attempts"].as_f64().unwrap_or_default();
    let is_refused = item["status"] == "failed" && tries < UNANSWERED;
    Some(json!({
        "id": id,
        "state": if is_refused { "rejected" } else { "uncertain" },
        "text": body,
        "channelId": text(&item["channelId"]),
        "threadRootId": text(&item["threadRootId"]),
        "replyToId": text(&item["replyToId"]),
        "createdAt": item["createdAt"].as_f64().map(|at| at as i64),
        "failureReason": text(&item["failureReason"]),
        "attachments": files,
    }))
}

fn plain(id: String, state: &str, body: &str, channel: Option<&str>, root: Option<&str>) -> Value {
    json!({"id": id, "state": state, "text": body, "channelId": channel, "threadRootId": root,
        "replyToId": null, "createdAt": null, "failureReason": null, "attachments": []})
}

fn draft(conversation: Option<&str>, body: &str) -> Value {
    let root = conversation.and_then(|key| key.strip_prefix("thread:"));
    let channel = conversation.filter(|_| root.is_none());
    let id = format!("draft:{}", conversation.unwrap_or("legacy"));
    plain(id, "draft", body, channel, root)
}

/// The unsent work of one person.
struct Account {
    server: Option<String>,
    user: Option<String>,
    items: Vec<Value>,
}

impl Account {
    /// Both kinds of keys name the same server, and one of them may end with a slash.
    fn is_of(&self, server: Option<&str>, user: Option<&str>) -> bool {
        let bare = |server: Option<&str>| server.map(|one| one.trim_end_matches('/').to_owned());
        bare(self.server.as_deref()) == bare(server) && self.user.as_deref() == user
    }
}

/// Nothing if the store has no unsent work. 1.9.2 may have left some of an earlier account.
pub fn recovery(entries: &Entries) -> Option<String> {
    // By whom they belong to, in the order in which they come.
    let mut accounts: Vec<Account> = vec![];
    for (key, value) in entries {
        let (is_draft, prefix) = if key.starts_with(DRAFT) {
            (true, DRAFT)
        } else if key.starts_with(OUTBOX) {
            (false, OUTBOX)
        } else {
            continue;
        };
        let (server, user, conversation) = owner(key, prefix);
        let items: Vec<Value> = if is_draft {
            vec![draft(conversation.as_deref(), value)]
        } else {
            match serde_json::from_str::<Value>(value) {
                Ok(Value::Array(items)) => items.iter().filter_map(queued).collect(),
                // Nobody can say which messages these were. The person still can.
                _ => vec![plain("damaged".into(), "uncertain", value, None, None)],
            }
        };
        if items.is_empty() {
            continue;
        }
        let own = accounts
            .iter_mut()
            .find(|own| own.is_of(server.as_deref(), user.as_deref()));
        match own {
            Some(own) => own.items.extend(items),
            None => accounts.push(Account {
                server,
                user,
                items,
            }),
        }
    }
    if accounts.is_empty() {
        return None;
    }
    let accounts = accounts
        .into_iter()
        .map(|own| json!({"server": own.server, "userId": own.user, "items": own.items}));
    let accounts: Vec<Value> = accounts.collect();
    let file = json!({"format": "aulora-recovery-snapshot", "version": 1, "accounts": accounts});
    Some(file.to_string())
}
