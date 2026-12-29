//! What transcripts need: the program that listens, a service that writes summaries, and
//! for how long they are kept. For whoever manages transcripts.
use crate::Listener;
use aulora_api::transcripts::{
    ChangeTranscription, GetTranscriptionSettings, InstallModel, MODELS, Provider, Service,
    TestSummaries, TranscriptionSettings, path,
};
use aulora_client_calls::transcript::{retention, speech};
use aulora_web_identity::{run, with_proof};
use aulora_web_shell::Shell;
use aulora_web_ui::{Choice, Show, TextField, Toggle};
use leptos::{prelude::*, task::spawn_local};

const OPENROUTER: &str = "https://openrouter.ai/api/v1";

/// Inside their dialog. They are a part of their own.
pub fn settings(shell: Shell, Listener { service, open }: Listener) -> AnyView {
    let found = RwSignal::new(None::<Result<TranscriptionSettings, String>>);
    spawn_local(async move {
        let answer = shell.http().ask(&GetTranscriptionSettings {}).await;
        found.try_set(Some(answer.map_err(|failure| failure.message)));
    });
    // All at once: the dialog grows with the form, and a button that was there before would move
    // away under a finger.
    (move || {
        let Some(found) = found.get() else {
            return view! { <p role="status">"Loading…"</p> }.into_any();
        };
        untrack(|| {
            let form = match found {
                Ok(now) => form(shell, now, open),
                Err(message) => view! { <p role="alert">{message}</p> }.into_any(),
            };
            view! {
                {listener(shell, service)}
                {form}
            }
            .into_any()
        })
    })
    .into_any()
}

/// It follows the stream, so a download is seen as it goes on.
fn listener(shell: Shell, service: Memo<Option<Service>>) -> AnyView {
    let says = Memo::new(move |_| service.with(|service| service.as_ref().map(speech)));
    let text = move || says.with(|says| says.as_ref().map(|(text, _)| text.clone()));
    let button = move || says.with(|says| says.as_ref()?.1);
    view! {
        <h3>"Speech"</h3>
        <p role="status">{text}</p>
        <Show when=move || button().is_some()>
            <button
                class="button"
                type="button"
                on:click=move |_| {
                    let model = MODELS[0].to_owned();
                    run(shell, InstallModel { model }, |()| {});
                }
            >
                {button}
            </button>
        </Show>
    }
    .into_any()
}

fn provider(name: &str) -> Provider {
    match name {
        "openrouter" => Provider::Openrouter,
        _ => Provider::OpenaiCompatible,
    }
}

/// What was typed, or nothing if it is what the server has.
fn changed(text: RwSignal<String>, before: &str) -> Option<String> {
    let text = text.get_untracked().trim().to_owned();
    (text != before).then_some(text)
}

