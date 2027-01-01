//! What an owner sets for the whole server: mail, and the ways to sign in.
use crate::with_proof;
use aulora_api::identity::{
    ChangeMail, ChangeSettings, GetMailSettings, GetSignInSettings, MailProvider, MailSettings,
    Probe, Setting, Setup, SignInSettings, Source, Switch, TestMail, Tls, path,
};
use aulora_web_shell::Shell;
use aulora_web_ui::{
    Choice, Latest, Outcome, Saves, Show, Taken, Text, TextField, Toggle, set_back,
};
use leptos::{prelude::*, task::spawn_local};

fn choices(list: &'static [(&'static str, &'static str)]) -> Signal<Vec<(String, String)>> {
    Signal::derive(move || {
        list.iter()
            .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
            .collect()
    })
}

/// Stands in a page until the server has said what is set. Otherwise it would look as if nothing
/// were.
fn waits(
    known: Signal<bool>,
    problem: RwSignal<Option<String>>,
    ask: impl Fn() + Copy + Send + Sync + 'static,
) -> AnyView {
    let failed = move || problem.with(Option::is_some);
    view! {
        <Show when=move || !known.get()>
            <Show when=move || !failed()>
                <p class="hint" role="status">
                    "Loading what is set now…"
                </p>
            </Show>
            <Show when=failed>
                <button class="button" type="button" on:click=move |_| ask()>
                    "Try again"
                </button>
            </Show>
        </Show>
    }
    .into_any()
}

