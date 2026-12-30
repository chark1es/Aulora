//! Which accounts this person has connected. Every section that needs one asks here.
use crate::page_owner;
use aulora_api::{
    Id,
    connections::{Connection, Connections, Service, State},
};
use aulora_web_shell::Shell;
use aulora_web_workspace::{MISSED, workspace};
use leptos::{prelude::*, task::spawn_local};
use std::cell::Cell;

/// The page has one. It is empty while nobody is signed in.
#[derive(Clone, Copy)]
pub struct Links {
    pub shell: Shell,
    /// `None` until the server has said it.
    all: RwSignal<Option<Vec<Connection>>>,
    /// Why they couldn't be read the last time.
    problem: RwSignal<Option<String>>,
    /// Only the last question counts, also when someone else signs in.
    round: StoredValue<u32>,
}

thread_local! {
    static LINKS: Cell<Option<Links>> = const { Cell::new(None) };
}

pub fn links() -> Links {
    if let Some(links) = LINKS.get() {
        return links;
    }
    let (shell, owner) = page_owner();
    // The page owns it, and not the view that happens to be the first.
    let links = owner.with(|| Links::new(shell));
    LINKS.set(Some(links));
    links
}

impl Links {
    fn new(shell: Shell) -> Self {
        let links = Self {
            shell,
            all: RwSignal::new(None),
            problem: RwSignal::new(None),
            round: StoredValue::new(0),
        };
        let user = shell.account();
        let user = Memo::new(move |_| user.get());
        Effect::new(move |_| {
            links.all.set(None);
            links.problem.set(None);
            if user.with(Option::is_some) {
                links.refresh();
            } else {
                links.round.update_value(|round| *round += 1);
            }
        });
        workspace().hear(move |kind, _| {
            if matches!(kind, "connection" | MISSED) {
                links.refresh();
            }
        });
        links
    }

    /// One for each service. Tracks it.
    pub fn all(self) -> Option<Vec<Connection>> {
        self.all.get()
    }

    /// Why they are missing or old. Tracks it.
    pub fn problem(self) -> Option<String> {
        self.problem.get()
    }

    /// The connection of a service that is in use. Tracks it.
    pub fn active(self, service: Service) -> Option<Connection> {
        self.all.with(|all| {
            let mut all = all.iter().flatten();
            let active = |one: &&Connection| one.service == service && one.state == State::Active;
            all.find(active).cloned()
        })
    }

    /// Names the grant that is in use. Whatever was read with another one belongs to
    /// somebody else. Tracks it.
    pub fn grant(self, service: Service) -> Option<Id> {
        self.active(service)?.id
    }

    /// The same, for work that isn't drawn.
    pub fn grant_untracked(self, service: Service) -> Option<Id> {
        untrack(|| self.grant(service))
    }

    /// Reads them again.
    pub fn refresh(self) {
        self.round.update_value(|round| *round += 1);
        let round = self.round.get_value();
        spawn_local(async move {
            let found = self.shell.http().ask(&Connections {}).await;
            if self.round.get_value() != round {
                return;
            }
            match found {
                Ok(found) => {
                    self.problem.set(None);
                    self.all.set(Some(found));
                }
                Err(failure) => self.problem.set(Some(failure.message)),
            }
        });
    }
}
