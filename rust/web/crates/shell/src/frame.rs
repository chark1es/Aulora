use crate::{Place, Shell, Storage, ThemePicker, View, shell::Phase};
use aulora_web_client::{Gate, Link, OLD_SERVER, Owner, Route};
use leptos::prelude::*;
use std::time::Duration;

/// A shorter interruption isn't worth a message.
const NOTICEABLE: Duration = Duration::from_secs(3);

pub struct Options {
    pub features: Vec<Box<dyn View>>,
    /// The page for signing in. It calls [`Shell::signed_in`] once the server
    /// has set the session's cookie.
    pub sign_in: fn(Shell) -> AnyView,
}

pub fn run(options: Options) {
    for mistake in aulora_web_client::mistakes(&options.features[..]) {
        leptos::logging::error!("{mistake}");
    }
    leptos::mount::mount_to_body(move || {
        let shell = Shell::new(options.features);
        shell.begin();
        frame(shell, options.sign_in)
    });
}

fn frame(shell: Shell, sign_in: fn(Shell) -> AnyView) -> impl IntoView {
    // A memo, so that a page isn't built again for the same phase.
    let phase = shell.phase();
    let storage = shell.storage();
    let phase = Memo::new(move |_| match phase.get() {
        Phase::Open if storage.get() == Storage::Opening => Phase::Starting,
        phase => phase,
    });
    let announcement = shell.announcement();
    view! {
        {move || match phase.get() {
            Phase::Starting => {
                view! {
                    <main class="starting">
                        <p role="status">"Connecting…"</p>
                    </main>
                }
                    .into_any()
            }
            Phase::Blocked(gate) => blocked(shell, &gate),
            Phase::SignedOut => sign_in(shell),
            Phase::Open => open(shell),
        }}
        <p class="quiet" role="status">{move || announcement.get()}</p>
    }
}

fn blocked(shell: Shell, gate: &Gate) -> AnyView {
    let (title, text) = match gate {
        Gate::OldServer => ("Upgrade needed", OLD_SERVER.to_owned()),
        Gate::OldClient { minimum } => (
            "Update needed",
            format!("This server needs Aulora {minimum} or newer. Reload to get it."),
        ),
        Gate::Offline => (
            "Can't reach the server",
            "Check your connection. Aulora keeps trying.".into(),
        ),
        Gate::Unknown | Gate::Open(_) => (
            "This server didn't answer as expected",
            "It didn't say which version of Aulora it runs. Ask its operator to check it.".into(),
        ),
    };
    let old_client = matches!(gate, Gate::OldClient { .. });
    let again = move |_| {
        if old_client {
            shell.worker().update();
        } else {
            shell.look();
        }
    };
    view! {
        <main class="starting">
            <h1>{title}</h1>
            <p role="status">{text}</p>
            <p>
                <button class="button primary" type="button" on:click=again>
                    {if old_client { "Reload" } else { "Try again" }}
                </button>
            </p>
        </main>
    }
    .into_any()
}

fn open(shell: Shell) -> AnyView {
    let (route, kept) = (shell.route(), shell.kept());
    let current = Memo::new(move |_| route.with(|r| r.as_ref().map(Route::view)));
    let views = Memo::new(move |_| kept.with(|k| k.views().cloned().collect::<Vec<_>>()));
    view! {
        <a class="skip" href="#view">"Skip to content"</a>
        <div class="shell">
            {rail(shell)}
            <div class="notices">{notices(shell)}</div>
            <main id="view" class="views" tabindex="-1">
                <For each=move || views.get() key=|view| view.to_string() let(view)>
                    {mounted(shell, view, current)}
                </For>
                <Show when=move || current.get().is_none()>
                    <section class="view page" data-view>
                        <h1>"Page not found"</h1>
                        <p>
                            "This address doesn't lead anywhere. " <a href="/">"Go to the start"</a>
                        </p>
                    </section>
                </Show>
            </main>
        </div>
    }
    .into_any()
}

/// One view, for as long as it is kept.
fn mounted(shell: Shell, view: Route, current: Memo<Option<Route>>) -> impl IntoView {
    let visible = {
        let view = view.clone();
        Memo::new(move |_| current.get().as_ref() == Some(&view))
    };
    // Follows the address only while this view is the one on screen.
    let address = shell.route();
    let route = Memo::new(move |before: Option<&Route>| {
        address
            .get()
            .filter(|route| route.view() == view)
            .or_else(|| before.cloned())
            .unwrap_or_else(|| view.clone())
    });
    let place = Place {
        route: route.into(),
        visible: visible.into(),
    };
    let content = match shell.owner(&route.get_untracked()) {
        Owner::Shell => home(shell),
        Owner::Feature(i) => shell.features()[i].view(shell, place),
        Owner::Unavailable => page(
            "Switched off",
            "This server doesn't offer this part of Aulora.",
        ),
        Owner::Missing => page(
            "Not here yet",
            "This version of Aulora on the web doesn't have this part.",
        ),
    };
    // It keeps its layout while hidden, so that nothing is measured again.
    view! {
        <section class="view" data-view inert=move || !visible.get()>
            {content}
        </section>
    }
}