/// The relay for mail. Nobody but the first owner can have an account until
/// one has accepted a test.
#[component]
pub fn MailPage(shell: Shell) -> impl IntoView {
    let field = || RwSignal::new(String::new());
    let (password, key, to) = (field(), field(), field());
    // Somebody can be quicker than the answer about what is saved.
    let text = || Text::new("");
    let (sender, host, port, username) = (text(), text(), text(), text());
    let (provider, tls) = (Text::new("smtp"), Text::new("starttls"));
    // What was in the fields with the click, the password, the key, and the number of the click.
    type Clicked = ([Taken; 6], Option<String>, Option<String>, u32);
    let saves = Saves::<Clicked>::default();
    // A password or a key that waits to be saved is in no field that says so.
    shell.protect(Signal::derive(move || {
        let all = [sender, host, port, username, provider, tls];
        saves.is_busy() || all.iter().any(|text| text.is_changed())
    }));
    let held = RwSignal::new(None::<MailSettings>);
    let outcome = Outcome::default();
    // Someone is setting up a new server, and hears what comes after this.
    let first = untrack(unfinished);
    // False if the page is gone. An error is why the server doesn't say it.
    let look = move || async move {
        let all = [sender, host, port, username, provider, tls];
        let asked = all.map(Text::ask);
        let found = shell.http().ask(&GetMailSettings {}).await;
        let found = found.map_err(|failure| failure.message)?;
        let encryption = match found.tls {
            Tls::Implicit => "implicit",
            Tls::Starttls => "starttls",
            Tls::None => "none",
        };
        let [
            of_sender,
            of_host,
            of_port,
            of_username,
            of_provider,
            of_tls,
        ] = asked;
        // It was saved since, or asked for again. Somebody still wants to know what came of this.
        if !sender.answer(of_sender, found.sender.clone()) {
            return Ok(!sender.value.is_disposed());
        }
        host.answer(of_host, found.host.clone());
        port.answer(of_port, found.port.to_string());
        username.answer(of_username, found.username.clone());
        tls.answer(of_tls, encryption.into());
        match found.provider {
            Some(MailProvider::Smtp) => provider.answer(of_provider, "smtp".into()),
            Some(MailProvider::Resend) => provider.answer(of_provider, "resend".into()),
            None => false,
        };
        // Nothing if the page is gone.
        Ok::<bool, String>(held.try_set(Some(found)).is_none())
    };
    let load = move || {
        spawn_local(async move {
            if let Err(why) = look().await {
                outcome.failed(why);
            }
        });
    };
    load();
    if let Some(own) = crate::account().me().get_untracked() {
        to.set(own.email);
    }
    let all = [sender, host, port, username, provider, tls];
    let save = move |(taken, given_password, given_key, click): Clicked| async move {
        // They go together, and nothing says that another owner has changed one. So this
        // asks before.
        match look().await {
            Ok(true) => {}
            Ok(false) => return true,
            Err(why) => {
                outcome.failed(why);
                return true;
            }
        }
        let ready: Vec<Option<String>> = all
            .into_iter()
            .zip(&taken)
            .map(|(text, taken)| text.ready_as(taken))
            .collect();
        // Of a field that nobody had touched before the answer, what the server has.
        let ready: Option<Vec<String>> = ready.into_iter().collect();
        let sent = ready.and_then(|all| <[String; 6]>::try_from(all).ok());
        let Some(sent) = sent else {
            outcome.failed("Choose first which of both to keep.");
            return true;
        };
        let [sender, host, port, username, provider, tls] = sent.clone();
        let provider = if provider == "smtp" {
            MailProvider::Smtp
        } else {
            MailProvider::Resend
        };
        let number = match port.trim().parse::<u16>() {
            Ok(number) => number,
            // Nobody sees this field then, and the server doesn't look at it.
            Err(_) if provider == MailProvider::Resend => 443,
            Err(_) => {
                outcome.failed("The port is a number, usually 587 or 465.");
                return true;
            }
        };
        let change = ChangeMail {
            provider,
            sender,
            host,
            port: number,
            tls: match tls.as_str() {
                "implicit" => Tls::Implicit,
                "none" => Tls::None,
                _ => Tls::Starttls,
            },
            username,
            password: given_password,
            resend_key: given_key,
        };
        let http = shell.http();
        let saved = with_proof(|| http.call::<()>(path::MAIL, &change)).await;
        match saved {
            Ok(()) => {
                for (text, sent) in all.into_iter().zip(sent) {
                    text.saved(sent);
                }
                for (field, sent) in [(password, &change.password), (key, &change.resend_key)] {
                    // Not one that somebody has begun meanwhile.
                    if field.try_get_untracked() == *sent {
                        field.try_set(String::new());
                    }
                }
                outcome.succeeded(click, "Saved. Send a test now.");
                // It is saved all the same if this has no answer.
                let _ = look().await;
            }
            Err(failure) => outcome.failed(failure.message),
        }
        true
    };
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let click = outcome.begin();
        // As it was with the click, and not what is typed while this asks.
        let given = |text: RwSignal<String>| Some(text.get_untracked()).filter(|t| !t.is_empty());
        let clicked = (all.map(Text::take), given(password), given(key), click);
        saves.run(clicked, save);
    };
    let test = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let click = outcome.begin();
        let wanted = TestMail {
            to: to.get_untracked(),
        };
        spawn_local(async move {
            match shell.http().call::<()>(path::MAIL_TEST, &wanted).await {
                Ok(()) => {
                    outcome.succeeded(click, "The relay accepted the test. Mail works.");
                    crate::account().refresh();
                    setup_changed();
                }
                Err(failure) => outcome.failed(failure.message),
            }
        });
    };
    let smtp = move || provider.value.get() == "smtp";
    view! {
        <Show when=move || {
            held.with(|h| h.as_ref().is_some_and(|h| h.source == Source::Environment))
        }>
            <p class="hint">
                "The server's environment sets this now. What you save here replaces it."
            </p>
        </Show>
        {waits(
            Signal::derive(move || held.with(Option::is_some)),
            outcome.problem,
            move || {
                outcome.problem.set(None);
                load();
            },
        )}
        <form on:submit=save>
            <Choice
                label="Send with"
                options=choices(&[("smtp", "An SMTP relay"), ("resend", "Resend")])
                value=provider.value
                on_change=Callback::new(move |now| provider.value.set(now))
            />
            {provider.meanwhile()}
            <TextField
                label="Sender"
                hint="For example Ridgeline <aulora@example.com>."
                value=sender.value
            />
            {sender.meanwhile()}
            <Show when=smtp>
                <TextField label="Host" value=host.value />
                {host.meanwhile()}
                <TextField label="Port" value=port.value />
                {port.meanwhile()}
                <Choice
                    label="Encryption"
                    options=choices(
                        &[
                            ("starttls", "STARTTLS, usually port 587"),
                            ("implicit", "TLS from the start, usually port 465"),
                            ("none", "None, only for a relay in a private network"),
                        ],
                    )
                    value=tls.value
                    on_change=Callback::new(move |now| tls.value.set(now))
                />
                {tls.meanwhile()}
                <TextField label="Username (optional)" value=username.value required=false />
                {username.meanwhile()}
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
        <p role="status">{move || outcome.done.get()}</p>
        <Show when=move || first && !unfinished()>
            <p>
                "Next: "
                <a href="/admin/features">"choose what this workspace needs"</a>
                ", such as boards and notes."
            </p>
        </Show>
        <p class="problem" role="alert">
            {move || outcome.problem.get()}
        </p>
    }
}

