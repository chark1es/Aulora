use crate::{
    Part, Place, Server, Shell, Storage, View, initials,
    part::{load_all, piece},
    rescue::Rescued,
    shell::{Phase, Within},
    tips::tips,
};
use aulora_web_client::{Gate, Link, OLD_SERVER, Owner, Route};
use aulora_web_storage::Saving;
use aulora_web_ui::{For, Icon, Show, icon, icons};
use leptos::prelude::*;
use std::time::Duration;

/// A shorter interruption isn't worth a message.
const NOTICEABLE: Duration = Duration::from_secs(3);

pub struct Options {
    pub features: Vec<Box<dyn View>>,
    /// The page for signing in. It calls [`Shell::signed_in`] once the server
    /// has set the session's cookie.
    pub sign_in: fn(Shell) -> AnyView,
    /// Runs once, before anything is drawn. Features provide what they share
    /// as contexts here. It outlives every account: follow [`Shell::account`].
    pub begin: fn(Shell),
    /// Drawn above the views while someone is signed in, for notices and
    /// dialogs that belong to no view.
    pub above: fn(Shell) -> AnyView,
    /// Drawn at the end of the rail while someone is signed in, such as the
    /// controls of a call. A narrow page has no such place, so nothing can be
    /// only here.
    pub rail_end: fn(Shell) -> AnyView,
    /// Drawn at the end of the start page, such as [`ThemePicker`](crate::ThemePicker). Few people
    /// ever see that page, so it can be in a part.
    pub home_end: fn(Shell) -> AnyView,
    /// Where `/` leads for someone who wasn't anywhere before.
    pub start: Option<Route>,
    /// What to load in the background once someone is connected, the last one
    /// first.
    pub parts: Vec<Part>,
    /// Draws what went wrong, for the page of a server that can't be used.
    pub log: Option<Part>,
}

impl Options {
    pub fn new(features: Vec<Box<dyn View>>, sign_in: fn(Shell) -> AnyView) -> Self {
        Self {
            features,
            sign_in,
            begin: |_| {},
            above: |_| ().into_any(),
            rail_end: |_| ().into_any(),
            home_end: |_| ().into_any(),
            start: None,
            parts: vec![],
            log: None,
        }
    }
}

pub fn run(options: Options) {
    aulora_web_client::notice_crashes();
    for mistake in aulora_web_client::mistakes(&options.features[..]) {
        leptos::logging::error!("{mistake}");
    }
    leptos::mount::mount_to_body(move || {
        let shell = Shell::new(options.features, options.start);
        (options.begin)(shell);
        load_all(shell, options.parts);
        shell.begin();
        frame(
            shell,
            options.sign_in,
            options.above,
            options.rail_end,
            options.home_end,
            options.log,
        )
    });
}

fn frame(
    shell: Shell,
    sign_in: fn(Shell) -> AnyView,
    above: fn(Shell) -> AnyView,
    rail_end: fn(Shell) -> AnyView,
    home_end: fn(Shell) -> AnyView,
    log: Option<Part>,
) -> impl IntoView {
    // A memo, so that a page isn't built again for the same phase.
    let phase = shell.phase();
    let storage = shell.storage();
    let phase = Memo::new(move |_| match phase.get() {
        Phase::Open if storage.get() == Storage::Opening => Phase::Starting,
        phase => phase,
    });
    let announcement = shell.announcement();
    let is_open = Memo::new(move |_| phase.get() == Phase::Open);
    view! {
        {move || match phase.get() {
            Phase::Starting => starting(shell),
            Phase::Blocked(gate) => blocked(shell, &gate, log),
            Phase::SignedOut => sign_in(shell),
            Phase::Leaving => leaving(shell),
            Phase::SomeoneElse => someone_else(shell),
            Phase::Open => open(shell, above, rail_end, home_end),
        }}
        // An open page has its own, below what stands above the views.
        {told(shell, Signal::derive(move || !is_open.get()))}
        <p class="quiet" role="status">{move || announcement.get()}</p>
        {tips(shell.account())}
    }
}