fn page(title: &'static str, text: &'static str) -> AnyView {
    view! {
        <div class="page">
            <h1>{title}</h1>
            <p>{text}</p>
        </div>
    }
    .into_any()
}

fn home(shell: Shell) -> AnyView {
    view! {
        <div class="page">
            <h1>"Aulora"</h1>
            <ul role="list" class="links">
                {places(shell)
                    .into_iter()
                    .map(|(label, home, ..)| {
                        view! {
                            <li>
                                <a href=home.to_string()>{label}</a>
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
            <ThemePicker />
        </div>
    }
    .into_any()
}

type RailPlace = (&'static str, Route, &'static str, Signal<crate::Badge>);

/// The features that have a place on the rail here.
fn places(shell: Shell) -> Vec<RailPlace> {
    let config = shell.config().get_untracked();
    shell
        .features()
        .iter()
        .filter(|f| config.as_ref().is_some_and(|c| f.available(c)))
        .filter_map(|f| Some((f.label()?, f.home(), f.name(), f.badge(shell))))
        .collect()
}

fn rail(shell: Shell) -> impl IntoView {
    let route = shell.route();
    let feature = Memo::new(move |_| route.with(|r| r.as_ref().map(Route::feature)));
    view! {
        <nav class="rail" aria-label="Aulora" tabindex="-1">
            <ul role="list">
                {places(shell)
                    .into_iter()
                    .map(|(label, home, name, badge)| {
                        // One name, because spoken pieces get spaces between them.
                        let spoken = move || badge.get().describe().map(|b| format!("{label}, {b}"));
                        view! {
                            <li>
                                <a
                                    href=home.to_string()
                                    aria-label=spoken
                                    aria-current=move || {
                                        (feature.get() == Some(name)).then_some("page")
                                    }
                                >
                                    {label}
                                    <span
                                        class="badge"
                                        aria-hidden="true"
                                        class:dot=move || badge.get().for_you == 0
                                        hidden=move || badge.get() == crate::Badge::default()
                                    >
                                        {move || {
                                            let count = badge.get().for_you;
                                            (count > 0).then(|| count.to_string())
                                        }}
                                    </span>
                                </a>
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
        </nav>
    }
}

/// What is wrong or waiting, most urgent first.
fn notices(shell: Shell) -> impl IntoView {
    let late = RwSignal::new(false);
    let link = shell.link();
    Effect::new(move |_| {
        if link.get() == Link::Online {
            late.set(false);
        } else {
            set_timeout(
                move || {
                    if link.try_get_untracked().is_some_and(|l| l != Link::Online) {
                        late.set(true);
                    }
                },
                NOTICEABLE,
            );
        }
    });
    let update = shell.worker().update_ready();
    let unshown = shell.worker().unshown();
    let storage = shell.storage();
    view! {
        <div role="status">
            <Show when=move || late.get()>
                <p class="notice">
                    "Reconnecting. What you send now waits. "
                    <button class="button" type="button" on:click=move |_| shell.live().retry()>
                        "Try now"
                    </button>
                </p>
            </Show>
            <Show when=move || storage.get() == Storage::MemoryOnly>
                <p class="notice">
                    "This tab can't keep unsent work. Closing it loses what the server hasn't received."
                </p>
            </Show>
            <Show when=move || storage.get() == Storage::Unreadable>
                <p class="notice">
                    "Aulora can't read what it stored on this device, which may include unsent messages. "
                    <button class="button" type="button" on:click=move |_| shell.discard()>
                        "Delete it and continue"
                    </button>
                </p>
            </Show>
            <Show when=move || unshown.get()>
                <p class="notice">
                    "This browser refused to show a notification. Allow them for this site in its settings. "
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| shell.worker().unshown_seen()
                    >
                        "OK"
                    </button>
                </p>
            </Show>
            <Show when=move || update.get()>
                <p class="notice">
                    "A new version is ready. "
                    <button class="button" type="button" on:click=move |_| shell.worker().update()>
                        "Reload"
                    </button>
                </p>
            </Show>
        </div>
    }
}
