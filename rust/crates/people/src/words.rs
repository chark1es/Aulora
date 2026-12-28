//! What the server means, in words that every app shares.

use aulora_api::{
    access::Role,
    people::{Person, Presence, Status},
};

pub fn status(status: Status) -> &'static str {
    match status {
        Status::Online => "Online",
        Status::Idle => "Away",
        Status::Dnd => "Do not disturb",
        Status::Offline => "Offline",
    }
}

/// What someone says about themselves, for as long as they want. `now` is the server's time.
pub fn saying(presence: &Presence, now: i64) -> Option<&str> {
    let text = presence.text.as_ref()?;
    let holds = text.until.is_none_or(|until| until > now);
    Some(text.text.trim()).filter(|text| holds && !text.is_empty())
}

/// Both of them in one line.
pub fn presence(presence: &Presence, now: i64) -> String {
    let status = status(presence.status);
    match saying(presence, now) {
        Some(text) => format!("{status} · {text}"),
        None => status.to_owned(),
    }
}

/// What someone is in this workspace: owner, bot, their roles from the highest one on, and
/// whether they are in a timeout. Empty for most people.
pub fn standing(person: &Person, roles: &[Role], now: i64) -> String {
    let Some(member) = &person.member else {
        return "Not in this workspace".to_owned();
    };
    let mut parts = vec![];
    if member.owner {
        parts.push("Owner");
    }
    if member.bot {
        parts.push("Bot");
    }
    let held = roles.iter().filter(|role| member.roles.contains(&role.id));
    let mut held: Vec<&Role> = held.collect();
    held.sort_by_key(|role| std::cmp::Reverse(role.position));
    parts.extend(held.iter().map(|role| role.name.as_str()));
    if member.timeout_until.is_some_and(|until| until > now) {
        parts.push("In a timeout");
    }
    parts.join(", ")
}
