//! What the server's environment says, and what an owner sets in its place.
use aulora_api::{
    administration::{ChangeOverrides, Environment, GetEnvironment, Place, STREAM, Variable, path},
    identity::Source,
};
use aulora_client_settings::variables::{Which, matches, source};
use aulora_web_identity::{moment, with_proof};
use aulora_web_shell::Shell;
use aulora_web_ui::{Choice, TextField};
use aulora_web_workspace::asked::{Asked, Text, button};
use leptos::{prelude::*, task::spawn_local};

/// Where a variable that this page can't change is changed.
fn elsewhere(place: Place) -> Option<(&'static str, &'static str)> {
    match place {
        Place::Here | Place::Deployment => None,
        Place::SignIn => Some(("/admin/sign-in", "Change it under Sign-in")),
        Place::Mail => Some(("/admin/mail", "Change it under Mail")),
        Place::Storage => Some(("/admin/storage", "Change it under Storage")),
    }
}

#[derive(Clone, Copy)]
struct Page {
    shell: Shell,
    found: Asked<Environment>,
    /// The one that is being changed, with its new value.
    open: RwSignal<Option<String>>,
    value: Text,
    /// Which variable the last change was about that didn't work, and why.
    problem: RwSignal<Option<(String, String)>>,
}

impl Page {
    fn begin(self, variable: &Variable) {
        self.value.reset(variable.value.clone().unwrap_or_default());
        self.problem.set(None);
        self.open.set(Some(variable.key.clone()));
    }

    /// Not a command, because a value can be a secret.
    fn change(self, change: ChangeOverrides) {
        self.problem.set(None);
        let mut keys = change.set.iter().map(|(key, _)| key).chain(&change.clear);
        let about = keys.next().cloned().unwrap_or_default();
        spawn_local(async move {
            let http = self.shell.http();
            let done = with_proof(|| http.call::<()>(path::SETTINGS, &change)).await;
            match done {
                Ok(()) => {
                    // Somebody can be at the next one by now.
                    if self.open.try_get_untracked() == Some(Some(about)) {
                        self.value.reset(String::new());
                        self.open.try_set(None);
                    }
                    self.shell.say("Saved. It counts at once.");
                    self.found.load();
                }
                Err(failure) => {
                    self.problem.try_set(Some((about, failure.message)));
                }
            }
        });
    }

    fn row(self, one: Variable, locked: bool) -> AnyView {
        let detail = one.help.clone();
        let state = match (one.source, one.updated_at) {
            (Source::Owner, Some(at)) => format!("{} {}", source(one.source), moment(at)),
            _ => source(one.source).to_owned(),
        };
        let default = (!one.default.is_empty()).then(|| format!(" Without it: {}", one.default));
        let here = one.place == Place::Here && !locked;
        let link = elsewhere(one.place).map(|(to, words)| view! { <a href=to>{words}</a> });
        let reset = (here && one.source == Source::Owner).then(|| {
            let key = one.key.clone();
            button("Reset", one.key.clone(), move || {
                self.change(ChangeOverrides {
                    set: vec![],
                    clear: vec![key.clone()],
                });
            })
        });
        let (key, own, about) = (one.key.clone(), one.key.clone(), one.key.clone());
        // Also for a reset, which has no form.
        let problem = move || {
            self.problem.with(|problem| {
                let (own, why) = problem.as_ref()?;
                (*own == about).then(|| why.clone())
            })
        };
        let edit = here.then(|| {
            let variable = one.clone();
            button("Change", one.key.clone(), move || self.begin(&variable))
        });
        let shown = one.value.clone().filter(|value| !value.is_empty());
        let secret = one.secret;
        let editor = move || {
            let open = self.open.with(|open| open.as_ref() == Some(&key));
            open.then(|| self.editor(key.clone(), secret))
        };
        view! {
            <li>
                <div class="row">
                    <div>
                        <p>
                            <code>{own}</code>
                        </p>
                        <p class="hint">{detail} {default}</p>
                        <p class="hint">{state} {shown.map(|value| format!(": {value}"))}</p>
                    </div>
                    <div class="actions">{link} {edit} {reset}</div>
                </div>
                <p class="problem" role="alert">
                    {problem}
                </p>
                {editor}
            </li>
        }
        .into_any()
    }

    fn editor(self, key: String, secret: bool) -> AnyView {
        let label = format!("New value of {key}");
        let save = move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            self.change(ChangeOverrides {
                set: vec![(key.clone(), self.value.value.get_untracked())],
                clear: vec![],
            });
        };
        let kind = if secret { "password" } else { "text" };
        view! {
            <form on:submit=save>
                <TextField label kind value=self.value.value />
                <div class="actions">
                    <button class="button primary" type="submit">
                        "Save"
                    </button>
                    <button class="button" type="button" on:click=move |_| self.open.set(None)>
                        "Cancel"
                    </button>
                </div>
            </form>
        }
        .into_any()
    }
}

pub fn page(shell: Shell) -> AnyView {
    let page = Page {
        shell,
        found: Asked::new(shell, GetEnvironment {}).follow(STREAM, &["settings"]),
        open: RwSignal::new(None),
        value: Text::new(""),
        problem: RwSignal::new(None),
    };
    let (text, which) = (RwSignal::new(String::new()), RwSignal::new(Which::All));
    shell.protect(Signal::derive(move || {
        page.open.with(Option::is_some) && page.value.is_changed()
    }));
    let options = Signal::derive(|| {
        let all = Which::ALL.map(|which| (which.words().to_owned(), which.words().to_owned()));
        all.to_vec()
    });
    let choose = Callback::new(move |words: String| {
        let found = Which::ALL.into_iter().find(|which| which.words() == words);
        which.set(found.unwrap_or_default());
    });
    let shown = move || {
        let found = page.found.get()?;
        let (locked, typed, which) = (found.locked, text.get(), which.get());
        let mut own = found.variables;
        own.retain(|one| matches(one, which, &typed));
        let count = match own.len() {
            1 => "1 variable".to_owned(),
            count => format!("{count} variables"),
        };
        let mut groups: Vec<(String, Vec<AnyView>)> = vec![];
        for one in own {
            if groups.last().is_none_or(|(group, _)| *group != one.group) {
                groups.push((one.group.clone(), vec![]));
            }
            if let Some((_, rows)) = groups.last_mut() {
                rows.push(page.row(one, locked));
            }
        }
        let groups = groups.into_iter().map(|(group, rows)| {
            let label = group.clone();
            view! {
                <section aria-label=label>
                    <h2>{group}</h2>
                    <ul role="list" class="rows">
                        {rows}
                    </ul>
                </section>
            }
            .into_any()
        });
        let groups: Vec<AnyView> = groups.collect();
        let locked = locked.then(|| {
            view! { <p>"Whoever runs this server has switched off changes in the app."</p> }
        });
        Some(view! {
            {locked}
            <p class="hint" role="status">
                {count}
            </p>
            {groups}
        })
    };
    view! {
        {page.found.state()}
        <p>
            "What is set here wins over the deployment, at once and on every server. The deployment's own
            values are never shown."
        </p>
        <TextField label="Find a variable" value=text required=false />
        <Choice
            label="Show"
            options
            value=Signal::derive(move || which.get().words().to_owned())
            on_change=choose
        />
        {shown}
    }
    .into_any()
}
