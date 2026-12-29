//! The pages of someone who isn't signed in. Every step is decided in
//! `aulora-api-client`. This draws it, carries out what it says, and adds the
//! claim of a new server, which only happens in a browser.
use crate::{
    NOTHING,
    error_log::ErrorLog,
    visits::{self, SIGN_IN, Way, arrived, leave, now, origin, random, remembered, wanted},
};
use aulora_api::{
    Code,
    attachments::LOGO,
    identity::{
        Claim, Device, Methods, Provider, Removed, Reset, Return, Setup, SignIn as Progress,
        Welcome, path,
    },
};
use aulora_web_client::{
    Reply, decode,
    sign_in::{Effect as Todo, SignIn, Step, Ticket},
};
use aulora_web_shell::{Feature, Place, Route, Shell, View};
use aulora_web_ui::{Dialog, Face, Show, TextField, avatar};
use futures_channel::oneshot;
use leptos::{prelude::*, task::spawn_local};
use std::cell::RefCell;
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

/// What the list of sessions calls this browser.
pub(crate) fn device() -> Device {
    let agent = window().navigator().user_agent().unwrap_or_default();
    let first = |names: &[(&str, &'static str)]| {
        let found = names.iter().find(|(part, _)| agent.contains(part));
        found.map(|(_, name)| *name)
    };
    // Chromium's text names Safari too, and Edge's names both.
    let browser = first(&[
        ("Edg/", "Edge"),
        ("Firefox/", "Firefox"),
        ("Chrome/", "Chrome"),
        ("Safari/", "Safari"),
    ]);
    let system = first(&[
        ("Android", "Android"),
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Windows", "Windows"),
        ("Mac OS X", "macOS"),
        ("Linux", "Linux"),
    ]);
    Device {
        name: match (browser, system) {
            (Some(browser), Some(system)) => format!("{browser} on {system}"),
            (Some(one), None) | (None, Some(one)) => one.into(),
            (None, None) => "Browser".into(),
        },
        platform: "web".into(),
    }
}

/// What the server took away when someone proved an address for the first time.
fn lost(removed: &Removed) -> Option<String> {
    let mut parts = vec![];
    if removed.password {
        parts.push("the old password".to_owned());
    }
    if !removed.providers.is_empty() {
        parts.push(format!("sign-in with {}", removed.providers.join(", ")));
    }
    if removed.sessions > 0 {
        parts.push(format!("{} open sessions", removed.sessions));
    }
    (!parts.is_empty()).then(|| {
        format!(
            "Nobody had confirmed this address before, so these were removed from the account: \
             {}. You can set them up again in the settings.",
            parts.join(", ")
        )
    })
}

thread_local! {
    /// Over once the last request that can bring a session has its answer.
    static LAST: RefCell<Option<oneshot::Receiver<()>>> = const { RefCell::new(None) };
}

/// Whether the browser has a new session cookie with this answer. It takes it
/// from any answer, also from one that nobody waits for any more.
fn opens(reply: Option<&Reply>) -> bool {
    reply.is_some_and(|reply| {
        let progress = decode(reply.body.as_bytes());
        reply.status == 200 && matches!(progress, Some(Progress::Session { .. }))
    })
}

#[derive(Clone, Copy)]
struct Flow {
    shell: Shell,
    rules: StoredValue<SignIn, LocalStorage>,
    changed: RwSignal<u32>,
    /// Something that the shared rules don't know about.
    note: RwSignal<Option<String>>,
}

impl Flow {
    /// Starts at the beginning, or where a visit to a provider left off.
    fn new(shell: Shell) -> Option<Self> {
        let address = arrived("/");
        let visit = remembered::<Way>(SIGN_IN).filter(|_| address.is_some());
        let back = visit.is_some();
        let (visit, way) = visit.unzip();
        // Back to where they came from at once. A code from the mail can still be asked for
        // there, and it is right too if the visit failed.
        if let Some(route) = wanted(way.flatten()) {
            shell.replace(&route);
        }
        let (rules, first) = match visit {
            Some(visit) => SignIn::resume(visit, device()),
            None => SignIn::new(origin()?, device(), Return::Web),
        };
        let flow = Self {
            shell,
            rules: StoredValue::new_local(rules),
            changed: RwSignal::new(0),
            note: RwSignal::new(None),
        };
        flow.carry_out(first);
        if let Some(address) = address {
            if back {
                flow.act(|rules| rules.returned(&address, now()));
            }
            // Not the way back from a visit of this tab.
            if !back || flow.rules.with_value(|r| *r.step() == Step::Browser) {
                flow.act(|rules| {
                    rules.back();
                    None
                });
                flow.note
                    .set(Some("The sign-in didn't work. Try again.".into()));
            }
        }
        Some(flow)
    }

    fn read<T>(&self, part: impl FnOnce(&SignIn) -> T) -> T {
        self.changed.track();
        self.rules.with_value(part)
    }

    /// What someone does takes back what was said before.
    fn act(&self, act: impl FnOnce(&mut SignIn) -> Option<Todo>) {
        self.note.try_set(None);
        self.go_on(act);
    }

    /// An answer doesn't: the first one comes without anyone doing anything.
    fn go_on(&self, act: impl FnOnce(&mut SignIn) -> Option<Todo>) {
        let Some(todo) = self.rules.try_update_value(act) else {
            // The page went elsewhere meanwhile.
            return;
        };
        self.changed.update(|n| *n = n.wrapping_add(1));
        if let Some(todo) = todo {
            self.carry_out(todo);
        }
    }

    fn carry_out(&self, todo: Todo) {
        let flow = *self;
        match todo {
            Todo::Send(ticket, request) => {
                // One at a time, or the cookie of a slow one that was given up
                // could take the place of the next one's.
                let turn = request.body.is_some().then(|| {
                    let (done, over) = oneshot::channel::<()>();
                    (LAST.replace(Some(over)), done)
                });
                spawn_local(async move {
                    let (before, done) = turn.unzip();
                    if let Some(before) = before.flatten() {
                        let _ = before.await;
                    }
                    if flow.expects(ticket) == Some(true) {
                        let reply = flow.shell.http().carry(&request).await;
                        flow.answered(ticket, reply).await;
                    }
                    drop(done);
                });
            }
            Todo::Open { page, visit } => {
                let route = self.shell.route().get_untracked();
                let way: Way = (visit, route.map(|route| route.to_string()));
                if !leave(SIGN_IN, &way, &page) {
                    self.act(|rules| {
                        rules.back();
                        None
                    });
                    self.note.set(Some(
                        "This browser couldn't start a secure visit to the provider.".into(),
                    ));
                }
            }
            Todo::Done(session) => {
                if let Some(text) = session.removed.as_ref().and_then(lost) {
                    self.shell.tell(text);
                }
                self.shell.signed_in();
            }
        }
    }
}

impl Flow {
    /// Whether someone still waits for this answer. `None` once the page went
    /// elsewhere.
    fn expects(&self, ticket: Ticket) -> Option<bool> {
        self.rules.try_with_value(|rules| rules.expects(ticket))
    }

    async fn answered(&self, ticket: Ticket, reply: Option<Reply>) {
        match self.expects(ticket) {
            Some(true) => self.go_on(|rules| rules.reply(ticket, reply)),
            _ if !opens(reply.as_ref()) => {}
            // They went back, so this session isn't wanted.
            Some(false) => {
                let http = self.shell.http();
                let ended = http.call::<()>(path::SIGN_OUT, &NOTHING).await;
                if ended.is_err_and(|failure| failure.code != Code::SignInRequired) {
                    // This goes on until the server has done it.
                    self.shell.sign_out().await;
                }
            }
            // Another tab has signed in. Every tab goes by the cookie.
            None => self.shell.signed_in(),
        }
    }
}

pub fn sign_in(shell: Shell) -> AnyView {
    let route = shell.route();
    let resetting = Memo::new(move |_| route.get() == Some(Route::Reset));
    (move || {
        if resetting.get() {
            view! {
                <main class="sign-in">
                    <ResetForm shell />
                </main>
            }
            .into_any()
        } else {
            view! { <Ways shell /> }.into_any()
        }
    })
    .into_any()
}

#[component]
fn Ways(shell: Shell) -> impl IntoView {
    let unclaimed = RwSignal::new(false);
    let front = RwSignal::new(None::<Welcome>);
    spawn_local(async move {
        if let Ok(setup) = shell.http().read::<Setup>(path::SETUP).await {
            unclaimed.try_set(!setup.claimed);
            front.try_set(setup.workspace);
        }
    });
    let Some(flow) = Flow::new(shell) else {
        return view! {
            <main class="starting">
                <h1>"Aulora can't run at this address"</h1>
                <p>"Open it with https://."</p>
            </main>
        }
        .into_any();
    };
    let step = Memo::new(move |_| flow.read(|rules| rules.step().clone()));
    let methods = Memo::new(move |_| flow.read(|rules| rules.methods().cloned()));
    let busy = Memo::new(move |_| flow.read(SignIn::is_busy));
    let log = RwSignal::new(false);
    let problem = Memo::new(move |_| {
        let own = flow.read(|rules| rules.problem().map(str::to_owned));
        flow.note.get().or(own)
    });
    // Each step begins at its heading, for the keyboard and screen readers.
    // Whoever is in one of its fields already stays there: what they type
    // would go nowhere.
    Effect::new(move |before: Option<Step>| {
        let now = step.get();
        if before.is_some_and(|before| before != now) {
            request_animation_frame(|| {
                let focused = document().active_element();
                if focused.is_some_and(|one| one.matches(".sign-in input") == Ok(true)) {
                    return;
                }
                let title = document().get_element_by_id("sign-in-title");
                if let Some(title) = title.and_then(|t| t.dyn_into::<HtmlElement>().ok()) {
                    let _ = title.focus();
                }
            });
        }
        now
    });
    let shown = move || {
        if unclaimed.get() {
            return view! { <ClaimForm shell /> }.into_any();
        }
        match step.get() {
            Step::Asking => asking(flow, busy),
            Step::Ways => ways(flow, methods),
            Step::Claim => view! { <ClaimForm shell /> }.into_any(),
            Step::Register => register(flow),
            Step::Verify { email } => verify(flow, email),
            Step::Factor => factor(flow),
            Step::Forgot => forgot(flow),
            Step::LinkSent { email } => view! {
                {title("Check your mail")}
                <p>
                    "If " <strong>{email}</strong>
                    " has an account, a link to choose a new password is on its way."
                </p>
                {back(flow)}
            }
            .into_any(),
            Step::Browser | Step::Done => view! {
                {title("Sign in to Aulora")}
                <p role="status">"One moment…"</p>
            }
            .into_any(),
        }
    };
    view! {
        <main class="sign-in">
            <div class="panel" aria-busy=move || busy.get().to_string()>
                {move || front.get().map(welcome)}
                {shown}
                // An earlier request may have to end first, and that takes a while.
                <Show when=move || busy.get() && step.get() != Step::Asking>
                    <p class="hint soon" role="status">
                        "Waiting for the server…"
                    </p>
                </Show>
                <p class="problem" role="alert">
                    {move || problem.get()}
                </p>
                <p class="hint">
                    {licences()} " "
                    <button
                        class="link"
                        type="button"
                        aria-haspopup="dialog"
                        on:click=move |_| log.set(true)
                    >
                        "Error log"
                    </button>
                </p>
                <Dialog open=log title="Error log">
                    <ErrorLog shell />
                </Dialog>
            </div>
        </main>
    }
    .into_any()
}

/// To the page with the licences of what is in the client, which stands by itself.
pub(crate) fn licences() -> impl IntoView {
    view! {
        <a href="/licences.html" target="_blank">
            "Licences"
        </a>
    }
}

/// Which workspace this is. It stands above every step.
fn welcome(front: Welcome) -> impl IntoView {
    // Drawing one comes with a part of the client, so only whoever needs it loads that here.
    let draws = RwSignal::new(!front.logo);
    let seed = front.icon_seed;
    let picture = move || {
        if draws.get() {
            return avatar(Face::Icon(seed.clone()), 48);
        }
        view! {
            <span class="avatar square" style:width="48px" style:height="48px">
                <img src=LOGO alt="" on:error=move |_| draws.set(true) />
            </span>
        }
        .into_any()
    };
    view! {
        <p class="workspace">
            {picture}
            <strong>{front.name}</strong>
        </p>
    }
}

fn title(text: &'static str) -> impl IntoView {
    view! {
        <h1 id="sign-in-title" tabindex="-1">
            {text}
        </h1>
    }
}

fn back(flow: Flow) -> impl IntoView {
    view! {
        <button
            class="button"
            type="button"
            on:click=move |_| {
                flow.act(|rules| {
                    rules.back();
                    None
                });
            }
        >
            "Back"
        </button>
    }
}

fn asking(flow: Flow, busy: Memo<bool>) -> AnyView {
    view! {
        {title("Sign in to Aulora")}
        <Show
            when=move || busy.get()
            fallback=move || {
                view! {
                    <button
                        class="button primary"
                        type="button"
                        on:click=move |_| flow.act(SignIn::retry)
                    >
                        "Try again"
                    </button>
                }
            }
        >
            <p role="status">"Asking the server…"</p>
        </Show>
    }
    .into_any()
}

fn ways(flow: Flow, methods: Memo<Option<Methods>>) -> AnyView {
    let (email, password) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let (email, password) = (email.get_untracked(), password.get_untracked());
        flow.act(|rules| rules.password(&email, &password));
    };
    let visit = move |id: String| {
        let Some(random) = random() else { return };
        flow.act(|rules| rules.provider(&id, now(), random));
    };
    let provider = move |one: Provider| {
        view! {
            <button class="button" type="button" on:click=move |_| visit(one.id.clone())>
                {format!("Continue with {}", one.name)}
            </button>
        }
    };
    let part =
        move |read: fn(&Methods) -> bool| move || methods.with(|m| m.as_ref().is_some_and(read));
    view! {
        {title("Sign in to Aulora")}
        <Show when=part(|m| m.local)>
            <form on:submit=submit>
                <TextField label="Email" kind="email" autocomplete="username" value=email />
                <TextField
                    label="Password"
                    kind="password"
                    autocomplete="current-password"
                    value=password
                />
                <button class="button primary" type="submit">
                    "Sign in"
                </button>
            </form>
            <button
                class="link"
                type="button"
                on:click=move |_| {
                    flow.act(|rules| {
                        rules.show_forgot();
                        None
                    });
                }
            >
                "Forgot your password?"
            </button>
        </Show>
        <div class="stack">
            {move || {
                let list = methods.get().map(|m| m.providers).unwrap_or_default();
                list.into_iter().map(provider).collect_view()
            }}
        </div>
        <Show when=part(|m| m.register)>
            <button
                class="button"
                type="button"
                on:click=move |_| {
                    flow.act(|rules| {
                        rules.show_register();
                        None
                    });
                }
            >
                "Create an account"
            </button>
        </Show>
    }
    .into_any()
}

