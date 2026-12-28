//! What a bot's program finds in its environment. A value can be set, and never
//! read again.
use crate::bot::Page;
use aulora_api::bots::{SetEnv, Setting, Variable};
use aulora_client_settings::bot::{BAD_VARIABLE, is_variable};
use aulora_web_ui::{Show, TextField, empties};
use aulora_web_workspace::asked::{button, row};
use leptos::prelude::*;

pub fn part(page: Page) -> AnyView {
    let (name, value) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let problem = RwSignal::new(None::<&'static str>);
    let one = move |one: Variable| {
        let detail = if one.changed {
            "Not deployed with this value"
        } else {
            "Deployed"
        };
        let own = one.name.clone();
        let remove = page.can().then(|| {
            button("Remove", one.name.clone(), move || {
                page.source.run(SetEnv {
                    bot: page.id(),
                    set: vec![],
                    remove: vec![own.clone()],
                });
            })
        });
        row(one.name, detail, remove.into_any())
    };
    let set = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let own = name.get_untracked().trim().to_owned();
        if !is_variable(&own) {
            return problem.set(Some(BAD_VARIABLE));
        }
        problem.set(None);
        let command = SetEnv {
            bot: page.id(),
            set: vec![Setting {
                name: own,
                value: value.get_untracked(),
            }],
            remove: vec![],
        };
        let sent = [name, value].map(empties);
        page.source.then(command, move |_| {
            for empty in sent {
                empty();
            }
            page.shell.say("Saved");
        });
    };
    let all = move || {
        let env = page.source.with(|source| source.env.clone())?;
        if env.is_empty() {
            return Some(view! { <p>"There are none."</p> }.into_any());
        }
        let rows = env.into_iter().map(one).collect_view();
        Some(
            view! {
                <ul role="list" class="rows">
                    {rows}
                </ul>
            }
            .into_any(),
        )
    };
    let content = view! {
        <p class="hint">
            "Nobody can read a value again, only replace it. A change is a new revision, and counts once somebody deploys it."
        </p>
        {all}
        <Show when=move || page.can()>
            <form on:submit=set>
                <TextField label="Name of the variable" value=name hint="Such as API_KEY." />
                <TextField
                    label="Its value"
                    kind="password"
                    autocomplete="new-password"
                    value=value
                    required=false
                />
                <p class="problem" role="alert">
                    {move || problem.get()}
                </p>
                <button class="button" type="submit">
                    "Set the variable"
                </button>
            </form>
        </Show>
    };
    Page::part("Variables", content.into_any())
}
