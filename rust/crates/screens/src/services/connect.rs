//! Accounts at other services: what each may do, connecting one through the browser, and taking
//! that back. How a server is set up for them stays on a computer.

use aulora_api::{
    Code,
    connections::{Access, Connection, Service, State},
    files::AffectedLink,
};
use aulora_client_connections::{
    connect::{Offer, about, confirm, goes, name, offers, stand},
    words::count,
};
use aulora_connections::{Goal, Stage};

use super::{
    Act, Pane, open,
    seen::{Seen, listed, unread},
};
use crate::{
    Numbers,
    asking::Ask,
    view::{Action, Button, Shape, View},
};

const SERVICES: [Service; 3] = Service::ALL;

fn form(title: &str, text: String, buttons: Vec<Button>) -> View {
    View {
        shape: Shape {
            title: title.into(),
            text: Some(text),
            buttons,
            goes_back: true,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

impl Seen<'_> {
    pub(super) fn connection(&self, service: Service) -> Option<&Connection> {
        self.desk.services.links().get(service)
    }

    pub(super) fn is_connected(&self, service: Service) -> bool {
        self.desk.services.links().active(service).is_some()
    }

    /// Asks before the browser opens, with what the person gets and what Aulora may do then.
    pub(super) fn connecting(&self, service: Service, access: Access, word: &str) -> Action {
        let ask = Ask {
            title: match word {
                "Connect" => format!("Connect {}?", name(service)),
                _ => format!("{word} in {}?", name(service)),
            },
            text: about(service, access).into(),
            word: "Go on in the browser".into(),
            is_danger: false,
            then: self.act(Act::Connect(service, access)),
        };
        Action::Ask(self.account.number, Box::new(ask))
    }

    /// The button on a page that needs this service. Nothing if nobody can connect it here.
    pub(super) fn connect_button(&self, service: Service) -> Option<Button> {
        let offers = offers(self.connection(service)?);
        let access = offers.iter().find_map(|offer| offer.access())?;
        let ask = self.connecting(service, access, "Connect");
        Some(Button::main(ask, format!("Connect {}", name(service))))
    }

    /// How far someone is with the browser.
    pub(super) fn stage(&self) -> Option<&'static str> {
        Some(match self.desk.services.links().stage() {
            Stage::Idle => return None,
            Stage::Starting(_) => "Opening your browser…",
            Stage::Away(Goal::App | Goal::Connect(..)) => {
                "Go on in your browser. When you’re done, you come back here."
            }
            Stage::Collecting(_) => "Looking whose account it is…",
            Stage::Asks(_) => "Is this the right account?",
            Stage::Settling(_) => "Connecting…",
        })
    }

    pub fn connections(&self, numbers: &mut Numbers) -> View {
        let links = self.desk.services.links();
        let number = self.account.number;
        let mut list = self.list(numbers, "connections");
        let stage = self.stage();
        let mut any = false;
        for service in SERVICES {
            let known = self.connection(service);
            // Nobody can do anything about one that isn't set up and never was used.
            let known = known.filter(|one| one.state != State::Unavailable || one.id.is_some());
            let Some(one) = known else {
                continue;
            };
            any = true;
            let title = name(service);
            list.heading(title);
            let words = if links.is_ending(service) {
                "Disconnecting…".to_owned()
            } else {
                stand(one, self.now, self.offset)
            };
            list.row(&format!("stand {title}"), "", words);
            // One at a time, because there is one browser.
            if stage.is_some() || links.is_ending(service) {
                continue;
            }
            for offer in offers(one) {
                let words = offer.button();
                let key = format!("{words} {title}");
                match (offer, offer.access()) {
                    (Offer::Disconnect, _) | (_, None) => {
                        let to = open(number, Pane::Leave(service));
                        list.tap(&key, words, "", to, "Open").is_danger = true;
                    }
                    (_, Some(access)) => {
                        let ask = self.connecting(service, access, words);
                        list.tap(&key, words, "", ask, "Open");
                    }
                }
            }
        }
        if links.all().get().is_some() && !any {
            let words = "This server isn’t set up for GitHub, Google Calendar or Google Drive.";
            list.row("nothing", "", words);
        }
        let mut view = listed("Connected accounts", None, list);
        if matches!(
            links.stage(),
            Stage::Starting(_) | Stage::Away(_) | Stage::Collecting(_)
        ) {
            let cancel = self.act(Act::GiveUpVisit);
            view.shape.buttons.push(Button::other(cancel, "Cancel"));
        }
        let problem = links.problem().map(|failure| match failure.code {
            Code::ConfirmRequired => {
                "Confirm that it’s you first, under “Sign-in and security”. Then try again."
                    .to_owned()
            }
            _ => failure.message.clone(),
        });
        let all = links.all();
        let age = self.old(all.at(), all.is_loading(), all.problem());
        view.status = problem.or(stage.map(str::to_owned)).or(age);
        view
    }

    /// Whose account it is, after the browser came back. Nothing is used before the answer.
    pub fn confirming(&self) -> View {
        let Stage::Asks(pending) = self.desk.services.links().stage() else {
            return unread("Is this your account?");
        };
        let buttons = vec![
            Button::main(self.act(Act::Agree), "Connect"),
            Button::other(self.act(Act::GiveUpVisit), "Use another account"),
        ];
        form("Is this your account?", confirm(pending), buttons)
    }

    /// What ends with a connection.
    pub fn leaving(&self, service: Service) -> View {
        let affected = self.desk.services.links().affected();
        let is_drive = service == Service::GoogleDrive;
        let is_ready = !is_drive || (affected.get().is_some() && !affected.is_loading());
        let mut buttons = vec![];
        if is_ready {
            let leave = self.act(Act::Disconnect(service));
            buttons.push(Button::danger(leave, "Disconnect"));
        }
        buttons.push(Button::other(Action::Back, "Keep it"));
        let title = format!("Disconnect {}?", name(service));
        let mut view = form(&title, goes(service).to_owned(), buttons);
        if !is_drive {
            return view;
        }
        view.status = match (affected.problem(), affected.get()) {
            (Some(problem), _) => Some(problem.message.clone()),
            (None, Some(links)) if is_ready => ends(links),
            _ => Some("Looking which files this ends…".into()),
        };
        view
    }
}

/// How many files lose their link to Google Drive. Nothing if there is none.
fn ends(links: &[AffectedLink]) -> Option<String> {
    if links.is_empty() {
        return None;
    }
    let files = count(links.len() as u64, "file", "files");
    let mut words = format!("{files} in Aulora will no longer be linked to Google Drive.");
    let unsent = links.iter().filter(|one| one.unsent || one.uncertain);
    let unsent = unsent.count() as u64;
    if unsent > 0 {
        let files = count(unsent, "file has", "files have");
        words.push_str(&format!(" {files} changes that Drive may not have yet."));
    }
    Some(words)
}
