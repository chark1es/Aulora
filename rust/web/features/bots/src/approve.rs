//! What a revision changes, before a person lets it run. An AI client can write
//! a revision and never deploy it, so this is where somebody reads it.
use crate::{bot::Page, overview};
use aulora_api::{
    Failure, Id,
    bots::{Deploy, GetSource, Source, TakeOver},
};
use aulora_client_settings::{
    bot::{FileChange, changes, plain, variables},
    words::{RIGHTS, TAKE_OVER},
};
use aulora_web_notes::Changes;
use aulora_web_ui::{Dialog, Show};
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};

/// A revision beside the one that runs now. What is deployed is exactly what
/// stands here, because a revision never changes.
#[derive(Clone, PartialEq)]
struct Pair {
    next: Source,
    runs: Option<Source>,
}

#[derive(Clone, Copy)]
pub struct Approve {
    page: Page,
    open: RwSignal<bool>,
    revision: RwSignal<i64>,
    found: RwSignal<Option<Pair>>,
    problem: RwSignal<Option<String>>,
    /// The revision that somebody has just let run here.
    pressed: StoredValue<Option<i64>>,
}

fn file(change: FileChange<'_>) -> AnyView {
    let what = match (change.before, change.after) {
        (None, _) => "new",
        (_, None) => "deleted",
        _ => "changed",
    };
    let text = |text: Option<&str>| plain(text.unwrap_or_default()).0;
    view! {
        <h3>
            <code>{plain(change.path).0}</code>
            {format!(", {what}")}
        </h3>
        <Changes before=text(change.before) after=text(change.after) />
    }
    .into_any()
}

impl Pair {
    /// `is_running` if the revision itself is the one that runs.
    fn draw(&self, is_running: bool) -> AnyView {
        let (next, runs) = (&self.next, self.runs.as_ref());
        let changed = changes(runs, next);
        let is_odd = |one: &FileChange<'_>| {
            let texts = [Some(one.path), one.before, one.after];
            texts.into_iter().flatten().any(|text| plain(text).1)
        };
        let odd = changed.iter().any(is_odd).then(|| {
            view! {
                <p class="problem" role="alert">
                    "There are letters in here that nobody sees, or that change the order in which others are read. Each stands as a mark such as [U+202E]. Code with them can do something else than it seems to."
                </p>
            }
        });
        let files: Vec<AnyView> = changed.into_iter().map(file).collect();
        let same = files
            .is_empty()
            .then(|| view! { <p>"The code is the same."</p> });
        let compared = match runs {
            Some(runs) => format!(
                "Compared with revision {}, which runs now.",
                runs.revision.revision
            ),
            None if is_running => "It is deployed now. This is all of its code.".into(),
            None => "Nothing of this bot is deployed, so all of it is new.".into(),
        };
        let languages = runs.filter(|runs| runs.revision.language != next.revision.language);
        let language = languages.map(|_| view! { <p>"It is written in another language."</p> });
        let variables = variables(runs, next);
        let variables = (!variables.is_empty())
            .then(|| view! { <p>{format!("Variables: {}.", variables.join(", "))}</p> });
        view! {
            <p class="hint">{compared}</p>
            {language}
            {variables}
            {odd}
            {same}
            {files}
        }
        .into_any()
    }
}

impl Approve {
    pub fn new(page: Page) -> Self {
        let own = Self {
            page,
            open: RwSignal::new(false),
            revision: RwSignal::new(0),
            found: RwSignal::new(None),
            problem: RwSignal::new(None),
            pressed: StoredValue::new(None),
        };
        // Somebody else can deploy meanwhile. Then the comparison is another.
        let runs = Memo::new(move |_| page.bot.with(|bot| bot.as_ref()?.deployed));
        // The server answers seconds after everybody has heard of it, because the bot can lose
        // conversations. Until then the dialog would stand in front of a page that says that
        // all is done. Before the next effect, which would compare once more.
        Effect::new(move |_| {
            if let Some(revision) = runs.get() {
                own.done(revision);
            }
        });
        Effect::new(move |_| {
            let (open, next, runs) = (own.open.get(), own.revision.get(), runs.get());
            own.found.set(None);
            own.problem.set(None);
            if open {
                let bot = page.id();
                spawn_local(async move {
                    let answer = own.load(&bot, next, runs).await;
                    let same =
                        own.revision.try_get_untracked() == Some(next) && own.deployed() == runs;
                    match answer {
                        _ if !same => {}
                        Ok(pair) => {
                            own.found.try_set(Some(pair));
                        }
                        Err(failure) => {
                            own.problem.try_set(Some(failure.message));
                        }
                    }
                });
            }
        });
        own
    }

    fn deployed(self) -> Option<i64> {
        let bot = self.page.bot.try_get_untracked().flatten();
        bot.and_then(|bot| bot.deployed)
    }