fn register(flow: Flow) -> AnyView {
    let (name, email, password) = (
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
    );
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let (name, email) = (name.get_untracked(), email.get_untracked());
        let password = password.get_untracked();
        flow.act(|rules| rules.register(&name, &email, &password));
    };
    view! {
        {title("Create an account")}
        <form on:submit=submit>
            <TextField label="Name" autocomplete="name" value=name />
            <TextField label="Email" kind="email" autocomplete="username" value=email />
            <TextField
                label="Password"
                kind="password"
                autocomplete="new-password"
                value=password
            />
            <button class="button primary" type="submit">
                "Create account"
            </button>
        </form>
        {back(flow)}
    }
    .into_any()
}

/// One field for a code, used by two steps.
fn code_form(flow: Flow, label: &'static str) -> impl IntoView {
    let code = RwSignal::new(String::new());
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let typed = code.get_untracked();
        flow.act(|rules| rules.code(&typed));
    };
    view! {
        <form on:submit=submit>
            <TextField label=label autocomplete="one-time-code" value=code />
            <button class="button primary" type="submit">
                "Continue"
            </button>
        </form>
    }
}

fn verify(flow: Flow, email: String) -> AnyView {
    view! {
        {title("Confirm your address")}
        <p>"We sent a code to " <strong>{email}</strong> "."</p>
        {code_form(flow, "Code from the mail")}
        <button class="link" type="button" on:click=move |_| flow.act(SignIn::resend)>
            "Send the code again"
        </button>
        {back(flow)}
    }
    .into_any()
}

