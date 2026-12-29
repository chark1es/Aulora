//! The way to a service and back. The page is gone in between.
use crate::links;
use aulora_api::{
    Failure, Id,
    connections::{Access, Pending, Service, Started},
    identity::Return,
};
use aulora_web_client::sign_in::PendingVisit;
use aulora_web_identity::{Trip, visit_origin, visit_random, with_proof};
use aulora_web_shell::Shell;
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};

const UNABLE: &str = "This browser couldn't start a secure visit to the service.";
const STRANGER: &str = "The account wasn't connected, because someone else is signed in now.";
const LOST: &str = "The visit to the service didn't work. Try again.";

/// What someone went away for.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Goal {
    Connect(Service, Access),
    /// An owner registers a GitHub App for this server.
    App,
}

/// What this tab remembers meanwhile.
#[derive(Serialize, Deserialize)]
struct Away {
    user: Id,
    goal: Goal,
    visit: PendingVisit,
}

/// How far someone is.
#[derive(Clone, PartialEq)]
pub enum Stage {
    Idle,
    /// The server prepares the visit.
    Leaving,
    /// The browser came back.
    Collecting,
    /// Whether this is the right account.
    Asks(Pending),
    Settling,
}

#[derive(Clone, Copy)]
pub struct Visit {
    shell: Shell,
    pub stage: RwSignal<Stage>,
    pub problem: RwSignal<Option<String>>,
    /// Counts the apps that were registered, so that the page reads the setup again.
    pub apps: RwSignal<u32>,
}

impl Visit {
    pub fn new(shell: Shell) -> Self {
        let visit = Self {
            shell,
            stage: RwSignal::new(Stage::Idle),
            problem: RwSignal::new(None),
            apps: RwSignal::new(0),
        };
        visit.arrive();
        visit
    }

    fn fails(self, why: impl Into<String>) {
        // The page can be gone by now.
        self.stage.try_set(Stage::Idle);
        self.problem.try_set(Some(why.into()));
    }

    /// Leaves for the service. `organization` is only for [`Goal::App`].
    pub fn go(self, goal: Goal, organization: Option<String>) {
        self.problem.set(None);
        let start = visit_origin().zip(visit_random());
        let user = self.shell.user().get_untracked();
        let Some(((origin, random), user)) = start.zip(user) else {
            self.fails(UNABLE);
            return;
        };
        let (back, now) = (Return::Web, js_sys::Date::now() as i64);
        let (request, visit) = match goal {
            Goal::Connect(service, access) => {
                PendingVisit::to_service(&origin, back, (service, access), now, random)
            }
            Goal::App => PendingVisit::to_github_app(&origin, back, organization, now, random),
        };
        self.stage.set(Stage::Leaving);
        let here = origin.clone();
        spawn_local(async move {
            let http = self.shell.http();
            let started: Result<Started, Failure> = with_proof(|| http.obtain(&request)).await;
            // Whoever closed the page meanwhile doesn't want to be taken away.
            if self.stage.try_get_untracked() != Some(Stage::Leaving) {
                return;
            }
            match started {
                Err(failure) => self.fails(failure.message),
                Ok(started) if !may_lead(&here, &started.url) => self.fails(NOT_A_PAGE),
                Ok(started) => {
                    let away = Away { user, goal, visit };
                    if Trip::leave(&away, &started.url) {
                        // The way back in the browser can show this page as it was.
                        self.stage.set(Stage::Idle);
                    } else {
                        self.fails(UNABLE);
                    }
                }
            }
        });
    }

    /// Goes on after the browser came back to this tab, if it did.
    fn arrive(self) {
        let Some((away, address)) = Trip::returned::<Away>() else {
            return;
        };
        if self.shell.user().get_untracked().as_ref() != Some(&away.user) {
            self.fails(STRANGER);
            return;
        }
        if away.goal == Goal::App {
            match away.visit.registered(&address) {
                None => self.fails(LOST),
                Some(Err(why)) => self.fails(why),
                Some(Ok(())) => {
                    self.apps.update(|apps| *apps += 1);
                    links().refresh();
                    self.shell
                        .tell("The GitHub App is registered. Everyone can connect GitHub now.");
                }
            }
            return;
        }
        let request = match away.visit.collect(&address, js_sys::Date::now() as i64) {
            None => return self.fails(LOST),
            Some(Err(why)) => return self.fails(why),
            Some(Ok(request)) => request,
        };
        self.stage.set(Stage::Collecting);
        spawn_local(async move {
            match self.shell.http().obtain::<Pending>(&request).await {
                Ok(pending) => {
                    self.stage.try_set(Stage::Asks(pending));
                }
                Err(failure) => self.fails(failure.message),
            }
        });
    }
}
