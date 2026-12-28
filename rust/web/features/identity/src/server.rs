//! What an owner sets for the whole server: mail, and the ways to sign in.
use crate::with_proof;
use aulora_api::identity::{
    ChangeMail, ChangeSettings, GetMailSettings, GetSignInSettings, MailProvider, MailSettings,
    Probe, Setting, Setup, SignInSettings, Source, Switch, TestMail, Tls, path,
};
use aulora_web_shell::Shell;
use aulora_web_ui::{Choice, Show, TextField, Toggle};
use leptos::{prelude::*, task::spawn_local};

fn choices(list: &'static [(&'static str, &'static str)]) -> Signal<Vec<(String, String)>> {
    Signal::derive(move || {
        list.iter()
            .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
            .collect()
    })
}

/// The relay for mail. Nobody but the first owner can have an account until
/// one has accepted a test.
#[component]
pub fn MailPage(shell: Shell) -> impl IntoView {
    let field = || RwSignal::new(String::new());
    let (sender, host, port, username, password, key, to) = (
        field(),
        field(),
        field(),
        field(),
        field(),
        field(),
        field(),
    );
    let provider = RwSignal::new("smtp".to_owned());
    let tls = RwSignal::new("starttls".to_owned());
    let held = RwSignal::new(None::<MailSettings>);
    let problem = RwSignal::new(None::<String>);
    let done = RwSignal::new(None::<&'static str>);
    // Someone is setting up a new server, and hears what comes after this.
    let first = untrack(unfinished);
    let load = move || {
        spawn_local(async move {
            let found = match shell.http().ask(&GetMailSettings {}).await {
                Ok(found) => found,
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                    return;
                }
            };
            let encryption = match found.tls {
                Tls::Implicit => "implicit",
                Tls::Starttls => "starttls",
                Tls::None => "none",
            };
            sender.try_set(found.sender.clone());
            host.try_set(found.host.clone());
            port.try_set(found.port.to_string());
            username.try_set(found.username.clone());
            tls.try_set(encryption.into());
            if found.provider == Some(MailProvider::Resend) {
                provider.try_set("resend".into());
            }
            held.try_set(Some(found));
        });
    };
    load();
    if let Some(own) = crate::account().me().get_untracked() {
        to.set(own.email);
    }
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        done.set(None);
        let given = |text: RwSignal<String>| Some(text.get_untracked()).filter(|t| !t.is_empty());
        let smtp = provider.get_untracked() == "smtp";
        let Ok(number) = port.get_untracked().trim().parse::<u16>() else {
            problem.set(Some("The port is a number, usually 587 or 465.".into()));
            return;
        };
        let change = ChangeMail {
            provider: if smtp {
                MailProvider::Smtp
            } else {
                MailProvider::Resend
            },
            sender: sender.get_untracked(),
            host: host.get_untracked(),
            port: number,
            tls: match tls.get_untracked().as_str() {
                "implicit" => Tls::Implicit,
                "none" => Tls::None,
                _ => Tls::Starttls,
            },
            username: username.get_untracked(),
            password: given(password),
            resend_key: given(key),
        };
        spawn_local(async move {
            let http = shell.http();
            let saved = with_proof(|| http.call::<()>(path::MAIL, &change)).await;
            match saved {
                Ok(()) => {
                    password.try_set(String::new());
                    key.try_set(String::new());
                    problem.try_set(None);
                    done.try_set(Some("Saved. Send a test now."));
                    load();
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    let test = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        done.set(None);
        let wanted = TestMail {
            to: to.get_untracked(),
        };
        spawn_local(async move {
            match shell.http().call::<()>(path::MAIL_TEST, &wanted).await {
                Ok(()) => {
                    problem.try_set(None);
                    done.try_set(Some("The relay accepted the test. Mail works."));
                    crate::account().refresh();
                    setup_changed();
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    let smtp = move || provider.get() == "smtp";
    view! {
        <Show when=move || {
            held.with(|h| h.as_ref().is_some_and(|h| h.source == Source::Environment))
        }>
            <p class="hint">
                "The server's environment sets this now. What you save here replaces it."
            </p>
        </Show>
        <form on:submit=save>
            <Choice
                label="Send with"
                options=choices(&[("smtp", "An SMTP relay"), ("resend", "Resend")])
                value=provider
                on_change=Callback::new(move |now| provider.set(now))
            />
            <TextField
                label="Sender"
                hint="For example Ridgeline <aulora@example.com>."
                value=sender
            />
            <Show when=smtp>
                <TextField label="Host" value=host />
                <TextField label="Port" value=port />
                <Choice
                    label="Encryption"
                    options=choices(
                        &[
                            ("starttls", "STARTTLS, usually port 587"),
                            ("implicit", "TLS from the start, usually port 465"),
                            ("none", "None, only for a relay in a private network"),
                        ],
                    )
                    value=tls
                    on_change=Callback::new(move |now| tls.set(now))
                />
                <TextField label="Username (optional)" value=username required=false />
                <TextField
                    label="Password"
                    hint="Leave it empty to keep the saved one."
                    kind="password"
                    autocomplete="off"
                    value=password
                    required=false
                />
            </Show>
            <Show when=move || !smtp()>
                <TextField
                    label="API key"
                    hint="Leave it empty to keep the saved one."
                    kind="password"
                    value=key
                    required=false
                />
            </Show>
            <button class="button primary" type="submit">
                "Save"
            </button>
        </form>
        <form class="inline" on:submit=test>
            <TextField label="Send a test to" kind="email" value=to />
            <button class="button" type="submit">
                "Send a test"
            </button>
        </form>
        <p role="status">{move || done.get()}</p>
        <Show when=move || first && !unfinished()>
            <p>
                "Next: "
                <a href="/admin/features">"choose what this workspace needs"</a>
                ", such as boards and notes."
            </p>
        </Show>
        <p class="problem" role="alert">
            {move || problem.get()}
        </p>
    }
}

/// Providers and passwords.
#[component]
pub fn SignInPage(shell: Shell) -> impl IntoView {
    let held = RwSignal::new(None::<SignInSettings>);
    let problem = RwSignal::new(None::<String>);
    let done = RwSignal::new(None::<String>);
    let load = move || {
        spawn_local(async move {
            match shell.http().ask(&GetSignInSettings {}).await {
                Ok(found) => {
                    held.try_set(Some(found));
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    load();
    let change = move |change: ChangeSettings| {
        done.set(None);
        spawn_local(async move {
            let http = shell.http();
            let saved = with_proof(|| http.call::<()>(path::SETTINGS, &change)).await;
            let failure = saved.err().map(|failure| failure.message);
            if failure.is_none() {
                done.try_set(Some("Saved.".into()));
            }
            problem.try_set(failure);
            load();
        });
    };
    let probe = move |provider: String| {
        done.set(None);
        spawn_local(async move {
            let name = provider.clone();
            match shell
                .http()
                .call::<()>(path::PROBE, &Probe { provider })
                .await
            {
                Ok(()) => {
                    problem.try_set(None);
                    done.try_set(Some(format!("{name} answers.")));
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    let switch = move |one: Switch| {
        let method = one.method.clone();
        let label = if method == "local" {
            "Email and password".to_owned()
        } else {
            method.clone()
        };
        let flip = Callback::new(move |enabled: bool| {
            let switches = vec![Switch {
                method: method.clone(),
                enabled,
            }];
            change(ChangeSettings {
                switches,
                ..ChangeSettings::default()
            });
        });
        view! { <Toggle label checked=Signal::derive(move || one.enabled) on_change=flip /> }
    };
    let setting = move |one: Setting| {
        let value = RwSignal::new(one.value.clone().unwrap_or_default());
        let from = match one.source {
            Source::Environment => "from the environment",
            Source::Owner => "set here",
            Source::Unset => "not set",
        };
        let (key, cleared) = (one.key.clone(), one.key.clone());
        let save = move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            change(ChangeSettings {
                set: vec![(key.clone(), value.get_untracked())],
                ..ChangeSettings::default()
            });
        };
        let own = one.source == Source::Owner;
        view! {
            <li>
                <form class="inline" on:submit=save>
                    <TextField
                        label=format!("{} ({from})", one.key)
                        kind={if one.secret { "password" } else { "text" }}
                        value
                    />
                    <button class="button" type="submit">
                        "Save"
                    </button>
                </form>
                {own
                    .then(|| {
                        view! {
                            <button
                                class="button"
                                type="button"
                                on:click=move |_| {
                                    change(ChangeSettings {
                                        clear: vec![cleared.clone()],
                                        ..ChangeSettings::default()
                                    });
                                }
                            >
                                "Go back to the environment's value"
                            </button>
                        }
                    })}
            </li>
        }
    };
    let shown = move || {
        let found = held.get()?;
        Some(view! {
            {found
                .locked
                .then(|| view! { <p>"The operator allows no changes here."</p> })}
            <section aria-labelledby="ways-title">
                <h2 id="ways-title">"Ways to sign in"</h2>
                {found.switches.into_iter().map(switch).collect_view()}
            </section>
            <section aria-labelledby="callbacks-title">
                <h2 id="callbacks-title">"Addresses to register with each provider"</h2>
                <ul role="list" class="rows">
                    {found
                        .callbacks
                        .into_iter()
                        .map(|one| {
                            let id = one.id.clone();
                            let label = format!("Check {}", one.id);
                            view! {
                                <li class="row">
                                    <span>{one.id} ": " <code>{one.name}</code></span>
                                    <button
                                        class="button"
                                        type="button"
                                        aria-label=label
                                        on:click=move |_| probe(id.clone())
                                    >
                                        "Check"
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()}
                </ul>
            </section>
            <section aria-labelledby="values-title">
                <h2 id="values-title">"Values"</h2>
                <ul role="list" class="rows">
                    {found.settings.into_iter().map(setting).collect_view()}
                </ul>
            </section>
        })
    };
    view! {
        <p role="status">{move || done.get()}</p>
        <p class="problem" role="alert">
            {move || problem.get()}
        </p>
        {shown}
    }
}

thread_local! {
    static SETUP: std::cell::Cell<Option<RwSignal<Option<Setup>>>> =
        const { std::cell::Cell::new(None) };
}

pub(crate) fn begin(shell: Shell) {
    let setup = RwSignal::new(None::<Setup>);
    SETUP.set(Some(setup));
    let user = shell.account();
    let user = Memo::new(move |_| user.get());
    Effect::new(move |_| {
        if user.get().is_some() {
            look(shell, setup);
        }
    });
}

fn look(shell: Shell, setup: RwSignal<Option<Setup>>) {
    spawn_local(async move {
        if let Ok(found) = shell.http().read::<Setup>(path::SETUP).await {
            setup.set(Some(found));
        }
    });
}

fn setup_changed() {
    if let Some(setup) = SETUP.get() {
        setup.update(|setup| {
            if let Some(setup) = setup {
                (setup.claimed, setup.complete) = (true, true);
            }
        });
    }
}

/// Whether the first owner still has to make mail work.
pub fn unfinished() -> bool {
    SETUP.get().is_some_and(|setup| {
        setup.with(|setup| setup.as_ref().is_some_and(|setup| !setup.complete))
    })
}
