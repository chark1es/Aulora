//! What a server says, for tests. All of it is made up.

use aulora_api::Id;
use serde_json::{Value, json};

pub fn id(text: &str) -> Id {
    Id::new(text).unwrap()
}

pub fn channel(name: &str, kind: &str, position: i32) -> Value {
    json!({
        "id": name, "kind": kind, "category": null, "name": name, "topic": null,
        "position": position, "private": false, "archived": false, "joined": true,
        "permissions": "0", "people": [],
    })
}

pub fn direct(name: &str, people: &[&str]) -> Value {
    let mut direct = channel(name, "dm", 0);
    direct["name"] = Value::Null;
    direct["people"] = json!(people);
    direct
}

pub fn access(channels: &[Value], more: bool) -> Value {
    json!({
        "me": {"user": "mira", "owner": false, "nickname": null, "roles": [],
            "timeoutUntil": null, "permissions": "0", "sections": []},
        "channels": channels, "more": more,
    })
}

pub fn workspace(categories: &[Value], channels: &[Value]) -> Value {
    json!({
        "workspace": {"id": "w", "name": "Ridgeline", "description": "", "iconSeed": "s",
            "logo": null, "owners": [], "inviteOnly": true, "voiceEnabled": true,
            "videoEnabled": true, "screenShareEnabled": true, "maxCallParticipants": 10,
            "addons": []},
        "roles": [], "categories": categories, "access": access(channels, false),
    })
}

pub fn user(member: bool, directs: &[Value], more: bool) -> Value {
    json!({"member": member, "directs": directs, "more": more, "preferences": []})
}

pub fn person(user: &str, name: &str, nickname: Option<&str>) -> Value {
    json!({
        "user": user, "name": name, "avatar": null,
        "member": {"user": user, "owner": false, "bot": false, "nickname": nickname,
            "roles": [], "joinedAt": 0, "timeoutUntil": null},
        "presence": {"user": user, "status": "online", "text": null, "version": 1},
    })
}