fn form(shell: Shell, before: TranscriptionSettings, open: RwSignal<bool>) -> AnyView {
    let named = match before.provider {
        Provider::Openrouter => "openrouter",
        Provider::OpenaiCompatible => "other",
    };
    let service = RwSignal::new(named.to_owned());
    let address = RwSignal::new(before.base_url.clone());
    let model = RwSignal::new(before.model.clone());
    let language = RwSignal::new(before.language.clone().unwrap_or_default());
    let style = RwSignal::new(before.style.clone().unwrap_or_default());
    let days = RwSignal::new(before.retention_days.to_string());
    // Only ever typed in. The server doesn't show the one that it has.
    let key = RwSignal::new(String::new());
    let forget = RwSignal::new(false);
    let has_key = before.has_key;
    let address_problem = before.address_problem.clone();
    let before = StoredValue::new(before);
    let (busy, problem, works) = (
        RwSignal::new(false),
        RwSignal::new(None::<String>),
        RwSignal::new(false),
    );
    let services = Signal::derive(|| {
        [
            ("openrouter", "OpenRouter"),
            ("other", "Another one with the interface of OpenAI"),
        ]
        .map(|(id, text)| (id.to_owned(), text.to_owned()))
        .to_vec()
    });
    let choose = Callback::new(move |now: String| {
        if now == "openrouter" {
            address.set(OPENROUTER.into());
        }
        service.set(now);
    });
    let typed = move || {
        let key = key.get_untracked().trim().to_owned();
        (!key.is_empty()).then_some(key)
    };
    let finish = move |done: Result<(), aulora_api::Failure>, then: fn(Shell)| {
        if busy.is_disposed() {
            return;
        }
        busy.set(false);
        match done {
            Ok(()) => then(shell),
            Err(failure) => problem.set(Some(failure.message)),
        }
    };
    let test = move |_| {
        let wanted = TestSummaries {
            provider: Some(provider(&service.get_untracked())),
            base_url: Some(address.get_untracked()),
            key: typed(),
            model: Some(model.get_untracked()),
        };
        problem.set(None);
        works.set(false);
        busy.set(true);
        spawn_local(async move {
            let done = shell.http().call::<()>(path::TEST, &wanted).await;
            if done.is_ok() {
                works.try_set(true);
            }
            finish(done, |_| {});
        });
    };
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if busy.get_untracked() {
            return;
        }
        let days = match retention(&days.get_untracked()) {
            Ok(days) => days,
            Err(message) => return problem.set(Some(message.into())),
        };
        let wanted = before.with_value(|before| {
            let text = |old: &Option<String>| old.clone().unwrap_or_default();
            let provider = provider(&service.get_untracked());
            ChangeTranscription {
                provider: (provider != before.provider).then_some(provider),
                base_url: changed(address, &before.base_url),
                key: if forget.get_untracked() {
                    Some(String::new())
                } else {
                    typed()
                },
                model: changed(model, &before.model),
                language: changed(language, &text(&before.language)),
                style: changed(style, &text(&before.style)),
                retention_days: (days != before.retention_days).then_some(days),
            }
        });
        problem.set(None);
        busy.set(true);
        spawn_local(async move {
            let http = shell.http();
            let done = with_proof(|| http.call::<()>(path::SETTINGS, &wanted)).await;
            let is_saved = done.is_ok();
            finish(done, |shell| shell.say("Saved"));
            if is_saved {
                open.try_set(false);
            }
        });
    };
    view! {
        <form on:submit=save>
            <h3>"Summaries"</h3>
            <p class="hint">
                "A summary is written by a service elsewhere. Whoever asks for one sends it the whole transcript."
            </p>
            <Choice label="Service" options=services value=service on_change=choose />
            <TextField label="Address" kind="url" value=address />
            {address_problem.map(|text| view! { <p class="problem">{text}</p> })}
            <TextField
                label=if has_key { "New key" } else { "Key" }
                kind="password"
                autocomplete="new-password"
                value=key
                required=false
                hint=if has_key { "There is one already. Leave this empty to keep it." } else { "" }
            />
            <Show when=move || has_key>
                <Toggle
                    label="Forget the key"
                    checked=forget
                    on_change=Callback::new(move |on| forget.set(on))
                />
            </Show>
            <TextField
                label="Model"
                value=model
                required=false
                hint="Empty takes the usual one of the service."
            />
            <TextField
                label="Language of summaries"
                value=language
                required=false
                hint="Empty takes the language of the call."
            />
            <TextField
                label="Style"
                value=style
                required=false
                hint="Such as: short, for people who weren't there."
            />
            <p>
                <button
                    class="button"
                    type="button"
                    disabled=move || busy.get()
                    on:click=test
                >
                    "Try the service"
                </button>
            </p>
            <p role="status">{move || works.get().then_some("It works.")}</p>
            <h3>"How long they are kept"</h3>
            <TextField
                label="Days"
                kind="number"
                value=days
                hint="With 0, transcripts are kept until somebody deletes them."
            />
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <button class="button primary" type="submit" disabled=move || busy.get()>
                "Save"
            </button>
        </form>
    }
    .into_any()
}
