//! The page: how each service stands, connecting it, and taking that back.
use crate::{
    links, offset,
    setup::Setups,
    visit::{Goal, Stage, Visit},
};
use aulora_api::{
    connections::{Activate, Connection, Discard, Disconnect, Service, State},
    files::{AffectedLink, PreviewDisconnect},
};
use aulora_client_connections::{
    connect::{Offer, about, confirm, goes, name, offers, stand},
    words::count,
};
use aulora_web_identity::act;
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{Show, once_drawn};
use aulora_web_workspace::workspace;
use leptos::{html, prelude::*, task::spawn_local};

/// Names a control for a service.
fn key(service: Service) -> &'static str {
    match service {
        Service::Github => "github",
        Service::GoogleCalendar => "calendar",
        Service::GoogleDrive => "drive",
    }
}

/// What someone wants to disconnect, until they have confirmed it.
#[derive(Clone, Copy)]
struct Leaving {
    shell: Shell,
    service: RwSignal<Option<Service>>,
    /// The files whose link to Google Drive ends with it. `None` until that is known.
    affected: RwSignal<Option<Vec<AffectedLink>>>,
    problem: RwSignal<Option<String>>,
    busy: RwSignal<bool>,
}

impl Leaving {
    fn ask(self, service: Service) {
        self.service.set(Some(service));
        self.problem.set(None);
        self.affected.set(None);
        if service == Service::GoogleDrive {
            self.look();
        } else {
            self.affected.set(Some(vec![]));
        }
    }

    fn look(self) {
        self.affected.set(None);
        spawn_local(async move {
            match self.shell.http().ask(&PreviewDisconnect {}).await {
                Ok(found) => {
                    self.affected.try_set(Some(found));
                }
                Err(failure) => {
                    self.problem.try_set(Some(failure.message));
                }
            }
        });
    }

    fn go(self) {
        let service = self.service.get_untracked();
        let Some((service, affected)) = service.zip(self.affected.get_untracked()) else {
            return;
        };
        let command = Disconnect {
            service,
            reviewed: affected.iter().map(|one| one.link.to_string()).collect(),
        };
        self.busy.set(true);
        spawn_local(async move {
            let done = act(self.shell, &command).await;
            links().refresh();
            if self.busy.try_set(false).is_some() {
                return;
            }
            if done.is_some() {
                self.service.set(None);
            } else if service == Service::GoogleDrive {
                // There can be others by now, and the person has to see those too.
                self.look();
            }
        });
    }
}

/// How many files a disconnect from Drive ends, in words.
fn files(affected: &[AffectedLink]) -> Option<String> {
    if affected.is_empty() {
        return None;
    }
    let all = count(affected.len() as u64, "file", "files");
    let mut words = format!("{all} in Aulora will no longer be linked to Google Drive.");
    let unsent = affected.iter().filter(|one| one.unsent || one.uncertain);
    let unsent = unsent.count() as u64;
    if unsent > 0 {
        let some = count(unsent, "file has", "files have");
        words.push_str(&format!(" {some} changes that Drive may not have yet."));
    }
    Some(words)
}

fn leaving(leaving: Leaving, service: Service) -> AnyView {
    let ready = move || leaving.affected.with(Option::is_some) && !leaving.busy.get();
    let words = move || leaving.affected.with(|all| files(all.as_deref()?));
    let retry = move |_| {
        leaving.problem.set(None);
        leaving.look();
    };
    view! {
        <p>{goes(service)}</p>
        <p>{words}</p>
        <Show when=move || leaving.affected.with(Option::is_none)>
            <p class="hint" role="status">
                {move || {
                    leaving
                        .problem
                        .get()
                        .unwrap_or_else(|| "Looking which files this ends…".into())
                }}
            </p>
        </Show>
        <div class="actions">
            <button
                class="button danger"
                type="button"
                aria-label=format!("Disconnect {} now", name(service))
                disabled=move || !ready()
                on:click=move |_| leaving.go()
            >
                "Disconnect"
            </button>
            <Show when=move || leaving.problem.with(Option::is_some)>
                <button class="button" type="button" on:click=retry>
                    "Try again"
                </button>
            </Show>
            <button class="button" type="button" on:click=move |_| leaving.service.set(None)>
                "Keep it"
            </button>
        </div>
    }
    .into_any()
}

