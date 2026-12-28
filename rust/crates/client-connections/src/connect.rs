//! Accounts at other services: how each one stands, what can be done, and what to say first.

use aulora_api::connections::{Access, Connection, Lost, Pending, Service, State};

use crate::{
    day::{Offset, local},
    words::ahead,
};

pub fn name(service: Service) -> &'static str {
    match service {
        Service::Github => "GitHub",
        Service::GoogleCalendar => "Google Calendar",
        Service::GoogleDrive => "Google Drive",
    }
}

/// What the person gets, and what Aulora may do then. Show it before the browser opens.
pub fn about(service: Service, access: Access) -> &'static str {
    match (service, access) {
        (Service::Github, _) => {
            "See your repositories, issues and pull requests, and comment on them. Aulora sees \
             only the repositories that its GitHub App was installed for. Nobody else sees what \
             your account can see, unless you share a link."
        }
        (Service::GoogleCalendar, Access::Read) => {
            "See your events beside your meetings. Aulora only reads your calendar, and nobody \
             else sees it."
        }
        (Service::GoogleCalendar, Access::Write) => {
            "Create, change and delete events, and put meetings into your calendar. Aulora \
             changes nothing by itself, except its own copies of meetings."
        }
        (Service::GoogleDrive, _) => {
            "Pick files from Google Drive to use here. Aulora sees only the files that you pick."
        }
    }
}

/// What a person can do about a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    Connect(Access),
    /// Allow changes too.
    Allow,
    /// Drive only.
    PickMore,
    Disconnect,
}

impl Offer {
    pub fn button(self) -> &'static str {
        match self {
            Self::Connect(_) => "Connect",
            Self::Allow => "Allow changes",
            Self::PickMore => "Pick more files",
            Self::Disconnect => "Disconnect",
        }
    }

    /// What to ask the service for. Nothing for [`Offer::Disconnect`].
    pub fn access(self) -> Option<Access> {
        match self {
            Self::Connect(access) => Some(access),
            Self::Allow | Self::PickMore => Some(Access::Write),
            Self::Disconnect => None,
        }
    }
}

/// The first one is what most people want.
pub fn offers(connection: &Connection) -> Vec<Offer> {
    let service = connection.service;
    let least = match service {
        Service::GoogleCalendar => Access::Read,
        Service::Github | Service::GoogleDrive => Access::Write,
    };
    let there = connection.id.is_some();
    let mut offers = match connection.state {
        State::Unavailable => vec![],
        State::NotConnected => vec![Offer::Connect(least)],
        // It gets back what it had.
        State::Lost => vec![Offer::Connect(connection.access.unwrap_or(least))],
        State::Active if service == Service::GoogleDrive => vec![Offer::PickMore],
        State::Active if connection.access == Some(Access::Read) => vec![Offer::Allow],
        State::Active => vec![],
    };
    if there {
        offers.push(Offer::Disconnect);
    }
    offers
}

/// Whether the section for a service has anything to show.
pub fn is_active(connection: Option<&Connection>) -> bool {
    connection.is_some_and(|one| one.state == State::Active)
}

/// How a connection stands, in one or two sentences.
pub fn stand(connection: &Connection, now: i64, offset: Offset) -> String {
    let (service, account) = (name(connection.service), connection.account.as_ref());
    let account = account.map(|account| account.name.as_str());
    match (connection.state, account) {
        (State::Unavailable, Some(account)) => format!(
            "{service} is turned off here. Your connection with {account} is kept and not used."
        ),
        (State::Unavailable, None) => format!("{service} isn’t set up on this server."),
        (State::NotConnected, _) => "Not connected".into(),
        (State::Lost, account) => {
            let why: String = match connection.lost {
                Some(Lost::Retired) => {
                    "Aulora doesn’t use personal access tokens any more. Connect GitHub again to \
                     go on."
                        .into()
                }
                Some(Lost::Revoked) | None => format!("{service} has ended the connection."),
            };
            match account {
                Some(account) => format!("{why} Use the same account again: {account}."),
                None => why,
            }
        }
        (State::Active, account) => {
            let mut words = format!("Connected as {}", account.unwrap_or("an unknown account"));
            if let Some(at) = connection.connected_at {
                let today = local(now, offset).0;
                words.push_str(&format!(" since {}", local(at, offset).0.short(today)));
            }
            if let Some(until) = connection.resting_until.filter(|until| *until > now) {
                let left = ahead(until, now);
                words.push_str(&format!(
                    ". {service} asked for a pause. Aulora goes on {left}"
                ));
            }
            words
        }
    }
}

