//! The audit log for people: what an entry is about, and what changed.

use aulora_api::{
    Id,
    access::{Addon, AuditEntry, Permissions},
};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    grants::parse_rights,
    words::{RIGHTS, addon},
};

/// What someone can look for: the words, and what [`Audit`](aulora_api::access::Audit) takes as
/// its action. The first one is everything.
pub const GROUPS: [(&str, &str); 14] = [
    ("Everything", ""),
    ("People", "member."),
    ("Owners", "owner."),
    ("Roles", "role."),
    ("Channels", "channel."),
    ("Categories", "category."),
    ("Invites", "invite."),
    ("Who can join without an invite", "allowlist."),
    ("The workspace", "server."),
    ("Features", "addons."),
    ("Bots", "bot."),
    ("Webhooks", "webhook."),
    ("The server", "instance."),
    ("Mail", "email."),
];

/// What an ID in the log belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Person,
    Role,
    Channel,
    Category,
}

/// How an app says these. It knows the names, and the clock of whoever reads it.
pub trait Speaker {
    /// Nothing if it isn't there any more.
    fn name(&self, kind: Kind, id: &Id) -> Option<String>;
    fn time(&self, at: i64) -> String;
}

/// What the entry is about, if that has a name.
pub fn about(entry: &AuditEntry, speaker: &impl Speaker) -> Option<String> {
    let id = Id::new(entry.target.as_deref()?)?;
    let (group, _) = entry.action.split_once('.')?;
    let kind = match group {
        "member" | "owner" | "account" | "factor" => Kind::Person,
        "role" => Kind::Role,
        "channel" => Kind::Channel,
        "category" => Kind::Category,
        _ => return None,
    };
    speaker.name(kind, &id)
}

/// A line for each thing that the entry says besides. It never leaves out what it doesn't know.
pub fn details(entry: &AuditEntry, speaker: &impl Speaker) -> Vec<String> {
    let Value::Object(all) = &entry.metadata else {
        return vec![];
    };
    let mut lines = match (all.get("from"), all.get("to")) {
        (Some(from), Some(to)) if from != to => change(&entry.action, from, to, speaker),
        _ => vec![],
    };
    let rest = all.iter().filter(|(key, _)| *key != "from" && *key != "to");
    let mut rest: Vec<_> = rest.collect();
    // How a map is ordered depends on what else is built with it.
    rest.sort_unstable_by_key(|(key, _)| *key);
    let rest = rest.into_iter();
    lines.extend(rest.map(|(key, value)| line(key, value, speaker)));
    lines
}

/// An entry that is one change as a whole.
fn change(action: &str, from: &Value, to: &Value, speaker: &impl Speaker) -> Vec<String> {
    let rights = |value: &Value| parse_rights(value.as_str()?);
    if action.starts_with("role.")
        && let (Some(from), Some(to)) = (rights(from), rights(to))
    {
        let lines = [("Added", to.without(from)), ("Removed", from.without(to))];
        let lines = lines.into_iter().filter(|(_, rights)| !rights.is_empty());
        return lines
            .map(|(words, rights)| format!("{words}: {}", list(rights)))
            .collect();
    }
    let place = match action {
        "channel.move" => Some(Kind::Category),
        "webhook.update" => Some(Kind::Channel),
        _ => None,
    };
    let say = |value: &Value| {
        let Some(place) = place else {
            return plain(value);
        };
        match value.as_str().and_then(Id::new) {
            Some(id) => {
                let found = speaker.name(place, &id);
                found.unwrap_or_else(|| "one that is gone".into())
            }
            None => "none".into(),
        }
    };
    vec![format!("From {} to {}", say(from), say(to))]
}

fn line(key: &str, value: &Value, speaker: &impl Speaker) -> String {
    let name = label(key);
    if let (Some(from), Some(to)) = (value.get("from"), value.get("to")) {
        let (from, to) = (text(key, from, speaker), text(key, to, speaker));
        return format!("{name}: from {from} to {to}");
    }
    format!("{name}: {}", text(key, value, speaker))
}