/// Until the server has said who is here. It can be lost again right after it said which
/// version it is.
fn starting(shell: Shell) -> AnyView {
    let link = shell.link();
    let lost = RwSignal::new(false);
    Effect::new(move |before: Option<Link>| {
        let now = link.get();
        match (before, now) {
            // It has tried.
            (Some(Link::Connecting), Link::Offline) => lost.set(true),
            (_, Link::Online) => lost.set(false),
            _ => {}
        }
        now
    });
    view! {
        <main class="starting">
            <p role="status">
                {move || {
                    if lost.get() {
                        "Can't reach the server. Aulora keeps trying."
                    } else {
                        "Connecting…"
                    }
                }}
            </p>
            <Show when=move || lost.get()>
                <p>
                    <button
                        class="button primary"
                        type="button"
                        on:click=move |_| shell.live().retry()
                    >
                        "Try again"
                    </button>
                </p>
            </Show>
        </main>
    }
    .into_any()
}

/// Says it before anything of the other account is shown.
fn someone_else(shell: Shell) -> AnyView {
    let (newcomer, stays) = (shell.newcomer, shell.stays);
    view! {
        <main class="starting">
            <h1>"Someone else is signed in now"</h1>
            <p role="status">
                {move || match newcomer.get() {
                    Some(email) => {
                        format!("Another tab has signed this browser in as {email}.")
                    }
                    None => "Another tab has signed this browser in to a different account.".into(),
                }}
            </p>
            <p>
                {move || if stays.get() {
                    "Drafts and unsent messages of the account that was open here wait until it signs in again."
                } else {
                    "This tab couldn't store unsent work, so what the server hadn't received is lost."
                }}
            </p>
            <p>
                <button class="button primary" type="button" on:click=move |_| shell.go_on()>
                    "Continue"
                </button>
            </p>
        </main>
    }
    .into_any()
}

/// Until the server has ended the session, its cookie still opens the account.
fn leaving(shell: Shell) -> AnyView {
    let (stuck, marked) = (shell.stuck, shell.marked);
    view! {
        <main class="starting">
            <h1>"Signing out"</h1>
            <p role="status">
                {move || match (stuck.get(), marked.get()) {
                    (false, _) => "One moment…",
                    (true, true) => {
                        "What this browser stored is gone. The server can't be reached to end your session. This finishes by itself once there is a connection, also if you close this page and open it again."
                    }
                    (true, false) => {
                        "The server can't be reached to end your session. Keep this page open until there is a connection. This browser can't remember that you signed out, so without this page you would still be signed in."
                    }
                }}
            </p>
        </main>
    }
    .into_any()
}

/// What [`Shell::tell`] said, and what the reader wrote in a place that they lost, wherever
/// they are.
fn told(shell: Shell, is_here: Signal<bool>) -> impl IntoView {
    let (told, rescued) = (shell.told(), shell.rescued());
    let is_empty =
        move || !is_here.get() || told.with(Option::is_none) && rescued.with(Vec::is_empty);
    // One after the other, so that nobody dismisses their own words with something else.
    let dismiss = move |_| {
        if told.with_untracked(Option::is_some) {
            told.set(None);
        } else {
            rescued.set(vec![]);
        }
    };
    let text = move || told.get().filter(|_| is_here.get());
    let words = move || {
        let words = rescued.get();
        (is_here.get() && !words.is_empty()).then(|| {
            let words = words.into_iter().map(|Rescued { place, text }| {
                view! {
                    {(!place.is_empty()).then(|| view! { <p class="hint">{place}</p> })}
                    <pre class="code" tabindex="0" role="group" aria-label="What you wrote">
                        {text}
                    </pre>
                }
            });
            view! {
                <p>
                    "You can't open the place where you wrote this any more. Copy what you need, because it isn't stored."
                </p>
                {words.collect_view()}
            }
        })
    };
    view! {
        <div
            class="told"
            class:words=move || rescued.with(|words| !words.is_empty())
            role="status"
            hidden=is_empty
        >
            <div class="stack">
                {move || text().map(|text| view! { <p>{text}</p> })} {words}
            </div>
            <button class="button" type="button" on:click=dismiss>
                "Dismiss"
            </button>
        </div>
    }
}

