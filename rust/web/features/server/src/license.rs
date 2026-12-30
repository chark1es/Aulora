//! The commercial license and its monthly reports.
use aulora_api::{
    administration::STREAM,
    licensing::{
        GetLicense, GetUsage, License, LicenseState, Month, RemoveKey, SetKey, Verified, path,
    },
};
use aulora_client_settings::words;
use aulora_web_identity::{moment, with_proof};
use aulora_web_shell::Shell;
use aulora_web_ui::{Show, TextField, empties};
use aulora_web_workspace::asked::{Asked, Sure, button, fact, list, row};
use leptos::{prelude::*, task::spawn_local};
use serde::Serialize;

/// `{}`
#[derive(Serialize)]
struct Nothing {}

fn draw(found: License, remove: AnyView) -> AnyView {
    let mut facts = vec![fact(words::license(found.state), found.note)];
    let given = |name: &'static str, value: Option<String>| value.map(|value| fact(name, value));
    facts.extend(given("Licensed to", found.licensee));
    facts.extend(given("Kind", found.tier));
    facts.extend(given("Until", found.expires_at.map(moment)));
    facts.extend(given(
        "The licensing server last answered",
        found.checked_at.map(moment),
    ));
    if let Some(key) = found.masked_key {
        facts.push(row("Key", key, remove));
    }
    let problem = found.problem.map(|text| {
        view! {
            <p class="problem" role="alert">
                {text}
            </p>
        }
    });
    view! {
        {problem}
        {list("License", facts)}
    }
    .into_any()
}

fn month(one: Month) -> AnyView {
    let detail = match (one.final_reported, one.reported_at) {
        (true, _) => "Reported for good".to_owned(),
        (false, Some(at)) => format!("Last reported {}", moment(at)),
        (false, None) => "Not reported yet".to_owned(),
    };
    fact(
        format!("{}: {} people", one.month, one.active_users),
        detail,
    )
}

pub fn page(shell: Shell) -> AnyView {
    let found = Asked::new(shell, GetLicense {}).follow(STREAM, &["license"]);
    let usage = Asked::new(shell, GetUsage {}).follow(STREAM, &["license"]);
    let sure = Sure::for_page();
    let key = RwSignal::new(String::new());
    let problem = RwSignal::new(None::<String>);
    let remove = move || {
        button("Remove", "the license key", move || {
            sure.ask(
                "Remove the license key?",
                "Everything goes on working. Reports that wait are still delivered.",
                "Remove",
                move || found.run(RemoveKey {}),
            );
        })
    };
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let typed = SetKey {
            key: key.get_untracked().trim().to_owned(),
        };
        let empty = empties(key);
        problem.set(None);
        spawn_local(async move {
            let http = shell.http();
            match with_proof(|| http.call::<License>(path::KEY, &typed)).await {
                Ok(_) => {
                    empty();
                    shell.say("The key is saved.");
                    found.load();
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    let check = move |_| {
        problem.set(None);
        spawn_local(async move {
            let answer = shell
                .http()
                .call::<Verified>(path::VERIFY, &Nothing {})
                .await;
            let why = match answer {
                Ok(answer) => answer.error,
                Err(failure) => Some(failure.message),
            };
            problem.try_set(why);
            found.load();
        });
    };
    let has_key = move || {
        let state = found.with(|found| found.state);
        state.is_some_and(|state| state != LicenseState::Unlicensed)
    };
    let months = move || {
        let all = usage.get().filter(|all| !all.is_empty())?;
        Some(list(
            "People each month",
            all.into_iter().map(month).collect(),
        ))
    };
    view! {
        {found.state()}
        <p>
            "Personal and noncommercial use needs no key. A license never decides what anyone can read or do."
        </p>
        {move || found.get().map(|found| draw(found, remove()))}
        <Show when=has_key>
            <button class="button" type="button" on:click=check>
                "Ask the licensing server now"
            </button>
        </Show>
        <form on:submit=save>
            <TextField label="License key" kind="password" value=key hint="It starts with AULORA2_." />
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <button class="button primary" type="submit">
                "Use this key"
            </button>
        </form>
        {usage.trouble()}
        {months}
        <p class="hint">"Only the number of people is reported, and nobody's name."</p>
        {sure.dialog()}
    }
    .into_any()
}