/// `maxCallParticipants` becomes `Max call participants`.
fn label(key: &str) -> String {
    let known = match key {
        "auditDays" => "Days that the log is kept",
        "expiresAt" | "until" => "Until",
        "maxCallParticipants" => "Most people in a call",
        "signupEnabled" => "People can create an account",
        "inviteOnly" => "Only with an invite",
        "allowedEmailDomains" => "Email domains",
        "voiceEnabled" => "Calls",
        "videoEnabled" => "Cameras",
        "screenShareEnabled" => "Sharing the screen",
        "pipVideoEnabled" => "Pictures in the small call window",
        "videoReductionEnabled" => "Lower video on a poor connection",
        "addon" => "Feature",
        "addons" => "Features",
        "enabled" => "Switched on",
        "createdBy" => "Made by",
        "via" => "By way of",
        "count" => "How many",
        "user" => "Person",
        "permissions" | "grants" => "Rights",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    let mut words = String::new();
    for letter in key.chars() {
        if words.is_empty() {
            words.push(letter.to_ascii_uppercase());
        } else {
            if letter.is_ascii_uppercase() {
                words.push(' ');
            }
            words.push(letter.to_ascii_lowercase());
        }
    }
    words
}

fn text(key: &str, value: &Value, speaker: &impl Speaker) -> String {
    let named = |kind: Kind| {
        let id = Id::new(value.as_str()?)?;
        speaker.name(kind, &id)
    };
    let known = match key {
        "user" | "createdBy" => named(Kind::Person),
        "role" => named(Kind::Role),
        "channel" => named(Kind::Channel),
        "category" => named(Kind::Category),
        "expiresAt" | "until" => Some(value.as_i64().map_or_else(
            // A ban without an end, and a timeout that somebody has ended.
            || if key == "until" { "now" } else { "for good" }.to_owned(),
            |at| speaker.time(at),
        )),
        "permissions" | "grants" => value.as_str().and_then(parse_rights).map(list),
        "addon" => Addon::deserialize(value).ok().map(|one| addon(one).into()),
        "auditDays" if value.as_i64() == Some(0) => Some("for ever".into()),
        _ => None,
    };
    known.unwrap_or_else(|| plain(value))
}

fn plain(value: &Value) -> String {
    match value {
        Value::Null => "nothing".into(),
        Value::Bool(true) => "yes".into(),
        Value::Bool(false) => "no".into(),
        Value::String(text) if text.is_empty() => "nothing".into(),
        Value::String(text) => format!("“{text}”"),
        Value::Array(all) if all.is_empty() => "none".into(),
        Value::Array(all) => {
            let all: Vec<String> = all.iter().map(plain).collect();
            all.join(", ")
        }
        other => other.to_string(),
    }
}

/// Every right of these in words.
fn list(rights: Permissions) -> String {
    let all = RIGHTS.iter().flat_map(|(_, rights)| rights.iter());
    let own = all.filter(|(one, _)| rights.contains(*one));
    let own: Vec<&str> = own.map(|(_, words)| *words).collect();
    if own.is_empty() {
        "none".into()
    } else {
        own.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::access::Permission;
    use serde_json::json;

    struct Names;

    impl Speaker for Names {
        fn name(&self, kind: Kind, id: &Id) -> Option<String> {
            Some(match (kind, id.as_str()) {
                (Kind::Person, "theo") => "Theo Park".into(),
                (Kind::Role, "r1") => "Scouts".into(),
                (Kind::Category, "c1") => "Trails".into(),
                _ => return None,
            })
        }

        fn time(&self, at: i64) -> String {
            format!("<{at}>")
        }
    }

    fn said(action: &str, target: Option<&str>, metadata: Value) -> (Option<String>, Vec<String>) {
        let entry = AuditEntry {
            id: "1".into(),
            actor: None,
            action: action.into(),
            target: target.map(str::to_owned),
            metadata,
            at: 0,
        };
        (about(&entry, &Names), details(&entry, &Names))
    }

    #[test]
    fn an_entry_names_who_and_what_it_is_about() {
        let (about, lines) = said(
            "member.ban",
            Some("theo"),
            json!({"reason": "Spam", "expiresAt": 7}),
        );
        assert_eq!(about.as_deref(), Some("Theo Park"));
        assert_eq!(lines, ["Until: <7>", "Reason: “Spam”"]);
        let (_, lines) = said(
            "member.ban",
            None,
            json!({"reason": null, "expiresAt": null}),
        );
        assert_eq!(lines, ["Until: for good", "Reason: nothing"]);
        let (_, lines) = said("member.timeout", None, json!({"until": null}));
        assert_eq!(lines, ["Until: now"]);
        let (_, lines) = said("member.role.add", Some("theo"), json!({"role": "r1"}));
        assert_eq!(lines, ["Role: Scouts"]);
        // Somebody who is gone, and something that has no name.
        assert_eq!(said("member.kick", Some("nina"), json!({})), (None, vec![]));
        assert_eq!(said("invite.create", Some("theo"), json!({})).0, None);
    }

    #[test]
    fn a_change_says_what_was_there_before() {
        let bits = |all: &[Permission]| Permissions::of(all).bits().to_string();
        let from = bits(&[Permission::Speak, Permission::Stream]);
        let to = bits(&[Permission::Speak, Permission::Kick]);
        let (_, lines) = said("role.permissions", None, json!({"from": from, "to": to}));
        assert_eq!(
            lines,
            ["Added: Remove people", "Removed: Share a screen in calls"]
        );
        let (_, lines) = said("channel.move", None, json!({"from": "c1", "to": null}));
        assert_eq!(lines, ["From Trails to none"]);
        let settings = json!({
            "inviteOnly": {"from": true, "to": false},
            "auditDays": {"from": 90, "to": 0},
        });
        let (_, mut lines) = said("server.updateSettings", None, settings);
        lines.sort();
        assert_eq!(
            lines,
            [
                "Days that the log is kept: from 90 to for ever",
                "Only with an invite: from yes to no",
            ]
        );
    }

    #[test]
    fn what_nobody_knows_yet_is_said_too() {
        let metadata = json!({"someNewThing": ["a", 2]});
        let (_, lines) = said("later.version", None, metadata);
        assert_eq!(lines, ["Some new thing: “a”, 2"]);
        let metadata = json!({"addon": "kanban", "enabled": true});
        let (_, mut lines) = said("addons.setEnabled", None, metadata);
        lines.sort();
        assert_eq!(lines, ["Feature: Boards", "Switched on: yes"]);
    }
}
