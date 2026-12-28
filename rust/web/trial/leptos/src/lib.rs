//! The trial's screens as semantic HTML.
use aulora_tokens::Scheme;
use aulora_web_trial::{DOCUMENT, MESSAGES, SECTIONS, Screen, Trial, channels, section};
use aulora_web_ui::{Composer, Field, Rows, Timeline};
use leptos::{
    html::{Input, Textarea},
    prelude::*,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub fn start() {
    let place = window().location();
    let trial = Trial::new(
        &place.search().unwrap_or_default(),
        &place.hash().unwrap_or_default(),
    );
    if let Some(root) = document().document_element() {
        let theme = match trial.scheme {
            Scheme::Dark => "dark",
            Scheme::Light => "light",
        };
        let _ = root.set_attribute("data-theme", theme);
    }
    leptos::mount::mount_to_body(move || app(trial));
}

fn app(trial: Trial) -> impl IntoView {
    let screen = RwSignal::new(trial.screen);
    let trial = StoredValue::new(trial);
    view! {
        {move || match screen.get() {
            Screen::SignIn => view! { <SignIn trial screen /> }.into_any(),
            Screen::Chat => view! { <Chat trial /> }.into_any(),
            Screen::Document => view! { <Document trial /> }.into_any(),
        }}
    }
}

/// Lets the tests read the state that both renderers share.
fn publish(probe: impl Fn() -> String + 'static) {
    let probe = Closure::<dyn Fn() -> String>::new(probe);
    let _ = js_sys::Reflect::set(
        &window(),
        &JsValue::from_str("auloraProbe"),
        &probe.into_js_value(),
    );
}

#[component]
fn SignIn(trial: StoredValue<Trial>, screen: RwSignal<Screen>) -> impl IntoView {
    let email = NodeRef::<Input>::new();
    let password = NodeRef::<Input>::new();
    let problem = RwSignal::new(None::<String>);
    publish(move || trial.with_value(|t| t.probe("", false, 0.)));
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let (Some(name), Some(secret)) = (email.get_untracked(), password.get_untracked()) else {
            return;
        };
        let ok = trial
            .try_update_value(|t| t.sign_in(&name.value(), &secret.value()))
            .unwrap_or(false);
        problem.set(trial.with_value(|t| t.problem.map(str::to_owned)));
        if ok {
            screen.set(Screen::Chat);
        } else {
            let _ = secret.focus();
        }
    };
    view! {
        <main class="sign-in">
            <form on:submit=submit novalidate=true aria-labelledby="sign-in-title">
                <h1 id="sign-in-title">"Sign in to Aulora"</h1>
                <Field
                    id="email"
                    label="Email"
                    kind="email"
                    autocomplete="username"
                    problem={None::<String>}
                    node=email
                />
                <Field
                    id="password"
                    label="Password"
                    kind="password"
                    autocomplete="current-password"
                    problem
                    node=password
                />
                <button class="button primary" type="submit">"Sign in"</button>
            </form>
        </main>
    }
}

#[component]
fn Chat(trial: StoredValue<Trial>) -> impl IntoView {
    let rows = Rows::new(MESSAGES, 70.);
    let channel = RwSignal::new(trial.with_value(|t| t.channel));
    let title = Memo::new(move |_| {
        channel.track();
        trial.with_value(|t| t.title().to_owned())
    });
    let draft = RwSignal::new(String::new());
    let announcement = RwSignal::new(String::new());
    let area = NodeRef::<Textarea>::new();
    publish(move || {
        trial.with_value(|t| t.probe(&draft.get_untracked(), false, rows.scroll_top()))
    });
    Effect::new(move |_| {
        if let Some(area) = area.get() {
            let _ = area.focus();
        }
    });
    let send = Callback::new(move |()| {
        let sent = trial
            .try_update_value(|t| t.send(&draft.get_untracked()))
            .unwrap_or(false);
        if sent {
            draft.set(String::new());
            announcement.set(trial.with_value(|t| t.announcement.clone()));
            rows.append(1);
            rows.follow();
        }
    });
    let message = move |row: i64| {
        let message = trial.with_value(|t| t.messages.get(row as usize).cloned());
        message
            .map(|m| {
                view! {
                    <span class="by">{m.author}</span>
                    <time>{m.time}</time>
                    <p dir="auto">{m.body}</p>
                }
            })
            .into_any()
    };
    view! {
        <div class="app">
            <nav class="directory" aria-label="Channels">
                <h2 id="channels">"Channels"</h2>
                <ul role="list" aria-labelledby="channels">
                    {channels()
                        .enumerate()
                        .map(|(i, name)| {
                            view! {
                                <li>
                                    <a
                                        href="#chat"
                                        aria-current=move || (channel.get() == i).then_some("page")
                                        on:click=move |event| {
                                            event.prevent_default();
                                            trial.update_value(|t| t.open(i));
                                            channel.set(i);
                                        }
                                    >
                                        {name}
                                    </a>
                                </li>
                            }
                        })
                        .collect_view()}
                </ul>
            </nav>
            <main class="conversation">
                <header>
                    <h1>{title}</h1>
                </header>
                <Timeline rows label="Messages" row=message />
                <Composer
                    label=Signal::derive(move || format!("Message {}", title.get()))
                    draft
                    on_send=send
                    node=area
                />
                <p class="quiet" role="status">{announcement}</p>
            </main>
        </div>
    }
}

#[component]
fn Document(trial: StoredValue<Trial>) -> impl IntoView {
    let page = NodeRef::<leptos::html::Main>::new();
    publish(move || {
        let top = page.get_untracked().map_or(0, |p| p.scroll_top());
        trial.with_value(|t| t.probe("", false, f64::from(top)))
    });
    view! {
        <main class="document" node_ref=page tabindex="0" aria-label=DOCUMENT>
            <article>
                <h1>{DOCUMENT}</h1>
                {(0..SECTIONS)
                    .map(|i| {
                        let (heading, body) = section(i);
                        view! {
                            <h2>{heading}</h2>
                            {body.map(|text| view! { <p>{text}</p> }).collect_view()}
                        }
                    })
                    .collect_view()}
            </article>
        </main>
    }
}
