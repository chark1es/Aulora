//! What the server's environment says, and what an owner sets in its place.
use aulora_api::{
    administration::{ChangeOverrides, Environment, GetEnvironment, Place, STREAM, Variable, path},
    identity::Source,
};
use aulora_client_settings::variables::{Which, matches, source};
use aulora_web_identity::{moment, with_proof};
use aulora_web_shell::Shell;
use aulora_web_ui::{Choice, TextField};
use aulora_web_workspace::asked::{Asked, GOES_ON, Text, Turn, button};
use leptos::{prelude::*, task::spawn_local};

const WAITS: &str = "The last change is still being saved. Try again in a moment.";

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
    /// One can open the same variable again while its first change is on its way.
    turn: Turn,
    /// One change at a time, so that an older value never comes after a newer one.
    saving: RwSignal<bool>,
    /// Which variable the last change was about that didn't work, and why.
    problem: RwSignal<Option<(String, String)>>,
}

impl Page {
    fn begin(self, variable: &Variable) {
        self.value.reset(variable.value.clone().unwrap_or_default());
        self.problem.set(None);
        self.turn.begin();
        self.open.set(Some(variable.key.clone()));
    }

    /// Not a command, because a value can be a secret.
    fn change(self, change: ChangeOverrides) {
        self.problem.set(None);
        let mut keys = change.set.iter().map(|(key, _)| key).chain(&change.clear);
        let about = keys.next().cloned().unwrap_or_default();
        // As it is with the click. With a reset, what is typed there goes too.
        let typed = self.value.value.get_untracked();
        let begun = self.turn.now().unwrap_or_default();
        self.saving.set(true);
        spawn_local(async move {
            let http = self.shell.http();
            let done = with_proof(|| http.call::<()>(path::SETTINGS, &change)).await;
            self.saving.try_set(false);
            match done {
                Ok(()) => {
                    // Somebody can be at the next one by now, or have written on.
                    let is_here =
                        self.turn.is(begun) && self.open.try_get_untracked() == Some(Some(about));
                    let same = self.value.value.try_get_untracked().as_ref() == Some(&typed);
                    if is_here && same {
                        self.value.reset(String::new());
                        self.open.try_set(None);
                    }
                    if is_here && !same {
                        if !change.set.is_empty() {
                            self.value.saved(typed);
                        }
                        self.shell.say(GOES_ON);
                    } else {
                        self.shell.say("Saved. It counts at once.");
                    }
                    self.found.load();
                }
                Err(failure) => {
                    self.problem.try_set(Some((about, failure.message)));
                }
            }
        });
    }

    /// Each is drawn by itself, and its editor beside what changes. With an answer nobody loses the
    /// field where they are writing.
    fn row(self, key: String) -> AnyView {
        let (own, open, about) = (key.clone(), key.clone(), key);
        let one = Memo::new(move |_| {
            let one = self.found.with(|found| {
                let one = found.variables.iter().find(|one| one.key == own);
                one.map(|one| (one.clone(), found.locked))
            });
            one.flatten()
        });
        let secret =
            Memo::new(move |_| one.with(|one| one.as_ref().is_some_and(|one| one.0.secret)));
        // Also for a reset, which has no form.
        let problem = move || {
            self.problem.with(|problem| {
                let (own, why) = problem.as_ref()?;
                (*own == about).then(|| why.clone())
            })
        };
        let is_open = {
            let open = open.clone();
            Memo::new(move |_| self.open.with(|own| own.as_ref() == Some(&open)))
        };
        view! {
            <li>
                {move || one.get().map(|(one, locked)| self.about(one, locked))}
                <p class="problem" role="alert">
                    {problem}
                </p>
                {move || is_open.get().then(|| self.editor(open.clone(), secret.get()))}
            </li>
        }
        .into_any()
    }

    fn about(self, one: Variable, locked: bool) -> AnyView {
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
                if self.saving.get_untracked() {
                    return self.shell.say(WAITS);
                }
                self.change(ChangeOverrides {
                    set: vec![],
                    clear: vec![key.clone()],
                });
            })
        });
        let own = one.key.clone();
        let edit = here.then(|| {
            let variable = one.clone();
            button("Change", one.key.clone(), move || self.begin(&variable))
        });
        let shown = one.value.clone().filter(|value| !value.is_empty());
        view! {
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
        }
        .into_any()
    }

    fn editor(self, key: String, secret: bool) -> AnyView {
        let label = format!("New value of {key}");
        let save = move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            if self.saving.get_untracked() {
                return self.shell.say(WAITS);
            }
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
        turn: Turn::default(),
        saving: RwSignal::new(false),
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
    // Which ones, by their groups, and whether nobody can change them here.
    let chosen = Memo::new(move |_| {
        let (typed, which, open) = (text.get(), which.get(), page.open.get());
        page.found.with(|found| {
            let mut groups: Vec<(String, Vec<String>)> = vec![];
            // The one that somebody is changing never goes.
            let own = found
                .variables
                .iter()
                .filter(|one| matches(one, which, &typed) || open.as_ref() == Some(&one.key));
            for one in own {
                if groups.last().is_none_or(|(group, _)| *group != one.group) {
                    groups.push((one.group.clone(), vec![]));
                }
                if let Some((_, keys)) = groups.last_mut() {
                    keys.push(one.key.clone());
                }
            }
            (groups, found.locked)
        })
    });
    let shown = move || {
        let (groups, locked) = chosen.get()?;
        let count: usize = groups.iter().map(|(_, keys)| keys.len()).sum();
        let count = match count {
            1 => "1 variable".to_owned(),
            count => format!("{count} variables"),
        };
        let groups = groups.into_iter().map(|(group, keys)| {
            let label = group.clone();
            let rows: Vec<AnyView> = keys.into_iter().map(|key| page.row(key)).collect();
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
