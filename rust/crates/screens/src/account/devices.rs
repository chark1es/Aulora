//! Where someone is signed in, and which devices get notices.

use aulora_api::{
    identity::{Session, Sessions},
    notifications::{Devices, PushDevice},
};
use aulora_settings::Page;

use super::{Act, Seen, listed};
use crate::{
    Numbers,
    view::{Spot, View},
};

fn platform(name: &str) -> &str {
    match name {
        "android" => "Android",
        "ios" => "iPhone or iPad",
        "macos" => "Mac",
        "windows" => "Windows",
        "linux" => "Linux",
        "web" => "Browser",
        other => other,
    }
}

fn called(name: &str) -> &str {
    let name = name.trim();
    if name.is_empty() {
        "Unnamed device"
    } else {
        name
    }
}

/// How long ago, in the largest whole unit.
fn ago(seen: i64, now: i64) -> String {
    let minutes = (now - seen).max(0) / 60_000;
    let (count, unit) = match minutes {
        0..5 => return "just now".into(),
        5..60 => (minutes, "minute"),
        60..1_440 => (minutes / 60, "hour"),
        _ => (minutes / 1_440, "day"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

impl Seen<'_> {
    fn time(&self) -> i64 {
        let server = self.account.server_time(self.now.ticks);
        server.unwrap_or(self.now.unix)
    }

    pub(super) fn devices(&self, numbers: &mut Numbers) -> View {
        let answer = self.settings.answer(&Sessions {});
        let mut list = self.list(numbers, "devices");
        list.heading("Signed in");
        let mut sessions: Vec<&Session> = answer.value.into_iter().flatten().collect();
        sessions.sort_by_key(|session| !session.current);
        for session in &sessions {
            let name = called(&session.device.name);
            let key = format!("session {}", session.id);
            if session.current {
                // This one has a button of its own, on the screen before.
                list.row(&key, name, "This phone");
                continue;
            }
            if self.ending == Some(&session.id) {
                list.row(&key, name, "Signing out…");
                continue;
            }
            let detail = format!(
                "{}, last used {}",
                platform(&session.device.platform),
                ago(session.seen_at, self.time())
            );
            let question = self.ask(
                format!("Sign out {name}?"),
                "Everything of this workspace is deleted there as soon as it is online, also what it \
                 hasn’t sent.",
                "Sign out",
                Act::EndSession(session.id.clone()),
            );
            list.tap(&key, name, detail, question, "Sign out");
        }
        if sessions.len() > 1 {
            let question = self.ask(
                "Sign out every other device?".into(),
                "Everything of this workspace is deleted on each of them as soon as it is online, \
                 also what it hasn’t sent.",
                "Sign them out",
                Act::EndOthers,
            );
            let title = "Sign out every other device";
            list.tap("others", title, "", question, "Sign out")
                .is_danger = true;
        }
        list.heading("Gets notices");
        let woken = self.settings.answer(&Devices {}).value;
        if woken.is_some_and(Vec::is_empty) {
            list.row(
                "nothing",
                "No device",
                "None of yours is told about anything",
            );
        }
        for device in woken.into_iter().flatten() {
            let name = called(device.name.as_deref().unwrap_or(platform(&device.platform)));
            let key = format!("device {}", device.id);
            if self.ending == Some(&device.id) {
                list.row(&key, name, "Removing…");
                continue;
            }
            let question = self.ask(
                format!("No notices on {name}?"),
                "It stays signed in. It gets notices again once someone allows them there.",
                "Remove",
                Act::RemoveDevice(device.id.clone()),
            );
            list.tap(&key, name, self.woken(device), question, "Remove");
        }
        let mut view = listed("Devices", vec![], list.rows);
        view.shape.spot = Some(Spot::Devices(self.account.number));
        view.status = self.status(&Page::Devices, &answer);
        view
    }

    fn woken(&self, device: &PushDevice) -> String {
        let seen = if device.current {
            "This phone".to_owned()
        } else {
            format!("Last seen {}", ago(device.seen_at, self.time()))
        };
        if device.push {
            seen
        } else {
            format!("{seen}. Nothing can wake it now.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_since_something_is_short() {
        const MINUTE: i64 = 60_000;
        for (minutes, words) in [
            (-3, "just now"),
            (4, "just now"),
            (5, "5 minutes ago"),
            (60, "1 hour ago"),
            (47 * 60, "1 day ago"),
            (48 * 60, "2 days ago"),
        ] {
            assert_eq!(ago(0, minutes * MINUTE), words);
        }
    }
}
