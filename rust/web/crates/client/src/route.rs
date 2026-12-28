//! Every durable object has one address, whichever feature draws it. Features
//! link to each other with these and never build a path by hand.
use aulora_api::Id;
use std::fmt;

macro_rules! text {
    ($(#[$doc:meta])* $name:ident, $max:literal, $valid:expr) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub struct $name(String);
        impl $name {
            pub fn new(value: &str) -> Option<Self> {
                let valid: fn(&str) -> bool = $valid;
                ((1..=$max).contains(&value.len()) && valid(value)).then(|| Self(value.into()))
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

text!(
    /// A GitHub owner or repository name.
    Name,
    100,
    |v| v != "."
        && v != ".."
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
);
text!(
    /// A page of the settings or the administration.
    Section,
    40,
    |v| v.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
);
text!(
    /// A calendar day, `2026-12-28`.
    Day,
    10,
    day
);

fn day(text: &str) -> bool {
    let shape = text.len() == 10
        && text.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    let number = |from: usize| text[from..from + 2].parse::<u8>().unwrap_or(0);
    shape && (1..=12).contains(&number(5)) && (1..=31).contains(&number(8))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Home,
    ForYou,
    Chat,
    Channel(Id),
    Message {
        channel: Id,
        message: Id,
    },
    Thread {
        channel: Id,
        root: Id,
    },
    Call(Id),
    Person(Id),
    Meetings,
    Meeting(Id),
    Transcript(Id),
    Boards,
    Board(Id),
    Card {
        board: Id,
        card: Id,
    },
    Notes,
    Note(Id),
    NoteHistory(Id),
    GitHub,
    Repository {
        owner: Name,
        name: Name,
    },
    Issue {
        owner: Name,
        name: Name,
        number: u32,
    },
    Pull {
        owner: Name,
        name: Name,
        number: u32,
    },
    Calendar,
    CalendarDay(Day),
    Event(Id),
    Drive,
    File(Id),
    Settings(Option<Section>),
    Admin(Option<Section>),
    Invite(Id),
}

/// What happens to a route that was open when the page went away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restore {
    /// Open it again. The server decides anew whether it may be seen.
    Reopen,
    /// Never by itself: it acts, or it shouldn't appear on a shared screen.
    Never,
}

impl Route {
    pub fn parse(path: &str) -> Option<Self> {
        let id = |text: &str| Id::new(text);
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        Some(match parts[..] {
            [] => Self::Home,
            ["for-you"] => Self::ForYou,
            ["chat"] => Self::Chat,
            ["chat", c] => Self::Channel(id(c)?),
            ["chat", c, "message", m] => Self::Message {
                channel: id(c)?,
                message: id(m)?,
            },
            ["chat", c, "thread", r] => Self::Thread {
                channel: id(c)?,
                root: id(r)?,
            },
            ["calls", c] => Self::Call(id(c)?),
            ["people", p] => Self::Person(id(p)?),
            ["meetings"] => Self::Meetings,
            ["meetings", m] => Self::Meeting(id(m)?),
            ["transcripts", t] => Self::Transcript(id(t)?),
            ["board"] => Self::Boards,
            ["board", b] => Self::Board(id(b)?),
            ["board", b, "card", c] => Self::Card {
                board: id(b)?,
                card: id(c)?,
            },
            ["notes"] => Self::Notes,
            ["notes", n] => Self::Note(id(n)?),
            ["notes", n, "history"] => Self::NoteHistory(id(n)?),
            ["github"] => Self::GitHub,
            ["github", owner, name] => Self::Repository {
                owner: Name::new(owner)?,
                name: Name::new(name)?,
            },
            ["github", owner, name, "issues", number] => Self::Issue {
                owner: Name::new(owner)?,
                name: Name::new(name)?,
                number: count(number)?,
            },
            ["github", owner, name, "pull", number] => Self::Pull {
                owner: Name::new(owner)?,
                name: Name::new(name)?,
                number: count(number)?,
            },
            ["calendar"] => Self::Calendar,
            ["calendar", "day", day] => Self::CalendarDay(Day::new(day)?),
            ["calendar", "event", event] => Self::Event(id(event)?),
            ["drive"] => Self::Drive,
            ["drive", file] => Self::File(id(file)?),
            ["settings"] => Self::Settings(None),
            ["settings", section] => Self::Settings(Some(Section::new(section)?)),
            ["admin"] => Self::Admin(None),
            ["admin", section] => Self::Admin(Some(Section::new(section)?)),
            ["invite", code] => Self::Invite(id(code)?),
            _ => return None,
        })
    }

    /// The name of the [`Feature`](crate::Feature) that draws it. `Home` is
    /// the shell's own.
    pub fn feature(&self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::ForYou
            | Self::Chat
            | Self::Channel(_)
            | Self::Message { .. }
            | Self::Thread { .. }
            | Self::Person(_) => "chat",
            Self::Call(_) => "calls",
            Self::Meetings | Self::Meeting(_) | Self::Transcript(_) => "meetings",
            Self::Boards | Self::Board(_) | Self::Card { .. } => "board",
            Self::Notes | Self::Note(_) | Self::NoteHistory(_) => "notes",
            Self::GitHub | Self::Repository { .. } | Self::Issue { .. } | Self::Pull { .. } => {
                "github"
            }
            Self::Calendar | Self::CalendarDay(_) | Self::Event(_) => "calendar",
            Self::Drive | Self::File(_) => "drive",
            Self::Settings(_) => "settings",
            Self::Admin(_) => "admin",
            Self::Invite(_) => "invite",
        }
    }

    /// Routes with the same view share one, with its scroll position and
    /// drafts. A link to a message moves inside its channel's view.
    pub fn view(&self) -> Self {
        match self {
            Self::Message { channel, .. } => Self::Channel(channel.clone()),
            Self::Card { board, .. } => Self::Board(board.clone()),
            Self::CalendarDay(_) => Self::Calendar,
            other => other.clone(),
        }
    }

    pub fn restore(&self) -> Restore {
        match self {
            Self::Call(_) | Self::Invite(_) | Self::Admin(_) => Restore::Never,
            _ => Restore::Reopen,
        }
    }
}

/// One spelling for each number, so that an object has one address.
fn count(text: &str) -> Option<u32> {
    let number: u32 = text.parse().ok()?;
    (number > 0 && number.to_string() == text).then_some(number)
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Home => f.write_str("/"),
            Self::ForYou => f.write_str("/for-you"),
            Self::Chat => f.write_str("/chat"),
            Self::Channel(c) => write!(f, "/chat/{c}"),
            Self::Message { channel, message } => write!(f, "/chat/{channel}/message/{message}"),
            Self::Thread { channel, root } => write!(f, "/chat/{channel}/thread/{root}"),
            Self::Call(c) => write!(f, "/calls/{c}"),
            Self::Person(p) => write!(f, "/people/{p}"),
            Self::Meetings => f.write_str("/meetings"),
            Self::Meeting(m) => write!(f, "/meetings/{m}"),
            Self::Transcript(t) => write!(f, "/transcripts/{t}"),
            Self::Boards => f.write_str("/board"),
            Self::Board(b) => write!(f, "/board/{b}"),
            Self::Card { board, card } => write!(f, "/board/{board}/card/{card}"),
            Self::Notes => f.write_str("/notes"),
            Self::Note(n) => write!(f, "/notes/{n}"),
            Self::NoteHistory(n) => write!(f, "/notes/{n}/history"),
            Self::GitHub => f.write_str("/github"),
            Self::Repository { owner, name } => write!(f, "/github/{owner}/{name}"),
            Self::Issue {
                owner,
                name,
                number,
            } => write!(f, "/github/{owner}/{name}/issues/{number}"),
            Self::Pull {
                owner,
                name,
                number,
            } => write!(f, "/github/{owner}/{name}/pull/{number}"),
            Self::Calendar => f.write_str("/calendar"),
            Self::CalendarDay(day) => write!(f, "/calendar/day/{day}"),
            Self::Event(e) => write!(f, "/calendar/event/{e}"),
            Self::Drive => f.write_str("/drive"),
            Self::File(file) => write!(f, "/drive/{file}"),
            Self::Settings(None) => f.write_str("/settings"),
            Self::Settings(Some(section)) => write!(f, "/settings/{section}"),
            Self::Admin(None) => f.write_str("/admin"),
            Self::Admin(Some(section)) => write!(f, "/admin/{section}"),
            Self::Invite(code) => write!(f, "/invite/{code}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One of each. `feature` has no wildcard, so a new route fails to build
    /// there first. Add it here too.
    const PATHS: [&str; 31] = [
        "/",
        "/for-you",
        "/chat",
        "/chat/c1",
        "/chat/c1/message/m1",
        "/chat/c1/thread/m1",
        "/calls/c1",
        "/people/u1",
        "/meetings",
        "/meetings/m1",
        "/transcripts/t1",
        "/board",
        "/board/b1",
        "/board/b1/card/c1",
        "/notes",
        "/notes/n1",
        "/notes/n1/history",
        "/github",
        "/github/octo/Trail.rs",
        "/github/octo/trail/issues/7",
        "/github/octo/trail/pull/176",
        "/calendar",
        "/calendar/day/2026-12-28",
        "/calendar/event/e1",
        "/drive",
        "/drive/f1",
        "/settings",
        "/settings/two-factor",
        "/admin",
        "/admin/members",
        "/invite/Abc-123",
    ];

    #[test]
    fn every_route_survives_its_address() {
        let mut seen = std::collections::HashSet::new();
        for path in PATHS {
            let route = Route::parse(path).unwrap_or_else(|| panic!("{path}"));
            assert_eq!(route.to_string(), path);
            assert!(seen.insert(route));
        }
    }

    #[test]
    fn a_bad_address_is_not_found_rather_than_guessed() {
        for path in [
            "/nope",
            "/chat/a:b",
            "/chat/c1/m1",
            "/chat/%2e%2e",
            "/github/../x",
            "/github/a/b/pull/0",
            "/github/a/b/pull/007",
            "/github/a/b/pull/-1",
            "/calendar/day/2026-13-01",
            "/calendar/day/2026-1-001",
            "/calendar/day/2026-é-01",
            "/settings/../admin",
            "/settings/Two",
            "/call/guest",
        ] {
            assert_eq!(Route::parse(path), None, "{path}");
        }
        assert_eq!(Route::parse("/chat/"), Some(Route::Chat));
    }

    #[test]
    fn a_link_into_a_view_keeps_the_view() {
        let message = Route::parse("/chat/c1/message/m1").unwrap();
        assert_eq!(message.view(), Route::parse("/chat/c1").unwrap());
        assert_eq!(message.feature(), message.view().feature());
    }

    #[test]
    fn nothing_that_acts_reopens_by_itself() {
        for path in ["/calls/c1", "/invite/x", "/admin/members"] {
            assert_eq!(Route::parse(path).unwrap().restore(), Restore::Never);
        }
        let channel = Route::parse("/chat/c1").unwrap();
        assert_eq!(channel.restore(), Restore::Reopen);
    }
}