fn blocked(shell: Shell, gate: &Gate, log: Option<Part>) -> AnyView {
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
            {log
                .map(|log| {
                    let shown = RwSignal::new(false);
                    view! {
                        <p class="hint">
                            <button
                                class="link"
                                type="button"
                                aria-expanded=move || shown.get().to_string()
                                on:click=move |_| shown.update(|shown| *shown = !*shown)
                            >
                                "Error log"
                            </button>
                        </p>
                        {move || shown.get().then(|| piece(shell, log, "stack"))}
                    }
                })}
        </main>
    }
    .into_any()
}

fn open(
    shell: Shell,
    above: fn(Shell) -> AnyView,
    rail_end: fn(Shell) -> AnyView,
    home_end: fn(Shell) -> AnyView,
) -> AnyView {
    let (route, kept) = (shell.route(), shell.kept());
    let current = Memo::new(move |_| route.with(|r| r.as_ref().map(Route::view)));
    let views = Memo::new(move |_| kept.with(|k| k.views().cloned().collect::<Vec<_>>()));
    view! {
        <a class="skip" href="#view">"Skip to content"</a>
        <div class="shell">
            {rail(shell, rail_end)}
            <div class="notices">
                {notices(shell)} {above(shell)} {told(shell, Signal::stored(true))}
            </div>
            {panes(shell)}
            <main id="view" class="views" tabindex="-1">
                <For each=move || views.get() key=|view| view.to_string() let(view)>
                    {mounted(shell, view, current, home_end)}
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
fn mounted(
    shell: Shell,
    view: Route,
    current: Memo<Option<Route>>,
    home_end: fn(Shell) -> AnyView,
) -> impl IntoView {
    if let Some(number) = shell.kept().with_untracked(|kept| kept.number(&view)) {
        provide_context(Within(number));
    }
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
    // Whatever it holds can ask whether anyone sees it.
    provide_context(place);
    let content = match shell.owner(&route.get_untracked()) {
        Owner::Shell => home(shell, home_end),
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

fn home(shell: Shell, end: fn(Shell) -> AnyView) -> AnyView {
    view! {
        <div class="page">
            <h1>"Aulora"</h1>
            <ul role="list" class="links">
                {places(shell)
                    .into_iter()
                    .map(|RailPlace { label, home, shown, .. }| {
                        view! {
                            <li hidden=move || !shown.get()>
                                <a href=home.to_string()>{label}</a>
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
            {end(shell)}
        </div>
    }
    .into_any()
}

/// The lists beside the views, of the features that have one.
fn panes(shell: Shell) -> impl IntoView {
    let route = shell.route();
    let config = shell.config().get_untracked();
    let current = Memo::new(move |_| route.with(|r| r.as_ref().map(Route::feature)));
    shell
        .features()
        .iter()
        .filter(|f| config.as_ref().is_some_and(|c| f.available(c)))
        .filter_map(|f| Some((f.name(), f.pane(shell)?)))
        .map(|(name, pane)| {
            view! {
                <div class="pane" hidden=move || current.get() != Some(name)>
                    {pane}
                </div>
            }
        })
        .collect_view()
}

struct RailPlace {
    label: &'static str,
    home: Route,
    name: &'static str,
    badge: Signal<crate::Badge>,
    shown: Signal<bool>,
}

/// The features that have a place on the rail here.
fn places(shell: Shell) -> Vec<RailPlace> {
    let config = shell.config().get_untracked();
    shell
        .features()
        .iter()
        .filter(|f| config.as_ref().is_some_and(|c| f.available(c)))
        .filter_map(|f| {
            Some(RailPlace {
                label: f.label()?,
                home: f.home(),
                name: f.name(),
                badge: f.badge(shell),
                shown: f.shown(shell),
            })
        })
        .collect()
}

/// A place on the rail, for whoever else lists them.
#[derive(Clone)]
pub struct Section {
    pub label: &'static str,
    pub home: Route,
    pub icon: Icon,
    /// Whether it is there for this person now.
    pub shown: Signal<bool>,
}

impl Shell {
    pub fn sections(&self) -> Vec<Section> {
        let section = |place: RailPlace| Section {
            label: place.label,
            home: place.home,
            icon: glyph(place.name),
            shown: place.shown,
        };
        places(*self).into_iter().map(section).collect()
    }
}

/// A new feature gets its icon here.
fn glyph(feature: &str) -> Icon {
    match feature {
        "for-you" => icons::AT,
        "chat" => icons::CHAT,
        "calls" => icons::HEADPHONES,
        "meetings" => icons::VIDEO,
        "board" => icons::BOARD,
        "notes" => icons::NOTES,
        "github" => icons::GITHUB,
        "calendar" => icons::CALENDAR,
        "drive" => icons::FOLDER,
        "people" => icons::PEOPLE,
        "settings" => icons::SETTINGS,
        "admin" => icons::SHIELD,
        _ => icons::MORE,
    }
}

/// This server and the others, once there are others.
fn servers(shell: Shell) -> impl IntoView {
    let (others, own) = (shell.servers().others(), shell.servers().own());
    let row = |server: Server| {
        view! {
            <li>
                <a
                    class="server"
                    href=server.address
                    rel="noreferrer"
                    aria-label=server.name.clone()
                    data-tip=server.name.clone()
                >
                    {initials(&server.name)}
                </a>
            </li>
        }
    };
    view! {
        <Show when=move || others.with(|others| !others.is_empty())>
            <ul role="list" class="servers" aria-label="Servers">
                <li>
                    <a
                        class="server"
                        href="/"
                        aria-current="true"
                        aria-label=move || format!("{}, this server", own.get())
                        data-tip=move || own.get()
                    >
                        {move || initials(&own.get())}
                    </a>
                </li>
                <For
                    each=move || others.get()
                    key=|one| (one.address.clone(), one.name.clone())
                    children=row
                />
            </ul>
        </Show>
    }
}

fn rail(shell: Shell, rail_end: fn(Shell) -> AnyView) -> impl IntoView {
    let route = shell.route();
    let feature = Memo::new(move |_| route.with(|r| r.as_ref().map(Route::feature)));
    view! {
        <nav class="rail" aria-label="Aulora" tabindex="-1">
            {servers(shell)}
            <ul role="list" class="features">
                {places(shell)
                    .into_iter()
                    .map(|RailPlace { label, home, name, badge, shown }| {
                        // One name, because spoken pieces get spaces between them.
                        let spoken = move || match badge.get().describe() {
                            Some(waiting) => format!("{label}, {waiting}"),
                            None => label.to_owned(),
                        };
                        view! {
                            <li class:apart={name == "settings"} hidden=move || !shown.get()>
                                <a
                                    href=home.to_string()
                                    aria-label=spoken
                                    data-tip=label
                                    aria-current=move || {
                                        (feature.get() == Some(name)).then_some("page")
                                    }
                                >
                                    {icon(glyph(name))}
                                    <span class="label" aria-hidden="true">
                                        {label}
                                    </span>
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
            <div class="rail-end">{rail_end(shell)}</div>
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
    let (update, outdated) = (shell.worker().update_ready(), shell.outdated);
    let wanted = move || shell.worker().is_wanted();
    let unshown = shell.worker().unshown();
    let storage = shell.storage();
    let saving = shell.saving();
    view! {
        <div role="status">
            <Show when=move || matches!(saving.get(), Saving::Failed(_))>
                <p class="notice">
                    "This browser can't store your work right now. Aulora keeps trying. Until then, closing the tab can lose what is unsent."
                </p>
            </Show>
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
            <Show when=move || (update.get() || outdated.get()) && !wanted()>
                <p class="notice">
                    {move || {
                        if outdated.get() {
                            "The server needs a newer version of Aulora than this page. "
                        } else {
                            "A new version is ready. "
                        }
                    }}
                    <button class="button" type="button" on:click=move |_| shell.worker().update()>
                        {move || {
                            if shell.worker().is_held() { "Reload after the call" } else { "Reload" }
                        }}
                    </button>
                </p>
            </Show>
            <Show when=wanted>
                <p class="notice">"Aulora reloads once your call has ended."</p>
            </Show>
        </div>
    }
}
