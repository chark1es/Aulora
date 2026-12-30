//! For owners: what this server has set up, and the registration of a GitHub App.
use crate::{
    links,
    visit::{Goal, Stage, Visit},
};
use aulora_api::connections::{GetSetup, RemoveGithubApp, Service, Setup, SetupLevel, Source};
use aulora_client_connections::connect::name;
use aulora_web_client::page_of;
use aulora_web_identity::run;
use aulora_web_shell::failed;
use aulora_web_ui::{Confirm, Show, TextField};
use leptos::{prelude::*, task::spawn_local};

fn row(one: Setup, forget: RwSignal<bool>) -> AnyView {
    let level = match one.level {
        SetupLevel::Ready => "Ready",
        SetupLevel::Incomplete => "Incomplete",
        SetupLevel::Off => "Not set up",
    };
    let missing = (!one.missing.is_empty())
        .then(|| view! { <p class="hint">{format!("Not set: {}", one.missing.join(", "))}</p> });
    let manage = one.manage_url.and_then(page_of).map(|url| {
        view! {
            <a class="button" href=url target="_blank" rel="noreferrer">
                "Open its settings at GitHub"
            </a>
        }
    });
    let remove = (one.source == Some(Source::Registered)).then(|| {
        view! {
            <button class="button" type="button" on:click=move |_| forget.set(true)>
                "Forget this app"
            </button>
        }
    });
    view! {
        <li>
            <p>{format!("{}: {level}", name(one.service))}</p>
            <p class="hint">{one.detail}</p>
            {missing}
            <p class="hint">"Address for the service: " <code>{one.callback}</code></p>
            <div class="actions">{manage} {remove}</div>
        </li>
    }
    .into_any()
}

#[component]
pub fn Setups(visit: Visit) -> impl IntoView {
    let shell = links().shell;
    let all = RwSignal::new(None::<Vec<Setup>>);
    let problem = RwSignal::new(None::<String>);
    let forget = RwSignal::new(false);
    let organization = RwSignal::new(String::new());
    // Each change asks again, and an answer to an older question comes too late.
    let round = StoredValue::new(0_u32);
    let read = move || {
        let next = |round: &mut u32| {
            *round += 1;
            *round
        };
        // A command can have its answer after this view is gone.
        let Some(own) = round.try_update_value(next) else {
            return;
        };
        spawn_local(async move {
            let answer = shell.http().ask(&GetSetup {}).await;
            if round.try_get_value() != Some(own) {
                return;
            }
            match answer {
                Ok(found) => {
                    problem.set(None);
                    all.set(Some(found));
                }
                Err(failure) => problem.set(Some(failure.message)),
            }
        });
    };
    Effect::new(move |_| {
        visit.apps.track();
        read();
    });
    let register = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let organization = organization.get_untracked().trim().to_owned();
        visit.go(
            Goal::App,
            (!organization.is_empty()).then_some(organization),
        );
    };
    let free = move || {
        all.with(|all| {
            let mut all = all.iter().flatten();
            all.any(|one| one.service == Service::Github && one.level == SetupLevel::Off)
        })
    };
    let rows = move || {
        let all = all.get().unwrap_or_default();
        all.into_iter().map(|one| row(one, forget)).collect_view()
    };
    let gone = Callback::new(move |()| {
        run(shell, RemoveGithubApp {}, move |()| {
            read();
            links().refresh();
        });
    });
    view! {
        <section aria-labelledby="setup-title">
            <h2 id="setup-title">"For owners: this server"</h2>
            {failed(shell, move || problem.get(), read)}
            <ul role="list" class="rows">
                {rows}
            </ul>
            <Show when=free>
                <form on:submit=register>
                    <p>
                        "GitHub needs an app of this server. You can register one with two presses, \
                         one here and one at GitHub."
                    </p>
                    <TextField
                        label="Organization at GitHub"
                        hint="Leave it empty for your own account."
                        value=organization
                        required=false
                    />
                    <button
                        class="button"
                        type="submit"
                        disabled=move || visit.stage.get() != Stage::Idle
                    >
                        "Register a GitHub App"
                    </button>
                </form>
            </Show>
            <Confirm
                open=forget
                title="Forget the GitHub App?"
                text="Everyone has to connect GitHub again with the next one. Delete the app at \
                      GitHub too."
                action="Forget it"
                on_yes=gone
            />
        </section>
    }
}