/// The question after the browser came back. Nothing is used before the answer.
pub fn confirm(pending: &Pending) -> String {
    let (service, account) = (name(pending.service), &pending.account.name);
    let more = match (pending.service, pending.access, pending.picked) {
        (Service::GoogleDrive, _, 1) => " with the file that you picked",
        (Service::GoogleDrive, _, 2..) => " with the files that you picked",
        (Service::GoogleCalendar, Access::Write, _) => " and let Aulora change it",
        _ => "",
    };
    format!("Connect {service} as {account}{more}?")
}

/// Before someone disconnects: what goes.
pub fn goes(service: Service) -> &'static str {
    match service {
        Service::Github => {
            "Aulora forgets everything that it read with your GitHub account. Comments that you \
             sent stay on GitHub, and links that you shared keep their titles."
        }
        Service::GoogleCalendar => {
            "Your events are no longer shown in Aulora, and stay in Google Calendar. Copies of \
             meetings stay there too, and Aulora no longer keeps them up to date."
        }
        Service::GoogleDrive => {
            "Aulora can no longer read or change the files that you picked. They stay in Google \
             Drive."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        calendar::tests::{at, id},
        day::{MINUTE, tests::utc},
    };
    use aulora_api::connections::Account;

    fn connection(service: Service, state: State) -> Connection {
        let there = state != State::NotConnected;
        Connection {
            service,
            state,
            id: there.then(|| id("c1")),
            account: there.then(|| Account {
                id: "7".into(),
                name: "mira".into(),
            }),
            access: there.then_some(Access::Write),
            lost: None,
            connected_at: None,
            resting_until: None,
        }
    }

    #[test]
    fn it_offers_what_the_server_accepts() {
        let github = |state| offers(&connection(Service::Github, state));
        assert_eq!(github(State::NotConnected), [Offer::Connect(Access::Write)]);
        assert_eq!(github(State::Active), [Offer::Disconnect]);
        // Turned off, and there is something to take back.
        assert_eq!(github(State::Unavailable), [Offer::Disconnect]);
        let mut calendar = connection(Service::GoogleCalendar, State::NotConnected);
        assert_eq!(offers(&calendar), [Offer::Connect(Access::Read)]);
        calendar = connection(Service::GoogleCalendar, State::Active);
        calendar.access = Some(Access::Read);
        assert_eq!(offers(&calendar), [Offer::Allow, Offer::Disconnect]);
        calendar.state = State::Lost;
        assert_eq!(offers(&calendar)[0], Offer::Connect(Access::Read));
        let mut never = connection(Service::GoogleDrive, State::Unavailable);
        never.id = None;
        assert!(offers(&never).is_empty());
    }

    #[test]
    fn it_says_how_a_connection_stands() {
        let now = at("2027-06-24", 600);
        let mut one = connection(Service::Github, State::Active);
        one.connected_at = Some(at("2027-06-01", 0));
        assert_eq!(stand(&one, now, &utc), "Connected as mira since 1 June");
        one.resting_until = Some(now + 5 * MINUTE);
        assert!(stand(&one, now, &utc).ends_with("goes on in 5 min"));
        one.state = State::Lost;
        assert!(stand(&one, now, &utc).ends_with("same account again: mira."));
        one.lost = Some(Lost::Retired);
        assert!(stand(&one, now, &utc).contains("personal access tokens"));
        one.state = State::Unavailable;
        assert!(stand(&one, now, &utc).contains("kept and not used"));
    }

    #[test]
    fn it_asks_with_the_name_of_the_account() {
        let pending = Pending {
            id: id("p1"),
            service: Service::GoogleCalendar,
            account: Account {
                id: "7".into(),
                name: "mira@example.org".into(),
            },
            access: Access::Read,
            picked: 0,
            expires_at: 0,
        };
        assert_eq!(
            confirm(&pending),
            "Connect Google Calendar as mira@example.org?"
        );
    }
}
