//! What a notice says.

use aulora_api::{Id, chat::Message, connections::Service, github, notifications::Deed};
use aulora_client_chat::{Names, markup};

use crate::{Content, Kind, Known};

/// Longer texts are cut. Systems show less than this.
const LONGEST: usize = 240;

pub(crate) fn cut(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let text = words.join(" ");
    match text.char_indices().nth(LONGEST) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text,
    }
}

/// The text of a message on one line. Names stay as they were written.
pub(crate) fn text(message: &Message) -> String {
    let body = message.body.as_deref().unwrap_or_default();
    let text = cut(&markup::plain(&markup::parse(body, &Names::default())));
    match message.attachments.len() {
        _ if !text.is_empty() => text,
        0 => "New message".into(),
        1 => "Sent a file".into(),
        many => format!("Sent {many} files"),
    }
}

/// Where a message is, as in "Kai in #general". Nothing for a conversation with one person.
pub(crate) fn place(account: &dyn Known, channel: &Id, thread: bool) -> Option<String> {
    let channel = account.lists().channel(channel)?;
    let title = match &channel.name {
        Some(name) => format!("#{name}"),
        None if channel.people.len() > 2 => account.lists().title(channel),
        None if thread => return Some("a thread".into()),
        None => return None,
    };
    Some(if thread {
        format!("a thread in {title}")
    } else {
        title
    })
}

pub(crate) fn from(who: &str, place: Option<&str>) -> String {
    match place {
        Some(place) => format!("{who} in {place}"),
        None => who.to_owned(),
    }
}

pub(crate) fn deed(who: &str, deed: Deed) -> String {
    match deed {
        Deed::Assigned => format!("{who} assigned a card to you"),
        Deed::Mentioned => format!("{who} mentioned you on a card"),
        Deed::Commented => format!("{who} commented on a card"),
        Deed::Missed => format!("Missed call from {who}"),
        // These name what they are about, and not a person.
        Deed::Planned
        | Deed::Moved
        | Deed::Cancelled
        | Deed::Opened
        | Deed::Requested
        | Deed::Lost
        | Deed::Told => "Something waits for you".into(),
    }
}

pub(crate) fn missed(who: &str, count: u32) -> String {
    match count {
        0 | 1 => deed(who, Deed::Missed),
        many => format!("{many} missed calls from {who}"),
    }
}

pub(crate) fn service(service: Service) -> &'static str {
    match service {
        Service::Github => "GitHub",
        Service::GoogleCalendar => "Google Calendar",
        Service::GoogleDrive => "Google Drive",
    }
}

pub(crate) fn waits(reason: github::Reason) -> &'static str {
    match reason {
        github::Reason::ReviewRequested => "A review is waiting for you",
        github::Reason::ChangesRequested => "Changes were requested",
        github::Reason::Assigned => "Assigned to you",
    }
}

/// Everything that a notice could say. [`Said::within`] leaves out what it may not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Said {
    pub title: String,
    pub body: String,
    /// The same without content, for [`Content::Who`].
    pub plain: (String, String),
}

impl Said {
    /// Nothing in it is private.
    pub fn open(title: String, body: String) -> Self {
        Self {
            plain: (title.clone(), body.clone()),
            title,
            body,
        }
    }

    /// The title and the body. `server` is there if someone has more than one account.
    pub fn within(self, content: Content, kind: Kind, server: Option<&str>) -> (String, String) {
        let (title, body) = match content {
            Content::Full => (self.title, self.body),
            Content::Who => self.plain,
            // Not even which server it is.
            Content::Nothing => {
                let body = match kind {
                    Kind::Ring => "Someone is calling you.",
                    _ => "Something new is waiting for you.",
                };
                return ("Aulora".into(), body.into());
            }
        };
        match server {
            Some(server) => (format!("{title} · {server}"), body),
            None => (title, body),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_cut_between_letters() {
        assert_eq!(cut("a\n\n  b"), "a b");
        let long = "ö".repeat(LONGEST + 1);
        assert_eq!(cut(&long), format!("{}…", "ö".repeat(LONGEST)));
        assert_eq!(cut(&"ö".repeat(LONGEST)), "ö".repeat(LONGEST));
    }

    #[test]
    fn nothing_private_is_left_if_someone_chose_that() {
        let said = Said {
            title: "Kai in #general".into(),
            body: "The secret".into(),
            plain: ("Kai in #general".into(), "New message".into()),
        };
        let within = |content| {
            let said = said.clone();
            said.within(content, Kind::Message, Some("Ridgeline"))
        };
        let (title, body) = within(Content::Full);
        assert_eq!(title, "Kai in #general · Ridgeline");
        assert_eq!(body, "The secret");
        assert_eq!(within(Content::Who).1, "New message");
        let (title, body) = within(Content::Nothing);
        assert_eq!(title, "Aulora");
        assert!(!body.contains("secret") && !body.contains("Kai"));
    }
}