fn service(visit: Visit, gone: Leaving, one: Connection) -> AnyView {
    let service = one.service;
    let id = format!("connection-{}", key(service));
    let now = visit_now();
    let offers = offers(&one);
    let wants = offers.iter().find_map(|offer| offer.access());
    let busy = move || visit.stage.get() != Stage::Idle || gone.busy.get();
    let button = move |offer: Offer| {
        let press = move |_| match offer.access() {
            Some(access) => visit.go(Goal::Connect(service, access), None),
            None => gone.ask(service),
        };
        let kind = match offer {
            Offer::Connect(_) => "button primary",
            _ => "button",
        };
        view! {
            <button
                class=kind
                type="button"
                aria-label=format!("{}: {}", offer.button(), name(service))
                disabled=busy
                on:click=press
            >
                {offer.button()}
            </button>
        }
    };
    let there = one.id.is_some();
    let ends = move || there && gone.service.get() == Some(service);
    let title = id.clone();
    // Whoever has picked files wants to use them now.
    let files = (service == Service::GoogleDrive && one.state == State::Active).then(|| {
        view! {
            <p>
                <a href=Route::Drive.to_string()>"Your files from Google Drive"</a>
            </p>
        }
    });
    view! {
        <section aria-labelledby=id>
            <h2 id=title>{name(service)}</h2>
            <p>{stand(&one, now, &offset)}</p>
            {files}
            {wants.map(|access| view! { <p class="hint">{about(service, access)}</p> })}
            {move || {
                if ends() {
                    leaving(gone, service)
                } else {
                    let buttons = offers.iter().copied().map(button).collect_view();
                    view! { <div class="actions">{buttons}</div> }.into_any()
                }
            }}
        </section>
    }
    .into_any()
}

fn visit_now() -> i64 {
    links().shell.live().server_time()
}

/// Whose account it is. Nothing is used before the answer.
fn asks(visit: Visit, pending: aulora_api::connections::Pending) -> AnyView {
    let shell = links().shell;
    let heading = NodeRef::<html::H2>::new();
    // Whoever comes back from the service lands here, and hears the question.
    once_drawn(move || {
        if let Some(heading) = heading.try_get_untracked().flatten() {
            let _ = heading.focus();
        }
    });
    let (yes, no) = (pending.id.clone(), pending.id.clone());
    let yes = move |_| {
        let command = Activate {
            pending: yes.clone(),
        };
        visit.stage.set(Stage::Settling);
        spawn_local(async move {
            let done = act(shell, &command).await;
            links().refresh();
            visit.stage.try_set(Stage::Idle);
            if done.is_some() {
                shell.say("Connected");
            }
        });
    };
    let no = move |_| {
        let command = Discard {
            pending: no.clone(),
        };
        visit.stage.set(Stage::Idle);
        // Without an answer, the server gives it back by itself.
        spawn_local(async move {
            let _ = act(shell, &command).await;
        });
    };
    view! {
        <section class="panel" aria-labelledby="connection-question">
            <h2 id="connection-question" tabindex="-1" node_ref=heading>
                {confirm(&pending)}
            </h2>
            <p class="hint">{about(pending.service, pending.access)}</p>
            <div class="actions">
                <button class="button primary" type="button" on:click=yes>
                    "Connect"
                </button>
                <button class="button" type="button" on:click=no>
                    "Use another account"
                </button>
            </div>
        </section>
    }
    .into_any()
}

/// What is below the title at `/settings/connections`.
pub fn page(shell: Shell) -> AnyView {
    let links = links();
    let visit = Visit::new(shell);
    let gone = Leaving {
        shell,
        service: RwSignal::new(None),
        affected: RwSignal::new(None),
        problem: RwSignal::new(None),
        busy: RwSignal::new(false),
    };
    // Whoever opens this wants to see how things are now.
    links.refresh();
    let stage = move || match visit.stage.get() {
        Stage::Idle => ().into_any(),
        Stage::Asks(pending) => asks(visit, pending),
        other => {
            let words = match other {
                Stage::Leaving => "Opening the service…",
                Stage::Collecting => "Looking whose account it is…",
                _ => "Connecting…",
            };
            view! { <p role="status">{words}</p> }.into_any()
        }
    };
    let services = move || {
        let Some(all) = links.all() else {
            let words = links.problem().unwrap_or_else(|| "Loading…".into());
            return view! { <p role="status">{words}</p> }.into_any();
        };
        // Nobody can do anything about these.
        let useful = |one: &Connection| one.state != State::Unavailable || one.id.is_some();
        let all: Vec<_> = all.into_iter().filter(useful).collect();
        if all.is_empty() {
            let none = "This server isn’t set up for GitHub, Google Calendar or Google Drive.";
            return view! { <p>{none}</p> }.into_any();
        }
        let old = links.problem().map(|problem| {
            view! {
                <p class="problem" role="alert">
                    {format!("{problem} What you see here can be old.")}
                </p>
            }
        });
        let all = all.into_iter().map(|one| service(visit, gone, one));
        view! { {old} {all.collect_view()} }.into_any()
    };
    let failed = move || links.problem().is_some();
    view! {
        <div class="group">
            <p class="problem" role="alert">
                {move || visit.problem.get()}
            </p>
            {stage}
            {services}
            <Show when=failed>
                <p>
                    <button class="button" type="button" on:click=move |_| links.refresh()>
                        "Try again"
                    </button>
                </p>
            </Show>
            <Show when=move || workspace().is_owner()>
                <Setups visit />
            </Show>
        </div>
    }
    .into_any()
}
