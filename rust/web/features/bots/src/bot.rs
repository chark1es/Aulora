//! One bot: what it is, whether it runs, and its API token. Its code, variables
//! and rights have files of their own.
use crate::{approve::Approve, code, grants, logs, may, overview, variables};
use aulora_api::{
    Id,
    bots::{
        Bot, Bots, DeleteBot, GetSource, Lost, RestartBot, Revision, Revisions, RevokeToken,
        Runner, SetToken, Source, SwitchBot, Undeploy, UpdateBot,
    },
};
use aulora_client_settings::{May, Why, secret, words};
use aulora_web_identity::moment;
use aulora_web_shell::{Place, Route, Shell};
use aulora_web_ui::{Show, Toggle};
use aulora_web_workspace::{
    asked::{Asked, NO_CHANCE, Once, Sure, Text, button, list, random, row},
    workspace,
};
use leptos::prelude::*;

#[derive(Clone, Copy)]
pub struct Page {
    pub shell: Shell,
    /// Whether anyone looks at the page.
    pub visible: Signal<bool>,
    pub id: StoredValue<Id>,
    pub all: Asked<Vec<Bot>>,
    pub bot: Memo<Option<Bot>>,
    /// Whoever changes what a bot does acts as that bot, so they need all of
    /// its rights.
    pub can: Memo<May>,
    /// The newest code and variables.
    pub source: Asked<Source>,
    pub runner: Asked<Runner>,
    pub sure: Sure,
    once: Once,
}

impl Page {
    pub fn id(self) -> Id {
        self.id.get_value()
    }

    pub fn can(self) -> bool {
        self.can.with(Result::is_ok)
    }

    /// A part of the page.
    pub fn part(title: &'static str, content: AnyView) -> AnyView {
        view! {
            <section aria-label=title>
                <h2>{title}</h2>
                {content}
            </section>
        }
        .into_any()
    }