/// Providers and passwords.
#[component]
pub fn SignInPage(shell: Shell) -> impl IntoView {
    let held = RwSignal::new(None::<SignInSettings>);
    let outcome = Outcome::default();
    // The answer to an older question says nothing about the last change.
    let reads = Latest::default();
    let load = move || {
        let read = reads.begin();
        spawn_local(async move {
            let found = shell.http().ask(&GetSignInSettings {}).await;
            if !reads.is_last(read) {
                return;
            }
            match found {
                Ok(found) => {
                    held.try_set(Some(found));
                }
                // Why a change wasn't saved says more.
                Err(failure) if outcome.problem.with_untracked(Option::is_none) => {
                    outcome.failed(format!(
                        "What is set now couldn't be loaded. {}",
                        failure.message
                    ));
                }
                Err(_) => {}
            }
        });
    };
    load();
    // A field and what is in it when this is sent, and the number of the click.
    type Clicked = (ChangeSettings, Option<(Text, String)>, u32);
    // The server takes the changes in the order in which they arrive.
    let saves = Saves::<Clicked>::default();
    shell.protect(Signal::derive(move || saves.is_busy()));
    let send = move |(change, saved, click): Clicked| async move {
        let http = shell.http();
        match with_proof(|| http.call::<()>(path::SETTINGS, &change)).await {
            Ok(()) => {
                if let Some((text, sent)) = saved {
                    text.saved(sent);
                }
                outcome.succeeded(click, "Saved.");
            }
            Err(failure) => {
                set_back();
                outcome.failed(failure.message);
            }
        }
        load();
        true
    };
    // `what` is the name of the setting or of the way to sign in.
    let change = move |what: &str, change: ChangeSettings, saved: Option<(Text, String)>| {
        saves.run_for(what, (change, saved, outcome.begin()), send);
    };
    let probe = move |provider: String| {
        let click = outcome.begin();
        spawn_local(async move {
            let name = provider.clone();
            match shell
                .http()
                .call::<()>(path::PROBE, &Probe { provider })
                .await
            {
                Ok(()) => outcome.succeeded(click, format!("{name} answers.")),
                Err(failure) => outcome.failed(failure.message),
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
            let switched = ChangeSettings {
                switches,
                ..ChangeSettings::default()
            };
            change(&method, switched, None);
        });
        view! { <Toggle label checked=Signal::derive(move || one.enabled) on_change=flip /> }
    };
    let setting = move |one: Setting, text: Text| {
        text.follow(one.value.clone().unwrap_or_default());
        let from = match one.source {
            Source::Environment => "from the environment",
            Source::Owner => "set here",
            Source::Unset => "not set",
        };
        let (key, cleared) = (one.key.clone(), one.key.clone());
        let save = move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            // Both stand there while somebody has to choose.
            let Some(typed) = text.ready() else { return };
            let set = ChangeSettings {
                set: vec![(key.clone(), typed.clone())],
                ..ChangeSettings::default()
            };
            change(&key, set, Some((text, typed)));
        };
        let own = one.source == Source::Owner;
        view! {
                <form class="inline" on:submit=save>
                    <TextField
                        label=format!("{} ({from})", one.key)
                        kind={if one.secret { "password" } else { "text" }}
                        value=text.value
                    />
                    <button class="button" type="submit">
                        "Save"
                    </button>
                </form>
                {text.meanwhile()}
                {own
                    .then(|| {
                        view! {
                            <button
                                class="button"
                                type="button"
                                on:click=move |_| {
                                    let clear = ChangeSettings {
                                        clear: vec![cleared.clone()],
                                        ..ChangeSettings::default()
                                    };
                                    // What is typed there goes too.
                                    let typed = text.value.get_untracked();
                                    change(&cleared, clear, Some((text, typed)));
                                }
                            >
                                "Go back to the environment's value"
                            </button>
                        }
                    })}
        }
    };
    // Each is drawn again only when it is another one itself. Saving one leaves alone what
    // somebody types in the next.
    let known = Memo::new(move |_| held.with(Option::is_some));
    let locked = Memo::new(move |_| held.with(|h| h.as_ref().is_some_and(|h| h.locked)));
    let switches =
        Memo::new(move |_| held.with(|h| h.as_ref().map_or_else(Vec::new, |h| h.switches.clone())));
    let callbacks = Memo::new(move |_| {
        held.with(|h| h.as_ref().map_or_else(Vec::new, |h| h.callbacks.clone()))
    });
    let keys = Memo::new(move |_| {
        held.with(|h| {
            let all = h.iter().flat_map(|h| &h.settings);
            all.map(|one| one.key.clone()).collect::<Vec<_>>()
        })
    });
    let row = move |key: String| {
        let text = Text::new("");
        let one = Memo::new(move |_| {
            held.with(|h| {
                let mut all = h.iter().flat_map(|h| &h.settings);
                all.find(|one| one.key == key).cloned()
            })
        });
        view! { <li>{move || one.get().map(|one| setting(one, text))}</li> }
    };
    let shown =
        move || {
            known.get().then(|| view! {
            {move || {
                locked.get().then(|| view! { <p>"The operator allows no changes here."</p> })
            }}
            <section aria-labelledby="ways-title">
                <h2 id="ways-title">"Ways to sign in"</h2>
                {move || switches.get().into_iter().map(switch).collect_view()}
            </section>
            <section aria-labelledby="callbacks-title">
                <h2 id="callbacks-title">"Addresses to register with each provider"</h2>
                <ul role="list" class="rows">
                    {move || callbacks
                        .get()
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
                    {move || keys.get().into_iter().map(row).collect_view()}
                </ul>
            </section>
        })
        };
    view! {
        <p role="status">{move || outcome.done.get()}</p>
        <p class="problem" role="alert">
            {move || outcome.problem.get()}
        </p>
        {waits(
            Signal::derive(move || held.with(Option::is_some)),
            outcome.problem,
            move || {
                outcome.problem.set(None);
                load();
            },
        )}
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
