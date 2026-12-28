//! GitHub: what waits for the reader, their repositories, issues and pull requests, and
//! what is under messages with a link. The rules are in `aulora-client-connections`, for
//! every client. Everything is read by the server with the reader's own account.
#![cfg(target_family = "wasm")]
mod cards;
mod going;
mod home;
mod hub;
mod items;
mod list;
mod make;
mod pick;
mod thread;
pub use cards::cards;
pub use home::list;
pub use pick::pick;

use aulora_api::{
    access::Addon,
    connections::Service,
    github::{Kind, Repository},
};
use aulora_client_connections::github::parts;
use aulora_web_client::{Name, Section};
use aulora_web_connections::links;
use aulora_web_shell::{Feature, Part, Place, Route, Shell, View, piece};
use aulora_web_workspace::{for_members, workspace};
use leptos::prelude::*;

/// `list` is the part that draws [`list`] beside the pages.
pub struct GitHub {
    pub list: Part,
}

impl Feature for GitHub {
    fn name(&self) -> &'static str {
        "github"
    }
    fn label(&self) -> Option<&'static str> {
        Some("GitHub")
    }
    fn home(&self) -> Route {
        Route::GitHub
    }
}

impl View for GitHub {
    fn shown(&self, _: Shell) -> Signal<bool> {
        Signal::derive(|| {
            let about = workspace().about();
            about.with(|about| {
                let about = about.as_ref();
                about.is_some_and(|about| about.addons.contains(&Addon::Github))
            })
        })
    }

    fn pane(&self, shell: Shell) -> Option<AnyView> {
        // The shell draws every pane at the start. This one waits for the first page of GitHub,
        // or everybody would load it, also without GitHub. From then on it stays.
        let (route, list) = (shell.route(), self.list);
        let used = Memo::new(move |was: Option<&bool>| {
            let here = |route: &Route| route.feature() == "github";
            was == Some(&true) || route.with(|route| route.as_ref().is_some_and(here))
        });
        let list = move || {
            used.get()
                .then(|| untrack(|| piece(shell, list, "directory")))
        };
        Some(list.into_any())
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        for_members(shell, move || connected(shell, place))
    }
}

/// Everything here belongs to one account at GitHub. With another one it begins anew.
fn connected(shell: Shell, place: Place) -> AnyView {
    let links = links();
    let grant = Memo::new(move |_| links.grant(Service::Github));
    let known = Memo::new(move |_| links.all().is_some());
    (move || {
        if grant.with(Option::is_some) {
            return untrack(|| page(shell, place));
        }
        let words = move || {
            if known.get() {
                "Connect your GitHub account to see your repositories, issues and pull requests \
                 here."
                    .to_owned()
            } else {
                links.problem().unwrap_or_else(|| "Loading…".into())
            }
        };
        let to = Route::Settings(Section::new("connections")).to_string();
        view! {
            <div class="page">
                <h1>"GitHub"</h1>
                <p role="status">{words}</p>
                <p>
                    <a class="button primary" href=to>
                        "Connected accounts"
                    </a>
                </p>
            </div>
        }
        .into_any()
    })
    .into_any()
}

fn page(shell: Shell, place: Place) -> AnyView {
    match place.route.get_untracked() {
        Route::Repository { owner, name } => items::items(shell, &owner, &name),
        Route::Issue {
            owner,
            name,
            number,
        } => thread::thread(shell, place, &owner, &name, Kind::Issue, number),
        Route::Pull {
            owner,
            name,
            number,
        } => thread::thread(shell, place, &owner, &name, Kind::Pull, number),
        _ => home::home(shell),
    }
}

/// The page of a repository. Nothing for a name that no address can have.
pub(crate) fn repository(name: &str) -> Option<Route> {
    let (owner, name) = parts(name)?;
    Some(Route::Repository {
        owner: Name::new(owner)?,
        name: Name::new(name)?,
    })
}

/// The page of an issue or pull request.
pub(crate) fn item(repository: &str, kind: Kind, number: u64) -> Option<Route> {
    let (owner, name) = parts(repository)?;
    let (owner, name) = (Name::new(owner)?, Name::new(name)?);
    let number = u32::try_from(number).ok()?;
    Some(match kind {
        Kind::Issue => Route::Issue {
            owner,
            name,
            number,
        },
        Kind::Pull => Route::Pull {
            owner,
            name,
            number,
        },
    })
}

pub(crate) fn short(repository: &Repository) -> String {
    let short = parts(&repository.name).map(|(_, name)| name);
    short.unwrap_or(&repository.name).to_owned()
}