fn factor(flow: Flow) -> AnyView {
    view! {
        {title("Second factor")}
        <p>"Enter the code from your authenticator, or one of your backup codes."</p>
        {code_form(flow, "Code")}
        {back(flow)}
    }
    .into_any()
}

fn forgot(flow: Flow) -> AnyView {
    let email = RwSignal::new(String::new());
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let email = email.get_untracked();
        flow.act(|rules| rules.forgot(&email));
    };
    view! {
        {title("Choose a new password")}
        <form on:submit=submit>
            <TextField label="Email" kind="email" autocomplete="username" value=email />
            <button class="button primary" type="submit">
                "Send me a link"
            </button>
        </form>
        {back(flow)}
    }
    .into_any()
}

/// The first owner takes a new server with the token from its installer.
#[component]
fn ClaimForm(shell: Shell) -> impl IntoView {
    let field = || RwSignal::new(String::new());
    let (token, workspace, name, email, password) = (field(), field(), field(), field(), field());
    let problem = RwSignal::new(None::<String>);
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let claim = Claim {
            token: token.get_untracked().trim().into(),
            workspace: workspace.get_untracked(),
            email: email.get_untracked(),
            password: password.get_untracked(),
            name: name.get_untracked(),
            device: device(),
        };
        problem.set(None);
        spawn_local(async move {
            match shell.http().call::<Progress>(path::CLAIM, &claim).await {
                Ok(_) => shell.signed_in(),
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    view! {
        {title("Set up this server")}
        <p>"You'll be its first owner. The installer printed the setup token."</p>
        <form on:submit=submit>
            <TextField label="Setup token" value=token />
            <TextField label="Name of the workspace" value=workspace />
            <TextField label="Your name" autocomplete="name" value=name />
            <TextField label="Your email" kind="email" autocomplete="username" value=email />
            <TextField
                label="Password"
                kind="password"
                autocomplete="new-password"
                value=password
            />
            <button class="button primary" type="submit">
                "Set up"
            </button>
        </form>
        <p class="problem" role="alert">
            {move || problem.get()}
        </p>
    }
}

/// Where the mail for a new password leads, signed in or not.
#[component]
pub(crate) fn ResetForm(shell: Shell) -> impl IntoView {
    let token = arrived("/reset").and_then(|address| {
        let (_, token) = address.split_once("token=")?;
        Some(token.split('&').next()?.to_owned())
    });
    let token = StoredValue::new(token);
    let password = RwSignal::new(String::new());
    let problem = RwSignal::new(None::<String>);
    let done = RwSignal::new(None::<String>);
    let leave = move |_| shell.replace(&Route::Home);
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(token) = token.get_value() else {
            return;
        };
        let reset = Reset {
            token,
            password: password.get_untracked(),
        };
        problem.set(None);
        spawn_local(async move {
            let http = shell.http();
            match http
                .call::<Option<Removed>>(path::RESET_FINISH, &reset)
                .await
            {
                Ok(removed) => {
                    let also = removed.as_ref().and_then(lost).unwrap_or_default();
                    let text = "Your new password works now, and every device was signed out.";
                    done.try_set(Some(format!("{text} {also}")));
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    let shown = move || {
        if let Some(text) = done.get() {
            return view! {
                <p role="status">{text}</p>
                <button class="button primary" type="button" on:click=leave>
                    "Sign in"
                </button>
            }
            .into_any();
        }
        if token.with_value(Option::is_none) {
            return view! {
                <p>"Open the link from the mail again. It works once, for one hour."</p>
                <button class="button" type="button" on:click=leave>
                    "Go to the start"
                </button>
            }
            .into_any();
        }
        view! {
            <form on:submit=submit>
                <TextField
                    label="New password"
                    kind="password"
                    autocomplete="new-password"
                    value=password
                />
                <button class="button primary" type="submit">
                    "Save"
                </button>
            </form>
        }
        .into_any()
    };
    view! {
        <div class="panel">
            {title("Choose a new password")} {shown}
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
        </div>
    }
}

/// `/reset` for someone who is signed in here already.
pub struct Recovery;

impl Feature for Recovery {
    fn name(&self) -> &'static str {
        "reset"
    }
    fn label(&self) -> Option<&'static str> {
        None
    }
    fn home(&self) -> Route {
        Route::Reset
    }
}

impl View for Recovery {
    fn view(&self, shell: Shell, _: Place) -> AnyView {
        view! { <ResetForm shell /> }.into_any()
    }
}

/// The providers of this server, for the account's settings.
#[component]
pub(crate) fn Providers(shell: Shell) -> impl IntoView {
    let offered = RwSignal::new(Vec::<Provider>::new());
    spawn_local(async move {
        if let Ok(methods) = shell.http().read::<Methods>(path::METHODS).await {
            offered.try_set(methods.providers);
        }
    });
    let connected = move |id: &str| {
        let me = crate::account().me();
        me.with(|me| {
            me.as_ref()
                .is_some_and(|me| me.providers.iter().any(|p| p == id))
        })
    };
    let row = move |one: Provider| {
        let (id, held) = (one.id.clone(), one.id.clone());
        let on = Memo::new(move |_| connected(&held));
        let name = one.name.clone();
        let act = move |_| {
            if on.get_untracked() {
                let command = aulora_api::identity::Unlink {
                    provider: id.clone(),
                };
                crate::run(shell, command, |()| crate::account().refresh());
            } else {
                visits::connect(shell, &id);
            }
        };
        view! {
            <li class="row">
                <span>{one.name}</span>
                <button
                    class="button"
                    type="button"
                    aria-label=move || {
                        let what = if on.get() { "Disconnect" } else { "Connect" };
                        format!("{what} {name}")
                    }
                    on:click=act
                >
                    {move || if on.get() { "Disconnect" } else { "Connect" }}
                </button>
            </li>
        }
    };
    view! {
        <Show when=move || offered.with(|o| !o.is_empty())>
            <section aria-labelledby="providers-title">
                <h2 id="providers-title">"Other ways to sign in"</h2>
                <ul role="list" class="rows">
                    {move || offered.get().into_iter().map(row).collect_view()}
                </ul>
            </section>
        </Show>
    }
}
