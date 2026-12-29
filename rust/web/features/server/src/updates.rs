//! Another version of the server: looking for it, and installing it.
use aulora_api::operations::{
    GetUpdates, RequestUpdate, UpdateAction, UpdatePhase, UpdateProvider, Updates,
};
use aulora_client_settings::words;
use aulora_web_identity::moment;
use aulora_web_shell::Shell;
use aulora_web_ui::Show;
use aulora_web_workspace::asked::{Asked, Sure, fact, list};
use leptos::prelude::*;

fn busy(found: &Updates) -> bool {
    !matches!(found.phase, UpdatePhase::Idle | UpdatePhase::Ready)
}

fn draw(found: Updates) -> AnyView {
    let how = words::how_updates_come(&found);
    let latest = words::newest_version(&found);
    let looked = found.checked_at.map(moment);
    let looked = looked.unwrap_or_else(|| "Never".into());
    let step = found
        .step
        .unwrap_or_else(|| words::update(found.phase).into());
    let mut facts = vec![
        fact(format!("Version {}", found.current_version), latest),
        fact("Now", step),
        fact("Last looked", looked),
    ];
    if let Some(how) = how {
        facts.push(fact("New versions", how));
    }
    let nobody = "Nothing on this server carries out updates. Whoever runs it has to do that.";
    let problems = [
        found.error,
        found.held,
        (!found.connected).then(|| nobody.to_owned()),
    ];
    let problems = problems.into_iter().flatten().map(|text| {
        view! {
            <p class="problem" role="alert">
                {text}
            </p>
        }
        .into_any()
    });
    let problems: Vec<AnyView> = problems.collect();
    let notes = found.notes.map(|notes| {
        view! {
            <section aria-label="What is new">
                <h2>"What is new"</h2>
                <pre class="code">{notes}</pre>
            </section>
        }
    });
    view! {
        {problems}
        {list("Aulora", facts)}
        {notes}
    }
    .into_any()
}

pub fn page(shell: Shell) -> AnyView {
    let found = Asked::watching(shell, GetUpdates {}, busy);
    let sure = Sure::for_page();
    let ask = move |action: UpdateAction| found.run(RequestUpdate::of(action));
    let phase = Memo::new(move |_| {
        let ready = found.with(|found| (found.connected && found.held.is_none(), found.phase));
        ready.and_then(|(can, phase)| can.then_some(phase))
    });
    let idle = move || matches!(phase.get(), Some(UpdatePhase::Idle | UpdatePhase::Ready));
    // Coolify downloads and installs in one step.
    let is_host = |found: &Updates| found.provider == UpdateProvider::Host;
    let downloads = move || found.with(is_host) == Some(true);
    let ready = move || phase.get() == Some(UpdatePhase::Ready);
    let install = move |_| {
        // The one on the screen now. Another can be offered before somebody says yes.
        let version = found.now(|found| found.latest_version.clone()).flatten();
        let name = version.clone().unwrap_or_else(|| "the new version".into());
        sure.ask(
            format!("Install {name}?"),
            "The server makes a backup first. Nobody can use it until it has started again.",
            "Install",
            move || found.run(RequestUpdate::install(version.clone())),
        );
    };
    view! {
        {found.state()}
        {move || found.get().map(draw)}
        <Show when=idle>
            <div class="actions">
                <button class="button" type="button" on:click=move |_| ask(UpdateAction::Check)>
                    "Look for a new version"
                </button>
                <Show when=downloads>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| ask(UpdateAction::Download)
                    >
                        "Download it"
                    </button>
                </Show>
                <Show when=ready>
                    <button class="button primary" type="button" on:click=install>
                        "Install…"
                    </button>
                </Show>
            </div>
        </Show>
        {sure.dialog()}
    }
    .into_any()
}