    fn about(self) -> AnyView {
        let (name, about) = (Text::new(""), Text::new(""));
        Effect::new(move |_| {
            let now = self.bot.with(|bot| {
                let bot = bot.as_ref()?;
                Some((bot.name.clone(), bot.description.clone()))
            });
            if let Some((called, described)) = now {
                name.follow(called);
                about.follow(described.unwrap_or_default());
            }
        });
        self.shell.protect(Signal::derive(move || {
            name.is_changed() || about.is_changed()
        }));
        let save = move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            let (Some(called), Some(described)) = (name.ready(), about.ready()) else {
                return self.shell.tell("Choose first which text to keep.");
            };
            let (new_name, before_name) = name.sends();
            let (new_about, before_description) = about.sends();
            let command = UpdateBot {
                bot: self.id(),
                name: new_name,
                before_name,
                description: new_about,
                before_description,
            };
            self.all.then(command, move |()| {
                name.saved(called);
                about.saved(described);
                self.shell.say("Saved");
            });
        };
        let enabled = Signal::derive(move || {
            self.bot
                .with(|bot| bot.as_ref().is_some_and(|bot| bot.enabled))
        });
        let switch = Callback::new(move |enabled| {
            let bot = self.id();
            self.all.run(SwitchBot { bot, enabled });
        });
        let content = view! {
            <Toggle label="Switched on" checked=enabled on_change=switch />
            <p class="hint">"While it is off, no token of it works, and it doesn't run."</p>
            <form on:submit=save>
                {name.field("Name", "")}
                {about.field("Description", "")}
                <button class="button" type="submit">
                    "Save"
                </button>
            </form>
        };
        Self::part("What it is", content.into_any())
    }

    fn revision(self, one: &Revision, bot: &Bot, approve: Approve) -> AnyView {
        let by = workspace().name(&one.by);
        let by = if one.mcp {
            format!("an AI client of {by}")
        } else {
            by
        };
        let mut detail = format!("{} · by {by}", moment(one.at));
        if bot.deployed == Some(one.revision) {
            detail.push_str(" · deployed");
        }
        let (name, number) = (format!("Revision {}", one.revision), one.revision);
        let look = button("Look at it", name.clone(), move || approve.look(number));
        row(name, detail, look)
    }

    fn hosting(self) -> AnyView {
        let question = Revisions { bot: self.id() };
        let revisions = Asked::new(self.shell, question).follow(overview::STREAM, &["bot"]);
        let approve = Approve::new(self);
        let runs = move || {
            let bot = self.bot.get()?;
            let deployed = bot.deployed.map(|revision| {
                let name = format!("Revision {revision} is deployed");
                let mut detail = if revision == bot.revision {
                    "It is the newest.".to_owned()
                } else {
                    format!("The newest is {}.", bot.revision)
                };
                if let Some(by) = &bot.deployed_by {
                    detail = format!("By {}. {detail}", workspace().name(by));
                }
                let restart = button("Start again", bot.name.clone(), move || {
                    self.all.run(RestartBot { bot: self.id() });
                });
                let stop = button("Stop running it here", bot.name.clone(), move || {
                    self.all.run(Undeploy { bot: self.id() });
                });
                let buttons = view! { {restart} {stop} };
                view! {
                    <ul role="list" class="rows">
                        {row(name, detail, buttons.into_any())}
                    </ul>
                }
            });
            let stopped = bot.lost.contains(&Lost::Code) && self.can();
            let leave = stopped.then(|| {
                button("Leave it so", bot.name.clone(), move || {
                    self.all.run(Undeploy { bot: self.id() });
                })
            });
            Some(view! {
                <p role="status">{overview::state(&bot)}</p>
                {deployed}
                {leave}
            })
        };
        let all = move || {
            let (all, bot) = (revisions.get()?, self.bot.get()?);
            let rows = all.iter().map(|one| self.revision(one, &bot, approve));
            Some(list("Revisions", rows.collect()))
        };
        let content = view! {
            // Without it nobody can deploy, and nothing would say why.
            {self.runner.trouble()}
            {overview::warning(self.runner)}
            {runs}
            {revisions.state()}
            {all}
            {approve.dialog()}
        };
        Self::part("Running it here", content.into_any())
    }

    fn renew(self) {
        let Some(random) = random() else {
            return self.shell.tell(NO_CHANCE);
        };
        let token = secret::bot_token(&random);
        let command = SetToken {
            bot: self.id(),
            token: token.clone(),
        };
        self.all.then(command, move |()| {
            let texts = vec![("Whoever has this token acts as the bot", token)];
            self.once.show("The API token", texts);
        });
    }

    fn token(self) -> AnyView {
        let shown = move || {
            let hint = self.bot.with(|bot| bot.as_ref()?.token_hint.clone());
            let has = hint.is_some();
            let detail = hint.map_or_else(
                || "There is none.".to_owned(),
                |hint| format!("There is one that ends in {hint}."),
            );
            let renew = self.can().then(|| {
                button("New token", "for this bot", move || {
                    if has {
                        self.sure.ask(
                            "Make a new token?",
                            "The old one stops working at once.",
                            "Make a new token",
                            move || self.renew(),
                        );
                    } else {
                        self.renew();
                    }
                })
            });
            let revoke = has.then(|| {
                button("Revoke", "the token of this bot", move || {
                    self.sure.ask(
                        "Revoke the token?",
                        "A program that uses it can't go on.",
                        "Revoke",
                        move || self.all.run(RevokeToken { bot: self.id() }),
                    );
                })
            });
            let lost = self.bot.with(|bot| {
                let bot = bot.as_ref();
                bot.is_some_and(|bot| bot.lost.contains(&Lost::Token))
            });
            let none = (lost && self.can()).then(|| {
                button("It needs none", "a token for this bot", move || {
                    self.all.run(RevokeToken { bot: self.id() });
                })
            });
            let buttons = view! { {renew} {revoke} {none} };
            row(
                "For a program that runs elsewhere",
                detail,
                buttons.into_any(),
            )
        };
        let content = view! {
            <p class="hint">{words::NOT_THROUGH_A_BOT}</p>
            <ul role="list" class="rows">
                {shown}
            </ul>
        };
        Self::part("API token", content.into_any())
    }

    fn delete(self) -> AnyView {
        let delete = move |_| {
            self.sure.ask(
                "Delete this bot?",
                "Its code, variables and tokens are gone for good. What it wrote stays.",
                "Delete",
                move || {
                    let own = Route::Bot(self.id());
                    let command = DeleteBot { bot: self.id() };
                    self.all.then(command, move |()| {
                        if let Some(bots) = Route::parse("/admin/bots") {
                            self.shell.follow(Some(&own), &bots);
                        }
                    });
                },
            );
        };
        view! {
            <button class="button danger" type="button" on:click=delete>
                "Delete this bot"
            </button>
        }
        .into_any()
    }

    fn draw(self) -> AnyView {
        let why = move || self.can.get().err().map(Why::message);
        view! {
            <p class="problem" role="status">
                {why}
            </p>
            {self.about()}
            {self.hosting()}
            {self.token()}
            {code::part(self)}
            {variables::part(self)}
            {grants::part(self)}
            {logs::part(self)}
            {self.delete()}
            {self.once.dialog()}
            {self.sure.dialog()}
        }
        .into_any()
    }
}

pub fn page(shell: Shell, place: Place, id: Id) -> AnyView {
    let all = Asked::new(shell, Bots {}).follow(overview::STREAM, &["bot"]);
    let own = id.clone();
    let bot = Memo::new(move |_| {
        let own = all.with(|all| all.iter().find(|bot| bot.id == own).cloned());
        own.flatten()
    });
    let can = Memo::new(move |_| {
        bot.with(|bot| {
            let bot = bot.as_ref().ok_or(Why::Unknown)?;
            may(|rights| rights.bot(bot))
        })
    });
    let question = GetSource {
        bot: id.clone(),
        revision: None,
    };
    let page = Page {
        shell,
        visible: place.visible,
        id: StoredValue::new(id),
        all: all.seen(place.visible),
        bot,
        can,
        source: Asked::new(shell, question).follow(overview::STREAM, &["bot"]),
        runner: overview::runner(shell),
        sure: Sure::for_page(),
        once: Once::for_page(),
    };
    let gone = move || all.with(|_| ()).is_some() && bot.with(Option::is_none);
    let name = move || bot.with(|bot| bot.as_ref().map(|bot| bot.name.clone()));
    view! {
        <p>
            <a href="/admin/bots">"All bots"</a>
        </p>
        <p>
            <strong>{name}</strong>
        </p>
        {all.state()}
        <Show when=gone>
            <p>"This bot isn't here any more."</p>
        </Show>
        <Show when=move || bot.with(Option::is_some)>{page.draw()}</Show>
    }
    .into_any()
}