    async fn load(self, bot: &Id, next: i64, runs: Option<i64>) -> Result<Pair, Failure> {
        let http = self.page.shell.http();
        let one = |revision| GetSource {
            bot: bot.clone(),
            revision: Some(revision),
        };
        let runs = match runs {
            // Whoever takes over what runs has to read all of it.
            Some(runs) if runs != next => Some(http.ask(&one(runs)).await?),
            _ => None,
        };
        let next = http.ask(&one(next)).await?;
        Ok(Pair { next, runs })
    }

    /// Whether the revision in the dialog is the one that runs. Tracks both.
    fn is_running(self) -> bool {
        let runs = self.page.bot.with(|bot| bot.as_ref()?.deployed);
        runs == Some(self.revision.get())
    }

    /// Whoever deployed what runs, if that is in the dialog. Tracks it.
    fn holder(self) -> Option<Id> {
        let by = self
            .page
            .bot
            .with(|bot| bot.as_ref()?.deployed_by.clone())?;
        self.is_running().then_some(by)
    }

    /// This revision runs now. Says so once, if it was let run here.
    fn done(self, revision: i64) {
        if self.pressed.try_get_value().flatten() == Some(revision) {
            self.pressed.set_value(None);
            self.open.set(false);
            self.page
                .shell
                .say(format!("Revision {revision} is deployed"));
        }
    }

    pub fn look(self, revision: i64) {
        self.pressed.set_value(None);
        self.revision.set(revision);
        self.open.set(true);
    }

    /// What it may do is as important as what it wants to do.
    fn rights(self) -> AnyView {
        let words = move || {
            let grants = self.page.bot.with(|bot| Some(bot.as_ref()?.grants))?;
            let all = RIGHTS.iter().flat_map(|(_, rights)| rights.iter());
            let own = all.filter(|(one, _)| grants.contains(*one));
            let own: Vec<&str> = own.map(|(_, words)| *words).collect();
            Some(if own.is_empty() {
                "This bot has no rights yet.".to_owned()
            } else {
                format!("This bot may: {}.", own.join(", "))
            })
        };
        view! { <p>{words}</p> }.into_any()
    }

    pub fn dialog(self) -> AnyView {
        let page = self.page;
        let offered = move || {
            let hosts = page.runner.with(|runner| runner.hosting) == Some(true);
            let own = self.holder().is_some() && self.holder() == page.shell.user().get();
            hosts && page.can() && !own && self.found.with(Option::is_some)
        };
        let running = Memo::new(move |_| self.is_running());
        let holder = move || {
            let by = self.holder()?;
            Some(if Some(&by) == page.shell.user().get().as_ref() {
                "You deployed it.".to_owned()
            } else {
                format!("{} deployed it.", workspace().name(&by))
            })
        };
        let deploy = move |_| {
            let shown = self.found.with_untracked(|found| {
                let found = found.as_ref()?;
                Some(found.next.revision.revision)
            });
            let Some(revision) = shown else { return };
            self.pressed.set_value(Some(revision));
            let done = move |()| self.done(revision);
            let bot = page.id();
            // What runs and whose it is, as it stands in the dialog. By the time that the server
            // reads this, somebody can have stopped it.
            if running.get_untracked() {
                let holder = untrack(|| self.holder());
                let command = TakeOver {
                    bot,
                    revision,
                    holder,
                };
                page.all.then(command, done);
            } else {
                page.all.then(Deploy { bot, revision }, done);
            }
        };
        let title = Signal::derive(move || format!("Revision {}", self.revision.get()));
        let off = move || {
            page.bot
                .with(|bot| bot.as_ref().is_some_and(|bot| !bot.enabled))
        };
        view! {
            <Dialog open=self.open title>
                <p class="problem" role="alert">
                    {move || self.problem.get()}
                </p>
                <Show when=move || self.found.with(Option::is_none) && self.problem.with(Option::is_none)>
                    <p role="status">"Loading…"</p>
                </Show>
                {move || {
                    let running = running.get();
                    self.found.with(|found| found.as_ref().map(|found| found.draw(running)))
                }}
                {self.rights()}
                <p>{holder}</p>
                {overview::warning(page.runner)}
                <Show when=offered>
                    <Show when=off>
                        <p>"It is switched off, and starts once somebody switches it on."</p>
                    </Show>
                    <p>
                        {move || match running.get() {
                            true => TAKE_OVER,
                            false => {
                                "This exact code runs then, with all of the bot's variables and rights."
                            }
                        }}
                    </p>
                    <button class="button primary" type="button" on:click=deploy>
                        {move || match running.get() {
                            true => "Take it over",
                            false => "Deploy this revision",
                        }}
                    </button>
                </Show>
            </Dialog>
        }
        .into_any()
    }
}
