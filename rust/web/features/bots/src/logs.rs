//! What a bot's program wrote while it ran on this server.
use crate::bot::Page;
use aulora_api::bots::{LogLine, Logs, Output};
use aulora_client_settings::words;
use aulora_web_identity::moment;
use aulora_web_ui::Show;
use aulora_web_workspace::{asked::Asked, copy};
use leptos::prelude::*;

fn line(one: &LogLine) -> String {
    let from = match one.stream {
        Output::Stdout => "",
        Output::Stderr => "error: ",
        Output::System => "runner: ",
    };
    format!("{}  {from}{}", moment(one.at), one.text)
}

/// Asks again for as long as it is open and somebody looks at the page.
fn lines(page: Page) -> AnyView {
    let question = Logs {
        bot: page.id(),
        limit: None,
    };
    let found = Asked::watching(page.shell, question, |_| true).seen(page.visible);
    let text = Memo::new(move |_| {
        let text = found.with(|all| all.iter().map(line).collect::<Vec<_>>().join("\n"));
        text.unwrap_or_default()
    });
    let none = move || found.with(Vec::is_empty) == Some(true);
    view! {
        {found.state()}
        <Show when=none>
            <p>"It hasn't written anything yet."</p>
        </Show>
        <Show when=move || text.with(|text| !text.is_empty())>
            <pre class="code log" tabindex="0" role="group" aria-label="What it wrote">
                {move || text.get()}
            </pre>
            <button
                class="button"
                type="button"
                on:click=move |_| copy(page.shell, text.get_untracked())
            >
                "Copy all of it"
            </button>
        </Show>
    }
    .into_any()
}

pub fn part(page: Page) -> AnyView {
    let open = RwSignal::new(false);
    let content = view! {
        <p class="hint">{words::A_LOG_CAN_QUOTE}</p>
        <button
            class="button"
            type="button"
            aria-expanded=move || open.get().to_string()
            on:click=move |_| open.update(|open| *open = !*open)
        >
            "Show what it wrote"
        </button>
        <Show when=move || open.get()>{lines(page)}</Show>
    };
    Page::part("Logs", content.into_any())
}
