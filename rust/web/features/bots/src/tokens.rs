//! Tokens with which an AI client works on bots. It never deploys one: a person
//! does that.
use crate::{overview::STREAM, used};
use aulora_api::{
    Id,
    bots::{Bot, Bots, CreateMcpToken, MCP_DAYS, McpScope, McpToken, McpTokens, RevokeMcpToken},
};
use aulora_client_settings::secret;
use aulora_web_identity::moment;
use aulora_web_shell::{Place, Shell};
use aulora_web_ui::{Show, TextField, Toggle, empties};
use aulora_web_workspace::{
    asked::{Asked, NO_CHANCE, Once, Pick, Sure, button, list, options, origin, random, row},
    workspace,
};
use leptos::prelude::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
struct Page {
    shell: Shell,
    found: Asked<Vec<McpToken>>,
    bots: Asked<Vec<Bot>>,
    once: Once,
    sure: Sure,
    name: RwSignal<String>,
    scope: Pick,
    days: Pick,
    /// Nothing means every bot, also later ones.
    only: RwSignal<Option<BTreeSet<Id>>>,
}

impl Page {
    fn make(self) {
        let Some(random) = random() else {
            return self.shell.tell(NO_CHANCE);
        };
        let days = self.days.now();
        let mut days = MCP_DAYS.into_iter().filter(|one| one.to_string() == days);
        let only = self.only.get_untracked();
        if only.as_ref().is_some_and(BTreeSet::is_empty) {
            return self.shell.tell("Choose at least one bot.");
        }
        let token = secret::client_token(&random);
        let command = CreateMcpToken {
            name: self.name.get_untracked(),
            scope: match &*self.scope.now() {
                "write" => McpScope::Write,
                _ => McpScope::Read,
            },
            bots: only.map(|only| only.into_iter().collect()),
            days: days.next().unwrap_or(MCP_DAYS[0]),
            token: token.clone(),
        };
        let empty = empties(self.name);
        self.found.then(command, move |_| {
            empty();
            let origin = origin();
            let texts = vec![
                ("For Claude Code", secret::claude_code(&origin, &token)),
                (
                    "For the settings of other clients",
                    secret::mcp_servers(&origin, &token),
                ),
                ("The token alone", token),
            ];
            self.once.show("The token for your AI client", texts);
        });
    }

    fn row(self, one: McpToken) -> AnyView {
        let can = match one.scope {
            McpScope::Read => "Looks at",
            McpScope::Write => "Changes",
        };
        let which = one.bots.as_ref().map_or_else(
            || "every bot".to_owned(),
            |own| {
                let names = self.bots.with(|bots| {
                    let own = bots.iter().filter(|bot| own.contains(&bot.id));
                    own.map(|bot| bot.name.clone()).collect::<Vec<_>>()
                });
                match names {
                    // Nobody knows yet, or could be asked.
                    None => "some bots".into(),
                    Some(names) if names.is_empty() => "bots that aren't here any more".into(),
                    Some(names) => names.join(", "),
                }
            },
        );
        let by = workspace().name(&one.created_by);
        let (until, now) = (moment(one.expires_at), self.shell.live().server_time());
        let until = if one.expires_at > now {
            format!("until {until}")
        } else {
            format!("stopped working {until}")
        };
        let detail = format!(
            "{can} {which} · ends in {} · by {by} · {} · {until}",
            one.hint,
            used(one.last_used_at),
        );
        let (id, name) = (one.id, one.name.clone());
        let revoke = button("Revoke", one.name.clone(), move || {
            let id = id.clone();
            self.sure.ask(
                format!("Revoke {name}?"),
                "An AI client that uses it can't go on.",
                "Revoke",
                move || self.found.run(RevokeMcpToken { id: id.clone() }),
            );
        });
        row(one.name, detail, revoke)
    }

    fn which(self) -> AnyView {
        let every = Signal::derive(move || self.only.with(Option::is_none));
        let one = move |bot: Bot| {
            let own = bot.id.clone();
            let checked = Signal::derive(move || {
                self.only
                    .with(|only| only.as_ref().is_some_and(|only| only.contains(&own)))
            });
            let change = Callback::new(move |on| {
                self.only.update(|only| {
                    let Some(only) = only else { return };
                    if on {
                        only.insert(bot.id.clone());
                    } else {
                        only.remove(&bot.id);
                    }
                });
            });
            view! { <Toggle label=bot.name checked on_change=change /> }
        };
        view! {
            <fieldset class="rights">
                <legend>"Which bots"</legend>
                <Toggle
                    label="Every bot, also later ones"
                    checked=every
                    on_change=Callback::new(move |on: bool| self.only.set((!on).then(BTreeSet::new)))
                />
                <Show when=move || !every.get()>
                    {self.bots.state()}
                    {move || self.bots.get().map(|bots| bots.into_iter().map(one).collect_view())}
                    <p class="hint">"With such a token nobody can make another bot."</p>
                </Show>
            </fieldset>
        }
        .into_any()
    }
}

pub fn page(shell: Shell, place: Place) -> AnyView {
    let days = Signal::derive(|| {
        let days = MCP_DAYS.map(|days| (days.to_string(), format!("{days} days")));
        days.to_vec()
    });
    let page = Page {
        shell,
        found: Asked::new(shell, McpTokens {}).seen(place.visible),
        bots: Asked::new(shell, Bots {}).follow(STREAM, &["bot"]),
        once: Once::for_page(),
        sure: Sure::for_page(),
        name: RwSignal::new(String::new()),
        scope: Pick::new(options(&[
            ("read", "Look at bots, their code and logs"),
            ("write", "Also make bots and new revisions"),
        ])),
        days: Pick::new(days),
        only: RwSignal::new(None),
    };
    page.days.set("30".into());
    let make = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        page.make();
    };
    let shown = move || {
        let all = page.found.get()?;
        if all.is_empty() {
            return Some(view! { <p>"There are none yet."</p> }.into_any());
        }
        let rows = all.into_iter().map(|one| page.row(one)).collect();
        Some(list("Tokens", rows))
    };
    view! {
        <p>
            "With such a token an AI client works on bots in your name. It never runs one, gives it rights or deletes it: a person does that. It stops working once you can't manage bots any more."
        </p>
        {page.found.state()}
        {shown}
        <form on:submit=make>
            <h2>"New token"</h2>
            <TextField label="Name" value=page.name hint="Where you use it." />
            {page.scope.field("What it can do")}
            {page.which()}
            {page.days.field("Works for")}
            <button class="button primary" type="submit">
                "Make the token"
            </button>
        </form>
        {page.once.dialog()}
        {page.sure.dialog()}
    }
    .into_any()
}
