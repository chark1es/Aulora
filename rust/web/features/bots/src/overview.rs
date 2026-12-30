//! All bots, and a new one.
use aulora_api::bots::{Bot, Bots, CreateBot, GetRunner, Language, Runner, Template};
use aulora_client_settings::words;
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::TextField;
use aulora_web_workspace::asked::{Asked, Pick, options};
use leptos::prelude::*;

/// Its event `bot` comes with every change of a bot.
pub const STREAM: &str = "bots";

pub const LANGUAGES: &[(&str, &str)] = &[("typescript", "TypeScript"), ("python", "Python")];

pub fn language(id: &str) -> Language {
    match id {
        "python" => Language::Python,
        _ => Language::Typescript,
    }
}

/// How a bot is, in one line.
pub fn state(bot: &Bot) -> String {
    if let Some(lost) = words::lost(bot) {
        return lost.into();
    }
    if bot.stands_still {
        return words::STANDS_STILL.into();
    }
    if !bot.enabled {
        return "Switched off".into();
    }
    if bot.deployed.is_none() {
        return "Switched on. This server doesn't run it.".into();
    }
    let status = words::bot(bot.status);
    match &bot.status_message {
        Some(message) => format!("{status}. {message}"),
        None => status.into(),
    }
}

/// The runner announces nothing. Until it is there, someone waits for it.
pub fn runner(shell: Shell) -> Asked<Runner> {
    let gone = |runner: &Runner| runner.hosting && !runner.online;
    Asked::watching(shell, GetRunner {}, gone).follow(STREAM, &["bot"])
}

/// Says so if bots can't run on this server.
pub fn warning(runner: Asked<Runner>) -> impl Fn() -> Option<AnyView> + Copy + Send + 'static {
    move || {
        let words = runner.with(|runner| match (runner.hosting, runner.online) {
            (true, true) => None,
            (true, false) => Some(
                "The bot runner isn't there now, so nothing starts or stops. Whoever runs this server can start it.",
            ),
            (false, _) => Some(
                "This server runs no bots. Run them elsewhere, with their API tokens.",
            ),
        })??;
        Some(view! { <p role="status">{words}</p> }.into_any())
    }
}

fn link(bot: &Bot) -> AnyView {
    let to = Route::Bot(bot.id.clone()).to_string();
    view! {
        <li>
            <a href=to>{bot.name.clone()}</a>
            <p class="hint">{bot.description.clone()}</p>
            <p class="hint">{state(bot)}</p>
        </li>
    }
    .into_any()
}

pub fn page(shell: Shell) -> AnyView {
    let found = Asked::new(shell, Bots {}).follow(STREAM, &["bot"]);
    let runs = runner(shell);
    let (name, about) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let written = Pick::new(options(LANGUAGES));
    let start = Pick::new(options(&[
        ("hello", "A bot that answers !ping"),
        ("blank", "Nothing but the connection"),
    ]));
    let make = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = CreateBot {
            name: name.get_untracked(),
            description: Some(about.get_untracked()).filter(|about| !about.is_empty()),
            language: language(&written.now()),
            template: match &*start.now() {
                "blank" => Template::Blank,
                _ => Template::Hello,
            },
        };
        let written = move || (name.try_get_untracked(), about.try_get_untracked());
        let sent = written();
        found.then(command, move |id| {
            if written() != sent {
                // They write about the next one already.
                return shell.say("The bot is made. What you have written since is still here.");
            }
            name.try_set(String::new());
            about.try_set(String::new());
            shell.go(&Route::Bot(id));
        });
    };
    let shown = move || {
        let all = found.get()?;
        if all.is_empty() {
            return Some(view! { <p>"There are none yet."</p> }.into_any());
        }
        let rows: Vec<AnyView> = all.iter().map(link).collect();
        Some(
            view! {
                <ul role="list" class="rows" aria-label="Bots">
                    {rows}
                </ul>
            }
            .into_any(),
        )
    };
    view! {
        <p>
            "A bot is an account through which a program reads and writes. "
            <a href="/admin/bot-tokens">"Tokens for AI clients"</a>
        </p>
        {found.state()}
        {runs.trouble()}
        {warning(runs)}
        {shown}
        <form on:submit=make>
            <h2>"New bot"</h2>
            <TextField label="Name" value=name />
            <TextField label="Description" value=about required=false />
            {written.field("Language")}
            {start.field("Begin with")}
            <p class="hint">"It starts switched off, and without any right."</p>
            <button class="button primary" type="submit">
                "Make the bot"
            </button>
        </form>
    }
    .into_any()
}
